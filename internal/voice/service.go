package voice

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"sync"
	"sync/atomic"
	"time"

	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/surface"
)

type Service struct {
	closeOnce sync.Once
	// mu guards the state and is never held across I/O.
	mu sync.Mutex
	// op keeps the actions that do I/O in arrival order.
	op          sync.Mutex
	applying    sync.WaitGroup
	call        context.Context
	cancelCall  context.CancelFunc
	saving      chan struct{}
	generation  uint64
	written     uint64
	unsaved     []byte
	callLog     *callLog
	spoken      []spokenRequest
	open        []utterance
	settled     map[string]bool          // utterances this call delivered, kept or held
	kept        map[string]keptUtterance // until sent on
	deliverNext bool
	answerFor   []string // open utterances when the model's current reply began
	delivering  bool
	cycled      func()
	// interruptPoll ends the poll in flight, so a call that changes its
	// cursor is read at once rather than after the poll's wait.
	interruptPoll context.CancelFunc
	// effects is work queued under s.mu that runs, in order, once the lock is
	// released. logWrites is the call log's own, so a slow effect never
	// delays what a client reads.
	effects                 *queue
	logWrites               *queue
	provider                Provider
	path                    string
	state                   diskState
	cursor                  Cursor
	lastSeen                atomic.Int64
	published               atomic.Pointer[snapshot]
	running                 bool
	register                func(context.Context, surface.Session) error
	loadErr                 error
	boundAttempt            string
	eventGap                bool
	disconnectedAt          time.Time
	target                  TargetResolver
	leads                   Leads
	dispatcher              Deliverer
	setOperatorSourceActive func(session *surface.Session, active bool)
	stream                  SessionStreamProvider
	operatorSourceActive    bool
	clock                   clock
	background              context.Context
	stop                    context.CancelFunc
	tasks                   sync.WaitGroup
	closed                  bool
	speechTimeout           time.Duration
	logf                    func(format string, args ...any)
	briefer                 Briefer
	follow                  *follower
	replies                 []queuedReply
	replying                bool
	// rewait marks a poll ended to recompute its wait, so it is not reported as failed.
	rewait     bool
	lastSpeech time.Time
	listening  bool
	connected  chan struct{}
}

func New(path string, provider Provider, register func(context.Context, surface.Session) error) *Service {
	return newService(path, provider, register, nil, delivery.Dispatcher{}, nil, nil, systemClock)
}

// A session-bound call follows its session's journal, so targets come with a stream.
func NewWithTargetsAndOperatorSourceAndStream(path string, provider Provider, register func(context.Context, surface.Session) error, target TargetResolver, dispatcher Deliverer, setOperatorSourceActive func(session *surface.Session, active bool), stream SessionStreamProvider) *Service {
	return newService(path, provider, register, target, dispatcher, setOperatorSourceActive, stream, systemClock)
}

func newService(path string, provider Provider, register func(context.Context, surface.Session) error, target TargetResolver, dispatcher Deliverer, setOperatorSourceActive func(session *surface.Session, active bool), stream SessionStreamProvider, clock clock) *Service {
	s := &Service{path: path, provider: provider, register: register, target: target, dispatcher: dispatcher, setOperatorSourceActive: setOperatorSourceActive, stream: stream, clock: clock, speechTimeout: delegatedSpeechTimeout, saving: make(chan struct{}, 1)}
	s.background, s.stop = context.WithCancel(context.Background())
	s.effects, s.logWrites = newQueue(&s.mu), newQueue(&s.mu)
	s.state.State = State{Protocol: 1, Phase: "idle"}
	data, err := os.ReadFile(path)
	if err == nil {
		if len(data) > 2<<20 {
			s.loadErr = errors.New("voice state exceeds its size limit")
		} else {
			s.loadErr = json.Unmarshal(data, &s.state)
		}
		if s.state.State.Protocol != 1 {
			s.loadErr = errors.New("unsupported voice state version")
		}
		if s.active() {
			s.state.State.Phase = "unknown"
			s.state.State.fail("The host restarted. End the previous call before reconnecting; agent work is retained.")
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		s.loadErr = err
	}
	s.resumeCallLog()
	s.syncOperatorSourceActive()
	s.published.Store(s.capture())
	go s.effects.run()
	go s.logWrites.run()
	return s
}

func (s *Service) syncOperatorSourceActive() {
	active := s.active()
	if active == s.operatorSourceActive {
		return
	}
	s.operatorSourceActive = active
	if s.state.State.Session == nil || s.setOperatorSourceActive == nil {
		return
	}
	session, hold := *s.state.State.Session, s.setOperatorSourceActive
	s.later(func() { hold(&session, active) })
}

// later queues work that must not run under s.mu, such as closing a
// connection or holding a session source. It runs after the lock is released,
// in the order it was queued. The caller holds s.mu.
func (s *Service) later(effect func()) {
	s.effects.add(effect)
}

// queue runs work queued under mu, in order, with mu released.
type queue struct {
	mu      *sync.Mutex
	work    []func()
	wake    *sync.Cond
	stopped bool
	done    chan struct{}
}

func newQueue(mu *sync.Mutex) *queue {
	return &queue{mu: mu, wake: sync.NewCond(mu), done: make(chan struct{})}
}

// add queues work. The caller holds q.mu.
func (q *queue) add(work func()) {
	q.work = append(q.work, work)
	q.wake.Signal()
}

// stop ends the queue once its work is done. The caller holds q.mu.
func (q *queue) stop() {
	q.stopped = true
	q.wake.Signal()
}

func (q *queue) run() {
	defer close(q.done)
	q.mu.Lock()
	for {
		for len(q.work) == 0 && !q.stopped {
			q.wake.Wait()
		}
		if len(q.work) == 0 {
			q.mu.Unlock()
			return
		}
		work := q.work[0]
		q.work = q.work[1:]
		q.mu.Unlock()
		work()
		q.mu.Lock()
	}
}

// release frees the event source of the call whose cursor this is. The
// caller holds s.mu.
func (s *Service) release(threadID string, cursor Cursor) {
	s.later(func() { s.provider.Release(threadID, cursor) })
}

// Close stops the service's background work. It cancels the service context,
// refuses later actions, waits for actions and service work in progress, so
// nothing writes the state file after it returns, and releases the call's
// event source. Calls after the first do nothing.
func (s *Service) Close() {
	s.closeOnce.Do(s.close)
}

func (s *Service) close() {
	s.stop()
	s.mu.Lock()
	s.closed = true
	s.unlock()
	s.applying.Wait()
	s.tasks.Wait()
	s.mu.Lock()
	if s.provider != nil && s.state.State.Session != nil {
		s.release(s.state.State.Session.ID, s.cursor)
	}
	s.effects.stop()
	s.logWrites.stop()
	s.unlock()
	<-s.effects.done
	<-s.logWrites.done
	_ = s.flush()
	s.saving <- struct{}{}
	<-s.saving
}

// spawn starts background work the service owns, unless it is closed. The
// caller holds s.mu.
func (s *Service) spawn(task func()) bool {
	if s.closed {
		return false
	}
	s.tasks.Add(1)
	go func() {
		defer s.tasks.Done()
		task()
	}()
	return true
}
