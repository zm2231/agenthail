package daemon

import (
	"context"
	"slices"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/registry"
)

type presentationClock struct {
	sync.Mutex
	epoch        string
	sequence     uint64
	views        []*sessionViewBuild
	slots        map[string]chan struct{}
	hits, builds uint64
	fingerprints presentationFingerprints
	uncached     bool
	clock        func() time.Time
	building     func(scope string)
}

func (p *presentationClock) now() time.Time {
	if p.clock != nil {
		return p.clock().UTC()
	}
	return time.Now().UTC()
}

func (p *presentationClock) bootEpoch() string {
	p.Lock()
	defer p.Unlock()
	return p.bootEpochLocked()
}

func (p *presentationClock) bootEpochLocked() string {
	if p.epoch == "" {
		p.epoch = uuid.NewString()
	}
	return p.epoch
}

func (p *presentationClock) advance() (string, uint64, time.Time) {
	p.Lock()
	defer p.Unlock()
	p.sequence++
	return p.bootEpochLocked(), p.sequence, p.now()
}

func (p *presentationClock) cached(capture sessionViewCapture) *sessionViewBuild {
	p.Lock()
	defer p.Unlock()
	for i, build := range p.views {
		if build.fresh(capture.key, capture.now) {
			p.views = slices.Insert(slices.Delete(p.views, i, i+1), 0, build)
			p.hits++
			return build
		}
	}
	return nil
}

func (k sessionViewCacheKey) sameFacts(other sessionViewCacheKey) bool {
	return k.catalog == other.catalog && k.heldWork == other.heldWork
}

// store keeps a build unless one captured later has seen other facts, which this one could only hide.
func (p *presentationClock) store(build *sessionViewBuild) {
	p.Lock()
	defer p.Unlock()
	p.builds++
	if slices.ContainsFunc(p.views, func(old *sessionViewBuild) bool {
		return !old.key.sameFacts(build.key) && old.sequence > build.sequence
	}) {
		return
	}
	p.views = slices.DeleteFunc(p.views, func(old *sessionViewBuild) bool {
		return !old.key.sameFacts(build.key) || old.key == build.key
	})
	p.views = slices.Insert(p.views, 0, build)
	if len(p.views) > sessionViewCacheSize {
		p.views = slices.Delete(p.views, sessionViewCacheSize, len(p.views))
	}
}

func (p *presentationClock) takeSlot(ctx context.Context, scope string) (func(), error) {
	p.Lock()
	if p.slots == nil {
		p.slots = map[string]chan struct{}{}
	}
	slot := p.slots[scope]
	if slot == nil {
		slot = make(chan struct{}, 1)
		p.slots[scope] = slot
	}
	p.Unlock()
	select {
	case slot <- struct{}{}:
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	release := func() { <-slot }
	if err := ctx.Err(); err != nil {
		release()
		return nil, err
	}
	return release, nil
}

type presentationRead struct {
	registry.CatalogPresentation
	projections map[string]presentationFingerprint
}

func (d *Daemon) readCatalogPresentation(ctx context.Context, request sessionViewRequest, cache *presentationFingerprints) (presentationRead, error) {
	load := d.Registry.ReadCurrentCatalogPresentation
	if request.Scope == "all" || request.Scope == "archived" || request.Filters.Query != "" {
		load = d.Registry.ReadCatalogPresentation
	}
	held := cache.reader()
	read, err := load(ctx, held.stale)
	if err != nil {
		return presentationRead{}, err
	}
	reset := !held.valid(read.HostEpoch)
	if reset {
		held = presentationReader{projections: map[string]presentationFingerprint{}}
		if read, err = load(ctx, func(string, uint64) bool { return true }); err != nil {
			return presentationRead{}, err
		}
	}
	if err := held.decode(read); err != nil {
		return presentationRead{}, err
	}
	cache.adopt(read, held.projections, reset)
	return presentationRead{CatalogPresentation: read, projections: held.projections}, nil
}

func (d *Daemon) sessionViewBuildFor(ctx context.Context, request sessionViewRequest) (*sessionViewBuild, sessionViewCapture, error) {
	p := &d.presentation
	capture, err := d.captureSessionView(ctx, request)
	if err != nil {
		return nil, capture, err
	}
	if p.uncached {
		build, err := d.buildSessionView(ctx, request, capture, &presentationFingerprints{})
		return build, capture, err
	}
	if build := p.cached(capture); build != nil {
		return build, capture, nil
	}
	release, err := p.takeSlot(ctx, request.Scope)
	if err != nil {
		return nil, capture, err
	}
	defer release()
	if capture, err = d.captureSessionView(ctx, request); err != nil {
		return nil, capture, err
	}
	if build := p.cached(capture); build != nil {
		return build, capture, nil
	}
	// A build outlives its request's cancel, or a run of readers that each give up midway would leave the scope unbuilt.
	buildCtx, end := context.WithCancel(context.WithoutCancel(ctx))
	defer end()
	if dashboard := d.dashboard.Load(); dashboard != nil {
		defer context.AfterFunc(dashboard.lifetime(), end)()
	}
	build, err := d.buildSessionView(buildCtx, request, capture, &p.fingerprints)
	if err != nil {
		return nil, capture, err
	}
	p.store(build)
	return build, capture, nil
}

func (d *Daemon) readSessionView(ctx context.Context, request sessionViewRequest) (SessionViewSnapshot, error) {
	build, capture, err := d.sessionViewBuildFor(ctx, request)
	if err != nil {
		return SessionViewSnapshot{}, err
	}
	view := build.view
	view.AsOf = capture.now
	if request.Revision != "" && request.Revision != view.Revision {
		return SessionViewSnapshot{}, errPresentationChanged
	}
	result := SessionViewSnapshot{PresentationPosition: PresentationPosition{HostID: build.key.host.ID, Epoch: capture.key.epoch, Sequence: capture.sequence}, Sessions: []dashboardSession{}, Counts: map[string]int{}, HostEpoch: build.hostEpoch, CatalogSeq: build.seq}
	result.TotalSessions = view.Counts[request.Scope].Sessions
	for scope, count := range view.Counts {
		result.Counts[scope] = count.Families
	}
	var selected []string
	if len(request.IDs) > 0 {
		allowed := map[string]bool{}
		for _, family := range view.Families {
			for _, member := range family.Members {
				allowed[member.ID] = true
			}
		}
		for _, id := range request.IDs {
			if !allowed[id] {
				return SessionViewSnapshot{}, errPresentationMember
			}
			selected = append(selected, id)
		}
		view.Families = []SessionViewFamily{}
	} else {
		families := view.Families
		if request.Filters.Collapsed {
			families = collapsedFamilies(view)
		}
		rest := familiesAfter(families, request.After)
		end := min(request.Limit, len(rest))
		if end < len(rest) {
			result.NextCursor = encodeSessionViewCursor(request, rest[end-1].key)
		}
		view.Families = rest[:end]
		for _, family := range view.Families {
			if !request.Members {
				selected = append(selected, family.RootID)
				continue
			}
			for _, member := range family.Members {
				selected = append(selected, member.ID)
			}
		}
	}
	for _, id := range selected {
		result.Sessions = append(result.Sessions, *build.rows[id])
	}
	result.View = &view
	d.servedPage(request, result)
	return result, nil
}
