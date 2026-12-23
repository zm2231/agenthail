package httpdrain

import (
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"testing"
	"time"
)

var errStopping = errors.New("stopping")

type answer struct {
	status int
	body   string
	err    error
}

func serve(t *testing.T, handler http.HandlerFunc) (*Server, string) {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	server := New(&http.Server{Handler: handler})
	go server.Serve(listener)
	t.Cleanup(func() { server.Close(errStopping, 5*time.Second) })
	return server, listener.Addr().String()
}

func ask(method, address string) <-chan answer {
	got := make(chan answer, 1)
	go func() {
		request, _ := http.NewRequest(method, "http://"+address+"/thing", nil)
		response, err := (&http.Client{Transport: &http.Transport{}}).Do(request)
		if err != nil {
			got <- answer{err: err}
			return
		}
		defer response.Body.Close()
		body, err := io.ReadAll(response.Body)
		got <- answer{response.StatusCode, string(body), err}
	}()
	return got
}

func closeIn(t *testing.T, server *Server, least, most time.Duration) []Held {
	t.Helper()
	began := time.Now()
	held := server.Close(errStopping, 5*time.Second)
	if took := time.Since(began); took < least || took > most {
		t.Fatalf("closing took %s; want %s to %s", took, least, most)
	}
	return held
}

func TestAConnectionThatNeverSentARequestDoesNotHoldTheClose(t *testing.T) {
	server, address := serve(t, func(http.ResponseWriter, *http.Request) {})
	conn, err := net.Dial("tcp", address)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	time.Sleep(50 * time.Millisecond)
	closeIn(t, server, 0, 900*time.Millisecond)
}

func TestAStreamEndsAtOnceWithTheCause(t *testing.T) {
	started, cause := make(chan struct{}), make(chan error, 1)
	server, address := serve(t, func(w http.ResponseWriter, r *http.Request) {
		Stream(r.Context())
		close(started)
		<-r.Context().Done()
		cause <- context.Cause(r.Context())
	})
	ask(http.MethodGet, address)
	<-started
	if held := closeIn(t, server, 0, 900*time.Millisecond); len(held) != 0 {
		t.Fatalf("the stream was reported as held: %+v", held)
	}
	if err := <-cause; !errors.Is(err, errStopping) {
		t.Fatalf("the stream ended with %v", err)
	}
}

func TestAReadIsCutAfterItsGraceAndAChangeIsLeftToFinish(t *testing.T) {
	for _, test := range []struct {
		method      string
		cut         bool
		least, most time.Duration
	}{
		{http.MethodGet, true, ReadGrace, 2 * time.Second},
		{http.MethodPost, false, 1900 * time.Millisecond, 4 * time.Second},
	} {
		t.Run(test.method, func(t *testing.T) {
			t.Parallel()
			started := make(chan struct{})
			server, address := serve(t, func(w http.ResponseWriter, r *http.Request) {
				close(started)
				select {
				case <-time.After(2 * time.Second):
					io.WriteString(w, "done")
				case <-r.Context().Done():
				}
			})
			got := ask(test.method, address)
			<-started
			held := closeIn(t, server, test.least, test.most)
			if len(held) != 1 || held[0].Name != test.method+" /thing" || held[0].Cut != test.cut {
				t.Fatalf("held=%+v", held)
			}
			if reply := <-got; !test.cut && (reply.err != nil || reply.body != "done") {
				t.Fatalf("the change was answered %+v; want its result", reply)
			}
		})
	}
}

func TestACallThatIgnoresItsCancelDoesNotHoldTheClose(t *testing.T) {
	started, release := make(chan struct{}), make(chan struct{})
	defer close(release)
	server, address := serve(t, func(http.ResponseWriter, *http.Request) {
		close(started)
		<-release
	})
	ask(http.MethodGet, address)
	<-started
	closeIn(t, server, ReadGrace, 3*time.Second)
}

func TestAChangeWithLittleTimeLeftIsCanceledAndReported(t *testing.T) {
	for _, grace := range []time.Duration{0, 200 * time.Millisecond} {
		started, ended := make(chan struct{}), make(chan error, 1)
		server, address := serve(t, func(w http.ResponseWriter, r *http.Request) {
			close(started)
			<-r.Context().Done()
			ended <- context.Cause(r.Context())
		})
		ask(http.MethodPost, address)
		<-started
		began := time.Now()
		held := server.Close(errStopping, grace)
		if took := time.Since(began); took > 900*time.Millisecond || len(held) != 1 || !held[0].Cut {
			t.Fatalf("with %s left the close took %s and held %+v", grace, took, held)
		}
		if err := <-ended; !errors.Is(err, errStopping) {
			t.Fatalf("the change ended with %v", err)
		}
	}
}
