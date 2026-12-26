package daemon

import (
	"bytes"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
)

func createBody(t *testing.T, cwd string) string {
	t.Helper()
	body, err := json.Marshal(map[string]string{"action": "session-create", "surface": "codex", "message": "start once", "cwd": cwd})
	if err != nil {
		t.Fatal(err)
	}
	return string(body)
}

func TestACreateAskedAgainUnderItsKeyReturnsTheFirstChat(t *testing.T) {
	fake := idempotencyFake()
	started, release := make(chan struct{}), make(chan struct{})
	fake.startHook = func() {
		close(started)
		<-release
	}
	r, handler := openIdempotencyFixture(t, registrytest.Path(t), fake)
	token, body := pairedControlToken(t, r), createBody(t, t.TempDir())

	first := make(chan *httptest.ResponseRecorder, 1)
	go func() { first <- serveV1Action(handler, body, "create-once", token) }()
	<-started
	assertActionSubmitted(t, serveV1Action(handler, body, "create-once", token))
	close(release)
	created := <-first
	if created.Code != http.StatusCreated {
		t.Fatalf("create status=%d body=%s", created.Code, created.Body.String())
	}
	again := serveV1Action(handler, body, "create-once", token)
	if again.Code != created.Code || again.Body.String() != created.Body.String() {
		t.Fatalf("asked again=%d %s, want the first answer %s", again.Code, again.Body.String(), created.Body.String())
	}
	if len(fake.startOptions) != 1 {
		t.Fatalf("starts=%d, want 1", len(fake.startOptions))
	}
}

func TestACreateOnAnotherHostAskedAgainReturnsTheFirstChat(t *testing.T) {
	local, remote, record := pairedFederation(t)
	action := map[string]string{"action": "session-create", "host": "vps", "surface": "codex", "message": "start once", "cwd": t.TempDir()}
	remote.gate.drops.Store(everyAnswer)
	lost := local.keyedAction(t, "create-there", action)
	if lost.Code != http.StatusGatewayTimeout || apiErrorCode(t, lost) != "host_outcome_unknown" {
		t.Fatalf("lost answer status=%d body=%s", lost.Code, lost.Body.String())
	}
	remote.gate.drops.Store(0)
	again := local.keyedAction(t, "create-there", action)
	if again.Code != http.StatusCreated || !bytes.Contains(again.Body.Bytes(), []byte(hosts.Qualify(record.ID, "started"))) {
		t.Fatalf("asked again=%d %s, want the chat the host started", again.Code, again.Body.String())
	}
	if len(remote.fake.startOptions) != 1 || len(local.fake.startOptions) != 0 {
		t.Fatalf("starts there=%d here=%d, want one there", len(remote.fake.startOptions), len(local.fake.startOptions))
	}
}

func TestACreateInterruptedByARestartStaysUnknownAndNeverStartsAgain(t *testing.T) {
	path := registrytest.Path(t)
	fake := idempotencyFake()
	var r *registry.Registry
	fake.startHook = func() { _ = r.Close() }
	r, handler := openIdempotencyFixture(t, path, fake)
	token, body := pairedControlToken(t, r), createBody(t, t.TempDir())
	serveV1Action(handler, body, "create-cut", token)
	if len(fake.startOptions) != 1 {
		t.Fatalf("starts before the restart=%d", len(fake.startOptions))
	}
	after := idempotencyFake()
	_, restarted := openIdempotencyFixture(t, path, after)
	for range 2 {
		assertAPIV1Error(t, serveV1Action(restarted, body, "create-cut", token), http.StatusConflict, "action_outcome_unknown")
	}
	if len(after.startOptions) != 0 {
		t.Fatalf("starts after the restart=%d, want none", len(after.startOptions))
	}
}

func TestACreateWithAnAmbiguousStartRepeatsItsAnswerAndNeverStartsAgain(t *testing.T) {
	fake := idempotencyFake()
	fake.startRefused = surface.DeliveryOutcomeUnknown(errors.New("the provider went quiet"))
	r, handler := openIdempotencyFixture(t, registrytest.Path(t), fake)
	token, body := pairedControlToken(t, r), createBody(t, t.TempDir())
	for range 2 {
		assertAPIV1Error(t, serveV1Action(handler, body, "create-quiet", token), http.StatusBadGateway, "create_unknown")
	}
	if len(fake.startOptions) != 1 {
		t.Fatalf("starts=%d, want 1", len(fake.startOptions))
	}
}

func TestACreateReceiptBelongsToOnePairingAndLastsItsRetention(t *testing.T) {
	fake := idempotencyFake()
	r, handler := openIdempotencyFixture(t, registrytest.Path(t), fake)
	token, body := pairedControlToken(t, r), createBody(t, t.TempDir())
	serveV1Action(handler, body, "create-kept", token)
	prune := func(age time.Duration) {
		t.Helper()
		if _, err := r.PruneActionReceipts(time.Now().Add(age-actionReceiptRetention), actionReceiptPruneBatch); err != nil {
			t.Fatal(err)
		}
	}
	prune(actionReceiptRetention - time.Hour)
	serveV1Action(handler, body, "create-kept", token)
	if len(fake.startOptions) != 1 {
		t.Fatalf("starts within the retention=%d, want 1", len(fake.startOptions))
	}
	serveV1Action(handler, body, "create-kept", pairedControlToken(t, r))
	if len(fake.startOptions) != 2 {
		t.Fatalf("starts after pairing again=%d, want 2: a receipt belongs to one pairing", len(fake.startOptions))
	}
	prune(actionReceiptRetention + time.Hour)
	serveV1Action(handler, body, "create-kept", token)
	if len(fake.startOptions) != 3 {
		t.Fatalf("starts after the retention=%d, want 3: the receipt is gone", len(fake.startOptions))
	}
}
