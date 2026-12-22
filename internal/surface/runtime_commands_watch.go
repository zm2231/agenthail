package surface

import (
	"context"
	"sync"
	"time"
)

// A folder listing waits on the host, which kills its own listing at 15s.
const commandsListTimeout = 20 * time.Second

// The hosted window lookup waits at most 5s on a host that does not answer.
const contextReadTimeout = 20 * time.Second

// A state is read off the stream's loop so a slow read never holds a timeline
// event back.
type StateWatch struct {
	refresh chan struct{}
	cancel  context.CancelFunc
	done    chan struct{}
}

func WatchCommands(ctx context.Context, list func(context.Context) (*RuntimeCommands, error), onEvent func(StreamEvent)) *StateWatch {
	var sent *RuntimeCommands
	var version uint64
	return watchState(ctx, commandsListTimeout, func(ctx context.Context) (StreamEvent, bool) {
		commands, err := list(ctx)
		if err != nil || commands == nil || SameRuntimeCommands(sent, commands) {
			return StreamEvent{}, false
		}
		sent = commands
		version++
		return StreamEvent{ID: "commands", ProviderKey: "commands", Version: version, Operation: "replace", Kind: "commands", Commands: commands}, true
	}, onEvent)
}

// WatchContext sends every reading. The session source reads the usage again
// with the session's current record and keeps only a changed figure, so
// comparing here, against the record the stream started with, could hide one.
func WatchContext(ctx context.Context, read func(context.Context) (*ContextUsage, error), onEvent func(StreamEvent)) *StateWatch {
	return watchState(ctx, contextReadTimeout, func(ctx context.Context) (StreamEvent, bool) {
		usage, err := read(ctx)
		return StreamEvent{Kind: "context", Context: usage}, err == nil && usage != nil
	}, onEvent)
}

func watchState(ctx context.Context, timeout time.Duration, read func(context.Context) (StreamEvent, bool), onEvent func(StreamEvent)) *StateWatch {
	ctx, cancel := context.WithCancel(ctx)
	w := &StateWatch{refresh: make(chan struct{}, 1), cancel: cancel, done: make(chan struct{})}
	w.refresh <- struct{}{}
	go func() {
		defer close(w.done)
		for {
			select {
			case <-ctx.Done():
				return
			case <-w.refresh:
			}
			readCtx, stop := context.WithTimeout(ctx, timeout)
			event, changed := read(readCtx)
			stop()
			if changed && ctx.Err() == nil {
				onEvent(event)
			}
		}
	}()
	return w
}

func (w *StateWatch) Refresh() {
	if w == nil {
		return
	}
	select {
	case w.refresh <- struct{}{}:
	default:
	}
}

func (w *StateWatch) Stop() {
	if w == nil {
		return
	}
	w.cancel()
	<-w.done
}

func SerializedEvents(onEvent func(StreamEvent)) func(StreamEvent) {
	var mu sync.Mutex
	return func(event StreamEvent) {
		mu.Lock()
		defer mu.Unlock()
		onEvent(event)
	}
}

func SameRuntimeCommands(a, b *RuntimeCommands) bool {
	if a == nil || b == nil || a.Unavailable != b.Unavailable || len(a.Commands) != len(b.Commands) {
		return false
	}
	for i := range a.Commands {
		if a.Commands[i] != b.Commands[i] {
			return false
		}
	}
	return true
}
