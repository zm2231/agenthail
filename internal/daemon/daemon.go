package daemon

import (
	"context"
	"fmt"
	"log"
	"net"
	"os"
	"os/signal"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"golang.org/x/sync/singleflight"

	"github.com/zm2231/agenthail/internal/acphost"
	"github.com/zm2231/agenthail/internal/browserhost"
	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/daemon/usage"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/filewake"
	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/notify"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/simhost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/uploads"
	"github.com/zm2231/agenthail/internal/views"
	"github.com/zm2231/agenthail/internal/voice"
)

const (
	defaultPollInterval      = 5 * time.Second
	catalogDiscoveryInterval = 30 * time.Second
	catalogStatusInterval    = time.Second
	// deliveryProblemInterval is how often settled delivery problems withdraw their asks.
	deliveryProblemInterval = 10 * time.Second
	// pendingLaunchLifetime holds a launched session's name while discovery
	// looks for it, once per catalogDiscoveryInterval.
	pendingLaunchLifetime = 5 * time.Minute
	// pendingLaunchRetention keeps a launch past its name's lifetime, so a
	// session found late still takes the name if no one else has.
	pendingLaunchRetention = 24 * time.Hour
	startNameMargin        = 30 * time.Second
)

type Daemon struct {
	messages             messageAnnouncer
	readOpens            singleflight.Group
	presentation         presentationClock
	savedPages           savedPages
	coordinatorNow       func() time.Time
	Registry             *registry.Registry
	webSessions          webSessions
	tailnetPaths         tailnetPathCache
	sessionFiles         sessionFileLists
	claudeConfigRootsMu  sync.Mutex
	claudeConfigRootsAt  time.Time
	claudeConfigRootList []surface.ClaudeConfigRoot
	claudeUsage          usage.ClaudeCache
	proxyUsage           usage.ProxyCache
	claudePoolHealth     claudePoolHealth
	coordinatorMu        sync.Mutex
	pollInterval         time.Duration
	Surfaces             []surface.Surface
	log                  *log.Logger
	extensionPortsOff    bool
	extensionPortHolders portHolders
	catalogGaps          catalogRuntimeGaps
	idleHolds            idleCompactionHolds
	idleWake             chan struct{}
	retiringDecisions    retiringDecisions
	unnamedCallers       unnamedCallers
	actionRuns           actionRuns
	errorMu              sync.Mutex
	observeErrors        map[string]observedError
	ui                   *uiState
	retryMu              sync.Mutex
	observeRetry         map[string]observeRetry
	notificationMu       sync.Mutex
	notificationArmed    map[string]bool
	turnPushes           *turnPushes
	waitingLocks         sync.Map
	terminalPeerHolds    sync.Map
	permissionMu         sync.Mutex
	permissionTold       map[string]string
	permissionReopened   map[string]bool
	builtAt              time.Time
	deliveryAskMu        sync.Mutex
	ledgerAskMu          sync.Mutex
	ledgerAskDue         map[string]bool
	ledgerAskSync        sync.Mutex
	catalogNudge         chan struct{}
	presence             catalogPresence
	catalogView          catalogViewCache
	leads                leadWatch
	observerNudge        chan struct{}
	mcpStall             mcpStall
	// catalogSelected, when set, runs after a catalog publication has chosen
	// what a session waits on and before its row commits.
	catalogSelected func(sessionID string)
	// catalogStatusPassed, when set, runs after each timed status pass.
	catalogStatusPassed func()
	// waitingContended, when set, runs when a session's waiting lock is held
	// by another caller and this one is about to wait for it.
	waitingContended func(sessionID string)
	// credentialRead, when set, runs after an MCP request's session
	// credential is read and before the request is let through or refused.
	credentialRead func()
	// notifyDesktop shows a desktop notification; it is NotifyRequest outside
	// tests.
	notifyDesktop func(title, message, sessionID, identifier, requestID string, actions notify.Buttons) error
	// withdrawDesktop removes a desktop notification; it is
	// WithdrawNotification outside tests.
	withdrawDesktop func(identifier string) error
	// withdrawing holds the asks whose notification withdraw is being sent.
	withdrawMu   sync.Mutex
	withdrawing  map[string]bool
	background   *backgroundWork
	triggers     *triggerService
	events       *eventHub
	catalog      *catalogHub
	decisions    *decisionsRevision
	catalogEnded *catalogEnded
	// reviewNoticeFailures holds the review notices that failed this sweep, each logged once.
	reviewNoticeFailures sweepFailures
	// catalogLiveMu guards catalogLive, which discovery replaces and the
	// status pass reads from its own goroutine. It is held only for map
	// reads and writes; a session's waiting lock orders its row and entry.
	catalogLiveMu     sync.Mutex
	catalogLive       map[string]*catalogLiveSession
	catalogIdentities *projectresolve.CatalogIdentityCache
	repositoryKeys    repositoryKeyWatch
	// projectWrites runs one add, join, share, unjoin or removal of this
	// host's projects at a time, so none acts on a plan another changed.
	projectWrites   sync.Mutex
	heldWorkVersion atomic.Uint64
	heldWorkRows    heldWorkCache
	ledger          *ledger.Store
	ledgerHub       *ledgerChangeHub
	ledgerBoards    ledgerBoardWatch
	ledgerSync      ledgerSyncHealth
	ledgerTold      ledgerTold
	backlog         backlogWatch
	ledgerClaims    ledgerClaims
	sorter          *ledgerSorter
	embedder        *ledgerEmbedder
	judge           *turnJudge
	contexts        *messageContexts
	checks          checkerRunner
	g2              *g2Counter
	delivered       deliveredWords
	notPerson       promptMarks
	moveHolds       moveHolds
	// movedRowPatience is how long a completed move's placeholder waits for
	// the target to list the session before the source asks it; zero is two
	// discovery intervals.
	movedRowPatience time.Duration
	// catalogProjectUnarchived is set by either catalog goroutine when a
	// session's activity unarchived its project.
	catalogProjectUnarchived atomic.Bool
	catalogReidentified      atomic.Uint64
	catalogReidentifying     atomic.Bool
	sources                  *sessionSourceManager
	sourceHoldMu             sync.Mutex
	surfaceHealthMu          sync.Mutex
	surfaceHealth            map[surface.SurfaceKind]dashboardSurface
	sourceHolds              map[string]map[string]func()
	dashboard                atomic.Pointer[dashboardServer]
	voice                    atomic.Pointer[voice.Service]
	codexForward             atomic.Pointer[codexDesktopForward]
	voiceGateOff             sync.Map
	transportResolver        *SessionTransportResolver
	claudeHost               *claudehost.Manager
	claudeHostFollowed       claudeHostFollow
	acpHost                  *acphost.Manager
	browserHost              *browserhost.Manager
	simHost                  *simhost.Host
	simStatusMu              sync.Mutex
	simStatus                simhost.Status
	simStatusAt              time.Time
	simProbing               chan struct{}
	simForwarded             map[string]map[string]bool
	simOwnersMu              sync.Mutex
	simOwners                map[string]*simulatorOwner
	extensions               *extensionRuntime
	build                    buildinfo.Identity
	startup                  daemonStartup
	dashboardListener        net.Listener
	identityMu               sync.RWMutex
	identity                 registry.HostIdentity
	federation               *federation
	network                  networkState
	remoteOnce               sync.Once
	remote                   *remoteMCP
	remoteIdle               time.Duration
	remoteExtensions         *remoteExtensions
	uploads                  *uploads.Store
	views                    *views.Store
	limitStops               *limitStops
	goalSweep                *goalSweeper
	workClean                sync.Mutex
	workWake                 chan struct{}
	launchStart              sync.Mutex
	launchWake               chan struct{}
	workCreating             creatingWork
	github                   github.Client
	localGitHub              github.Client
	prs                      *prwatch.Watcher
	taskGoals                taskGoalReads
	hostGoalStops            hostGoalStops
	taskWaitRead             func()
	taskNoticeMu             sync.Mutex
	eventMisses              eventWaitMisses
	startHolds               startHolds
	workLogNudgedAt          atomic.Int64
	wakeupSweeping           atomic.Bool
	turnStopNoticeMu         sync.Mutex
	taskRequestsRead         map[string]taskRequestRead
	heldTaskNotices          map[string]int
	replacements             replacementAnnouncer
	mcpCredentials           atomic.Pointer[daemonMCPCredentials]
	busyPolicyProblem        atomic.Pointer[string]
	spawnLocks               keyedLocks
	sendGates                keyedLocks
	agentNotices             agentNotices
	// launchCodex, when set, replaces running 'agenthail launch codex'.
	launchCodex func(ctx context.Context, executable string) ([]byte, error)
	// limitResumesRead, when set, runs each time usage-limit stops are read.
	limitResumesRead func()
	// turnPushRead, when set, runs between claiming a turn's needs-you push and reading its state again.
	turnPushRead    func()
	itemQuestionsMu sync.Mutex
	// liveSources names the surface of each session the catalog holds a
	// source for because its process is live.
	liveSources map[string]surface.SurfaceKind
	observeJobs *observeJobQueue
}

func (d *Daemon) SetLaunchers(launchers []surface.Launcher) {
	d.transportResolver = NewSessionTransportResolver(launchers)
}

type observedError struct {
	message string
	at      time.Time
}

type observeRetry struct {
	failures int
	retryAt  time.Time
}

func (d *Daemon) sessionAlias(sessionID string) string {
	if d.Registry == nil {
		return ""
	}
	alias, err := d.Registry.ReverseAlias(sessionID)
	if err != nil {
		return ""
	}
	return alias
}

func (d *Daemon) resolveDisplay(sessionID string) string {
	if alias := d.sessionAlias(sessionID); alias != "" {
		return "@" + alias
	}
	if d.Registry != nil {
		if sfc, name, _, err := d.Registry.GetSession(sessionID); err == nil {
			if name != "" {
				return sfc + "/" + truncate(name, 20)
			}
		}
	}
	return truncate(sessionID, 24)
}

func New(reg *registry.Registry, surfaces []surface.Surface) *Daemon {
	d := &Daemon{
		Registry:          reg,
		pollInterval:      defaultPollInterval,
		builtAt:           time.Now(),
		Surfaces:          surfaces,
		log:               log.New(os.Stderr, "[daemon] ", log.LstdFlags),
		observeErrors:     map[string]observedError{},
		observeRetry:      map[string]observeRetry{},
		notificationArmed: map[string]bool{},
		turnPushes:        newTurnPushes(),
		notifyDesktop:     notify.NotifyRequest,
		withdrawDesktop:   notify.Withdraw,
		events:            newEventHub(reg),
		sources:           newSessionSourceManager(reg),
		sourceHolds:       map[string]map[string]func(){},
		liveSources:       map[string]surface.SurfaceKind{},
		observeJobs:       newObserveJobQueue(),
		catalogLive:       map[string]*catalogLiveSession{},
		catalogIdentities: projectresolve.NewCatalogIdentityCache(),
		catalogEnded:      newCatalogEnded(),
		catalogNudge:      make(chan struct{}, 1),
		observerNudge:     make(chan struct{}, 1),
		federation:        newFederation(),
		remoteExtensions:  newRemoteExtensions(),
		uploads:           uploads.New(uploadsDir(reg)),
		views:             views.New(viewsDir(reg)),
		background:        newBackgroundWork(),
		triggers:          newTriggerService(),
		limitStops:        newLimitStops(),
		goalSweep:         newGoalSweeper(),
		workWake:          make(chan struct{}, 1),
		launchWake:        make(chan struct{}, 1),
		idleWake:          make(chan struct{}, 1),
		localGitHub:       github.GH{},
		g2:                newG2Counter(time.Now()),
		sorter:            newLedgerSorter(),
		embedder:          newLedgerEmbedder(),
		judge:             newTurnJudge(),
		contexts:          newMessageContexts(),
	}
	d.github = routedGitHub{d}
	if reg != nil {
		reg.SetBusyPolicy(d.busyPolicy)
		attachCodexConfigStore(reg, surfaces)
		attachCodexTurnContext(d, surfaces)
		attachFolderBounds(reg, surfaces)
		d.attachLedger(reg)
	}
	for _, adapter := range surfaces {
		if opener, ok := adapter.(interface {
			OpensConversations(func(sessionID string, err error))
		}); ok {
			opener.OpensConversations(d.openedWithoutMCP)
		}
	}
	d.routeAccounts(surfaces)
	d.sources.prompts = d.backfillPrompt
	d.sources.nativeQueueChanged = func(sessionID string) { d.publishNativeQueueChanged(sessionID, "codex") }
	d.sources.hookCaptured = d.holdsUncheckedHookCapture
	d.ui = newUIState(reg)
	d.prs = prwatch.New(reg, prHost{d}, d.log)
	identity, err := reg.HostIdentity()
	if err != nil {
		d.log.Printf("host identity: %s", err)
	}
	d.identity = identity
	d.transportResolver = NewSessionTransportResolver(surface.NewLaunchers(surfaces))
	kinds := make([]surface.SurfaceKind, 0, len(surfaces))
	for _, adapter := range surfaces {
		kinds = append(kinds, adapter.Name())
	}
	if err := reg.RetainCatalogSurfaces(kinds); err != nil {
		d.log.Printf("catalog surfaces: %s", err)
	}
	d.catalog = newCatalogHub(reg)
	d.decisions = newDecisionsRevision()
	d.catalogIdentities.Changed = d.requestCatalogDiscovery
	d.catalogIdentities.ObserveRoot = d.observeRepositoryKey
	if prompts := d.claudePrompts(); prompts != nil {
		prompts.OnPromptChange(d.claudePromptChanged)
	}
	return d
}

func (d *Daemon) observationAllowed(sessionID string) bool {
	d.retryMu.Lock()
	defer d.retryMu.Unlock()
	retry, found := d.observeRetry[sessionID]
	return !found || !time.Now().Before(retry.retryAt)
}

// recordObservationFailure reports whether the retries have backed off as far as they go.
func (d *Daemon) recordObservationFailure(sessionID string) bool {
	d.retryMu.Lock()
	retry := d.observeRetry[sessionID]
	retry.failures++
	delay := 5 * time.Second * time.Duration(1<<min(retry.failures-1, 4))
	if delay > time.Minute {
		delay = time.Minute
	}
	retry.retryAt = time.Now().Add(delay)
	d.observeRetry[sessionID] = retry
	d.retryMu.Unlock()
	return delay == time.Minute
}

func (d *Daemon) clearObservationFailure(sessionID string) {
	d.retryMu.Lock()
	delete(d.observeRetry, sessionID)
	d.retryMu.Unlock()
}

func (d *Daemon) pruneObservationFailures(watched []registry.WatchedSession) {
	active := make(map[string]struct{}, len(watched))
	for _, session := range watched {
		active[session.ID] = struct{}{}
	}
	d.retryMu.Lock()
	for sessionID := range d.observeRetry {
		if _, found := active[sessionID]; !found {
			delete(d.observeRetry, sessionID)
		}
	}
	d.retryMu.Unlock()
	d.notificationMu.Lock()
	for sessionID := range d.notificationArmed {
		if _, found := active[sessionID]; !found {
			delete(d.notificationArmed, sessionID)
		}
	}
	d.notificationMu.Unlock()
}

func (d *Daemon) logObserveError(sessionID string, err error) {
	now := time.Now()
	message := err.Error()
	d.errorMu.Lock()
	previous, found := d.observeErrors[sessionID]
	if found && previous.message == message && now.Sub(previous.at) < time.Minute {
		d.errorMu.Unlock()
		return
	}
	d.observeErrors[sessionID] = observedError{message: message, at: now}
	d.errorMu.Unlock()
	d.log.Printf("observe %s: %s", d.resolveDisplay(sessionID), err)
}

func (d *Daemon) clearObserveError(sessionID string) {
	d.errorMu.Lock()
	delete(d.observeErrors, sessionID)
	d.errorMu.Unlock()
}

func (d *Daemon) logRuntimeError(key string, err error) {
	now := time.Now()
	message := err.Error()
	d.errorMu.Lock()
	previous, found := d.observeErrors[key]
	if found && previous.message == message && now.Sub(previous.at) < time.Minute {
		d.errorMu.Unlock()
		return
	}
	d.observeErrors[key] = observedError{message: message, at: now}
	d.errorMu.Unlock()
	d.log.Printf("%s: %s", key, err)
}

func (d *Daemon) Run(ctx context.Context) error {
	return d.run(ctx, func(*stopSteps) {})
}

// run calls closeServers once everything that may stop while requests are
// still answered has. What those requests leave behind is flushed after it.
func (d *Daemon) run(ctx context.Context, closeServers func(*stopSteps)) error {
	stop := &stopSteps{logf: d.log.Printf}
	signaled := make(chan struct{})
	context.AfterFunc(ctx, func() {
		stop.signal = time.Now()
		close(signaled)
	})
	home, err := os.UserHomeDir()
	if err == nil {
		err = surface.RecordDaemonClaudeRoot(home)
	}
	if err != nil {
		d.sources.shutdown()
		return fmt.Errorf("record the daemon's Claude config root, which every process needs to read the daemon's Claude conversations: %w", err)
	}
	var loops sync.WaitGroup
	followMessages := d.followMessageChanges(ctx)
	loops.Go(followMessages)
	d.logStarted()
	d.retireStrayHooksAtStart(home)
	d.keepMCPRelaysAtStart(home)
	if err := d.foldAgentPolicy(); err != nil {
		d.log.Printf("warn: fold the agent policy into roles: %s", err)
	}
	d.configureExtensionPorts()
	if recovered, err := d.Registry.RecoverInflight(time.Now().Add(-time.Minute)); err != nil {
		d.log.Printf("warn: recover inflight queue: %s", err)
	} else if recovered > 0 {
		d.log.Printf("dead-lettered %d message(s) with an uncertain delivery outcome", recovered)
	}
	d.reopenUndeliveredAnswers()
	d.startTriggers()
	d.sendWithdraws()
	d.startFederation(ctx)
	overviewBuilt := d.buildFirstOverview(ctx)
	loops.Go(func() { afterFirstOverview(ctx, overviewBuilt, d.runCatalog) })
	loops.Go(func() { afterFirstOverview(ctx, overviewBuilt, d.compressMigrationBackups) })
	loops.Go(func() { d.superviseClaudeHost(ctx) })
	loops.Go(func() { d.superviseACPHost(ctx) })
	loops.Go(func() { d.superviseBrowserHost(ctx) })
	d.withdrawExtensionChangeAsks()
	d.settleExtensionGrants()
	loops.Go(func() { d.superviseExtensions(ctx) })
	loops.Go(func() { d.sweepUploads(ctx) })
	loops.Go(func() { d.runActionReceiptPrunes(ctx) })
	loops.Go(func() { trimCodexRolloutCache(ctx) })
	loops.Go(func() { d.serveCodexDesktopForward(ctx) })
	loops.Go(func() { d.sweepSimulatorLeases(ctx) })
	loops.Go(func() { d.runLimitStops(ctx) })
	loops.Go(func() { d.runRemoteInboxNotices(ctx) })
	loops.Go(func() { d.runEventDeliveries(ctx) })
	loops.Go(func() { d.runIdleCompaction(ctx) })
	loops.Go(func() { d.runGoalSweeps(ctx) })
	loops.Go(func() { d.runWorkCleans(ctx) })
	loops.Go(func() { d.runLaunchMonitor(ctx) })
	d.keyPRItems()
	loops.Go(func() { d.prs.Run(ctx) })
	loops.Go(func() { d.runReplacementAnnouncements(ctx) })
	loops.Go(func() { d.runLedgerSweeps(ctx) })
	d.settleUnranApprovals()
	loops.Go(func() { d.runAskSweeps(ctx) })
	recovered, contextsDone := d.startMessageContexts(ctx)
	sorterDone := d.startLedgerSorter(ctx, recovered)
	d.startTurnJudge(ctx)
	loops.Go(func() { d.runLedgerEmbedder(ctx) })
	loops.Go(func() { d.runDecisionsRevision(ctx) })
	d.background.start(d.runJournalSweeps)
	d.background.start(d.runJournalCaps)
	d.proxyUsageSets(time.Now())
	loops.Go(func() { d.watchUI(ctx) })
	observerTicker := time.NewTicker(d.pollInterval)
	defer observerTicker.Stop()
	d.planScan(ctx)
	for {
		select {
		case <-ctx.Done():
			<-signaled
			d.log.Printf("stopping")
			stop.do("observations", pushesBy, untimed(d.observeJobs.wait))
			stop.do("turn pushes", pushesBy, d.flushTurnPushes)
			stop.do("background work", loopsBy, untimed(d.background.restart))
			stop.do("turn judgments", loopsBy, untimed(d.parkTurnJudgments))
			stop.do("loops", loopsBy, untimed(loops.Wait))
			stop.do("message contexts", loopsBy, untimed(func() { <-contextsDone }))
			stop.do("ledger sorter", loopsBy, untimed(func() { <-sorterDone }))
			stop.do("paired hosts", loopsBy, untimed(d.stopFederation))
			stop.do("notifications going out", deliveriesBy, d.background.awaitDeliveries)
			closeServers(stop)
			stop.do("late turn pushes", stopBy, d.flushTurnPushes)
			stop.do("late background work", stopBy, d.background.stop)
			stop.do("late turn judgments", stopBy, untimed(d.parkTurnJudgments))
			stop.do("session sources", stopBy, untimed(d.sources.shutdown))
			d.log.Printf("stopped %s", stop)
			return nil
		case <-observerTicker.C:
			d.planScan(ctx)
		case <-d.observerNudge:
			d.planScan(ctx)
		}
	}
}

// runCatalog owns catalog discovery and the status pass. Each runs on its
// own goroutine, apart from relay observation, so neither a slow relay scan
// nor a slow discovery pass delays a status change.
func (d *Daemon) runCatalog(ctx context.Context) {
	statusDone := make(chan struct{})
	go func() {
		defer close(statusDone)
		d.runCatalogStatus(ctx)
	}()
	defer func() { <-statusDone }()
	defer d.catalogIdentities.Wait()
	wakes := newCatalogWakes(d.Surfaces, filewake.FollowDir)
	defer wakes.close()
	wakes.notify(ctx)
	renamed, releaseRenamed := d.followRegistryChange(registry.ChangeAliases, "session names, showing a new name")
	defer releaseRenamed()
	added, releaseAdded := d.followRegistryChange(registry.ChangeSessions, "new and unarchived sessions, listing one")
	defer releaseAdded()
	discoveryTicker := time.NewTicker(catalogDiscoveryInterval)
	defer discoveryTicker.Stop()
	wakes.sync()
	d.discoverCatalog(ctx)
	wakes.sync()
	for {
		select {
		case <-ctx.Done():
			return
		case <-discoveryTicker.C:
			d.discoverCatalog(ctx)
			wakes.sync()
		case <-d.catalogNudge:
			d.discoverCatalog(ctx)
			wakes.sync()
		case <-renamed:
			d.discoverCatalog(ctx)
			wakes.sync()
		case <-added:
			d.discoverCatalog(ctx)
			wakes.sync()
		case <-wakes.signal:
			d.discoverCatalogOf(ctx, wakes.take())
		}
	}
}

// followRegistryChange wakes on reason's signal. When the signal cannot be
// followed it returns a nil channel, and the change waits for the next
// discovery pass, as the log line says.
func (d *Daemon) followRegistryChange(reason registry.ChangeReason, what string) (<-chan struct{}, func()) {
	path, err := d.Registry.ChangeSignal(reason)
	if err != nil {
		d.log.Printf("follow %s on the next discovery pass: %s", what, err)
		return nil, func() {}
	}
	follow := filewake.Follow(path)
	return follow.C(), follow.Release
}

func (d *Daemon) runCatalogStatus(ctx context.Context) {
	statusTicker := time.NewTicker(catalogStatusInterval)
	defer statusTicker.Stop()
	problemTicker := time.NewTicker(deliveryProblemInterval)
	defer problemTicker.Stop()
	turns, releaseTurns := d.followRegistryChange(registry.ChangeTurns, "opened turns, dropping the wait a row shows")
	defer releaseTurns()
	for {
		select {
		case <-ctx.Done():
			return
		case <-turns:
			d.publishCatalogPresence()
			d.sweepLeadWaits(ctx, time.Now())
		case <-statusTicker.C:
			d.refreshCatalogStatus(ctx)
			if d.catalogStatusPassed != nil {
				d.catalogStatusPassed()
			}
			d.syncLeads()
		case <-problemTicker.C:
			d.syncDeliveryAsks()
		}
	}
}

func (d *Daemon) RunWithSignal() error {
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()
	d.log.Printf("daemon pid %d", os.Getpid())
	d.logRegistryStartup()
	if err := os.WriteFile(daemonctl.PidFilePath(), []byte(fmt.Sprintf("%d", os.Getpid())), 0600); err != nil {
		return fmt.Errorf("write pidfile: %w", err)
	}
	defer func() {
		if removeErr := daemonctl.RemovePIDFileIfOwned(os.Getpid()); removeErr != nil {
			d.log.Printf("warn: remove pidfile: %s", removeErr)
		}
	}()
	d.readMessageBaseline()
	var stopSockets []func(time.Duration)
	for _, socket := range []struct {
		name  string
		start func() (func(time.Duration), error)
	}{{"debug", d.startDebugSocket}, {"MCP", d.startMCPSocket}, {"local", d.startLocalSocket}} {
		if stopSocket, err := socket.start(); err != nil {
			d.log.Printf("%s socket unavailable: %s", socket.name, err)
		} else {
			stopSockets = append(stopSockets, stopSocket)
		}
	}
	// A request still being answered may send through a peer, so the peers outlive the servers.
	stopPeers, err := d.startClaudePeers(context.WithoutCancel(ctx))
	if err != nil {
		d.log.Printf("Claude peer registration unavailable: %s", err)
		stopPeers = func(time.Duration) {}
	}
	return d.serve(ctx, stopSockets, stopPeers)
}

// Serve runs the daemon with its dashboard until ctx ends, then shuts the
// dashboard down.
func (d *Daemon) Serve(ctx context.Context) error {
	return d.serve(ctx, nil, func(time.Duration) {})
}

func (d *Daemon) serve(ctx context.Context, stopSockets []func(time.Duration), stopPeers func(time.Duration)) error {
	d.readMessageBaseline()
	dashboard, err := d.startDashboard()
	closed := false
	closeServers := func(stop *stopSteps) {
		if closed {
			return
		}
		closed = true
		servers := stopSockets
		if dashboard != nil {
			stop.do("saved views", savedViewsBy, untimed(func() { d.saveViews(dashboard) }))
			servers = append(servers, func(grace time.Duration) { d.logHeld(dashboard.shutdown(grace)) })
		}
		stop.do("servers", serversBy, func(grace time.Duration) { together(grace, servers...) })
		stop.do("Claude peers", peersBy, stopPeers)
	}
	defer func() { closeServers(&stopSteps{signal: time.Now(), logf: d.log.Printf}) }()
	if err != nil {
		return err
	}
	return d.run(ctx, closeServers)
}

func truncate(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n] + "…"
}
