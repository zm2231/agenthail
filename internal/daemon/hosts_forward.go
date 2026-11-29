package daemon

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/surface/transcript"
	"github.com/zm2231/agenthail/internal/uploads"
)

func writeHostError(w http.ResponseWriter, host *pairedHost, err error) {
	var notSent hosts.NotSentError
	if errors.As(err, &notSent) {
		writeHostReadError(w, host, err)
		return
	}
	writeAPIErrorWith(w, http.StatusGatewayTimeout, "host_outcome_unknown", fmt.Sprintf("Host %s did not answer; the outcome is unknown: %s", host.record.Name, err), map[string]any{"host": host.record.ID})
}

func writeHostReadError(w http.ResponseWriter, host *pairedHost, err error) {
	writeAPIErrorWith(w, http.StatusServiceUnavailable, "host_unreachable", fmt.Sprintf("Host %s is unreachable: %s", host.record.Name, err), map[string]any{"host": host.record.ID})
}

func writeHostSendError(w http.ResponseWriter, host *pairedHost, method string, err error) {
	if method == http.MethodGet || method == http.MethodHead {
		writeHostReadError(w, host, err)
		return
	}
	writeHostError(w, host, err)
}

const maxForwardedBodyBytes = uploads.MaxFileBytes + 1

func (d *Daemon) forwardHostRequest(w http.ResponseWriter, r *http.Request, host *pairedHost, method string, query url.Values, body []byte) {
	header := http.Header{}
	if key := r.Header.Get(actionIdempotencyHeader); key != "" {
		header.Set(actionIdempotencyHeader, key)
	}
	if contentType := r.Header.Get("Content-Type"); body != nil && contentType != "" {
		header.Set("Content-Type", contentType)
	}
	response, err := host.client.Do(r.Context(), method, apiPath(r.URL.Path), query, body, header)
	if err != nil {
		writeHostSendError(w, host, method, err)
		return
	}
	d.writeHostResponse(w, host, response)
}

func (d *Daemon) writeHostResponse(w http.ResponseWriter, host *pairedHost, response *http.Response) {
	answer, err := d.readHostAnswer(host, response)
	if errors.Is(err, errHostAnswerTooLarge) {
		writeAPIErrorWith(w, http.StatusBadGateway, "host_answer_too_large", fmt.Sprintf("Host %s answered with more than %d MiB.", host.record.Name, maxHostAnswerBytes>>20), map[string]any{"host": host.record.ID})
		return
	}
	if err != nil {
		writeHostError(w, host, err)
		return
	}
	answer.write(w)
}

type hostAnswer struct {
	status  int
	header  http.Header
	payload []byte
}

const maxHostAnswerBytes = max(32<<20, transcript.MaxSentFileBytes)

var errHostAnswerTooLarge = errors.New("host answer too large")

func (d *Daemon) readHostAnswer(host *pairedHost, response *http.Response) (hostAnswer, error) {
	defer response.Body.Close()
	payload, err := io.ReadAll(io.LimitReader(response.Body, maxHostAnswerBytes+1))
	if err != nil {
		return hostAnswer{}, err
	}
	if int64(len(payload)) > maxHostAnswerBytes {
		return hostAnswer{}, errHostAnswerTooLarge
	}
	contentType := response.Header.Get("Content-Type")
	if strings.Contains(contentType, "application/json") && len(bytes.TrimSpace(payload)) > 0 {
		if qualified, qualifyErr := hosts.QualifyJSON(host.record.ID, d.hostIdentity().ID, payload); qualifyErr == nil {
			payload = qualified
		}
	}
	header := http.Header{}
	for _, key := range []string{"Content-Type", "Content-Disposition", "Cache-Control"} {
		if value := response.Header.Get(key); value != "" {
			header.Set(key, value)
		}
	}
	for _, policy := range response.Header.Values("Content-Security-Policy") {
		header.Add("Content-Security-Policy", policy)
	}
	return hostAnswer{status: response.StatusCode, header: header, payload: payload}, nil
}

func (a hostAnswer) write(w http.ResponseWriter) {
	for key, values := range a.header {
		w.Header()[key] = values
	}
	w.WriteHeader(a.status)
	_, _ = w.Write(a.payload)
}
