package httpgzip

import (
	"mime"
	"net"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/klauspost/compress/gzip"
)

const minBytes = 1 << 10

var compressors = sync.Pool{New: func() any { return gzip.NewWriter(nil) }}

// Responses gzips JSON answers and event streams for clients that ask for it.
func Responses(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Add("Vary", "Accept-Encoding")
		held := r.Header.Get("If-None-Match")
		if strings.Contains(held, `W/"`) {
			r.Header.Set("If-None-Match", strings.ReplaceAll(held, `W/"`, `"`))
		}
		if !compressible(r) {
			next.ServeHTTP(w, r)
			return
		}
		compressed := &writer{ResponseWriter: w, held: held}
		next.ServeHTTP(compressed, r)
		// Not deferred: a handler that panics must not end its body cleanly.
		compressed.finish()
	})
}

func compressible(r *http.Request) bool {
	return r.Method != http.MethodHead && r.Header.Get("Range") == "" && r.Header.Get("Upgrade") == "" &&
		acceptsGzip(r.Header.Values("Accept-Encoding")) && !sameComputer(r)
}

// Tailscale Serve also connects over loopback, but names the client it
// forwards for.
func sameComputer(r *http.Request) bool {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil || r.Header.Get("X-Forwarded-For") != "" {
		return false
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

func acceptsGzip(values []string) bool {
	for coding := range strings.SplitSeq(strings.Join(values, ","), ",") {
		name, params, err := mime.ParseMediaType(coding)
		if err != nil || name != "gzip" {
			continue
		}
		quality, given := params["q"]
		if !given {
			return true
		}
		value, err := strconv.ParseFloat(quality, 64)
		return err == nil && value > 0
	}
	return false
}

type writer struct {
	http.ResponseWriter
	held    string
	status  int
	pending []byte
	decided bool
	gzip    *gzip.Writer
}

func (w *writer) Unwrap() http.ResponseWriter {
	return w.ResponseWriter
}

func (w *writer) WriteHeader(status int) {
	if w.decided || status < http.StatusOK {
		w.ResponseWriter.WriteHeader(status)
		return
	}
	if w.status != 0 {
		return
	}
	w.status = status
	header := w.Header()
	if status == http.StatusNotModified {
		if tag := header.Get("ETag"); tag != "" && strings.Contains(w.held, "W/"+tag) {
			header.Set("ETag", "W/"+tag)
		}
	}
	kind, _, _ := mime.ParseMediaType(header.Get("Content-Type"))
	switch {
	case status == http.StatusNoContent || status == http.StatusNotModified || leftAlone(header):
		w.sendPlain()
	case kind == "text/event-stream":
		w.sendCompressed()
	case kind != "application/json":
		w.sendPlain()
	}
}

func leftAlone(header http.Header) bool {
	return slices.ContainsFunc([]string{"Content-Encoding", "Content-Range", "Accept-Ranges", "Content-Disposition"}, func(name string) bool {
		return header.Get(name) != ""
	})
}

func (w *writer) sendPlain() {
	w.decided = true
	w.ResponseWriter.WriteHeader(w.status)
}

func (w *writer) sendCompressed() {
	w.decided = true
	header := w.Header()
	header.Del("Content-Length")
	header.Set("Content-Encoding", "gzip")
	if tag := header.Get("ETag"); strings.HasPrefix(tag, `"`) {
		header.Set("ETag", "W/"+tag)
	}
	w.gzip = compressors.Get().(*gzip.Writer)
	w.gzip.Reset(w.ResponseWriter)
	w.ResponseWriter.WriteHeader(w.status)
}

func (w *writer) Write(body []byte) (int, error) {
	if w.status == 0 {
		w.WriteHeader(http.StatusOK)
	}
	if !w.decided {
		if len(w.pending)+len(body) < minBytes {
			w.pending = append(w.pending, body...)
			return len(body), nil
		}
		w.sendCompressed()
		if err := w.sendPending(); err != nil {
			return 0, err
		}
	}
	return w.send(body)
}

func (w *writer) send(body []byte) (int, error) {
	if w.gzip != nil {
		return w.gzip.Write(body)
	}
	return w.ResponseWriter.Write(body)
}

func (w *writer) sendPending() error {
	pending := w.pending
	w.pending = nil
	if len(pending) == 0 {
		return nil
	}
	_, err := w.send(pending)
	return err
}

func (w *writer) Flush() {
	_ = w.FlushError()
}

func (w *writer) FlushError() error {
	if w.status == 0 {
		w.WriteHeader(http.StatusOK)
	}
	if !w.decided {
		w.sendPlain()
		if err := w.sendPending(); err != nil {
			return err
		}
	}
	if w.gzip != nil {
		if err := w.gzip.Flush(); err != nil {
			return err
		}
	}
	return http.NewResponseController(w.ResponseWriter).Flush()
}

func (w *writer) finish() {
	if w.status == 0 {
		return
	}
	if !w.decided {
		w.sendPlain()
		_ = w.sendPending()
	}
	if w.gzip != nil {
		_ = w.gzip.Close()
		w.gzip.Reset(nil)
		compressors.Put(w.gzip)
		w.gzip = nil
	}
}
