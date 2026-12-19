package daemon

import (
	"bytes"
	"io"
)

// redactingBody replaces the key wherever a streamed answer repeats it. It
// holds back only an ending that could start the key, so a stream that
// flushes whole events is passed on as it arrives.
type redactingBody struct {
	src     io.ReadCloser
	key     []byte
	pending []byte
	out     []byte
	err     error
	buf     []byte
}

func newRedactingBody(src io.ReadCloser, key string) *redactingBody {
	return &redactingBody{src: src, key: []byte(key), buf: make([]byte, 32<<10)}
}

func (r *redactingBody) Read(p []byte) (int, error) {
	for len(r.out) == 0 {
		if r.err != nil {
			if len(r.pending) > 0 {
				r.out, r.pending = r.pending, nil
				break
			}
			return 0, r.err
		}
		n, err := r.src.Read(r.buf)
		r.err = err
		data := bytes.ReplaceAll(append(r.pending, r.buf[:n]...), r.key, []byte(extensionFetchRedacted))
		hold := keyPrefixSuffix(data, r.key)
		r.out, r.pending = data[:len(data)-hold], bytes.Clone(data[len(data)-hold:])
	}
	n := copy(p, r.out)
	r.out = r.out[n:]
	return n, nil
}

func (r *redactingBody) Close() error { return r.src.Close() }

func keyPrefixSuffix(data, key []byte) int {
	for size := min(len(key)-1, len(data)); size > 0; size-- {
		if bytes.HasSuffix(data, key[:size]) {
			return size
		}
	}
	return 0
}
