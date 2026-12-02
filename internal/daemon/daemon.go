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
	"github.com/zm2231/agenthail/internal/peerproc"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/simhost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/uploads"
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
	notifyDesktop func(title, message, sessionID, identifier, requestID string, actions []surface.RequestAction) error
	// signedApp reports whether a local socket peer is the signed Agenthail
	// app; tests stand in for the code signature here.
	signedApp     func(peerproc.Peer) (bool, error)
	firstDeviceMu sync.Mutex
	pairingClaims sync.Map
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
	backlog         backlogWatch
	ledgerClaims    ledgerClaims
	sorter          *ledgerSorter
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
	voiceGateOff             sync.Map
	transportResolver        *SessionTransportResolver
	claudeHost               *claudehost.Manager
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
	remoteOnce               sync.Once
	remote                   *remoteMCP
	remoteIdle               time.Duration
	remoteExtensions         *remoteExtensions
	uploads                  *uploads.Store
	limitResumes             *limitResumer
	goalSweep                *goalSweeper
	workClean                sync.Mutex
	workWake                 chan struct{}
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
	// limitResumeEnabled, when set, replaces the host's resume after limit
	// setting.
	limitResumeEnabled func() bool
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
		background:        newBackgroundWork(),
		triggers:          newTriggerService(),
		limitResumes:      newLimitResumer(),
		goalSweep:         newGoalSweeper(),
		workWake:          make(chan struct{}, 1),
		idleWake:          make(chan struct{}, 1),
		localGitHub:       github.GH{},
		g2:                newG2Counter(time.Now()),
		sorter:            newLedgerSorter(),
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
	defer d.sources.shutdown()
	home, err := os.UserHomeDir()
	if err == nil {
		err = surface.RecordDaemonClaudeRoot(home)
	}
	if err != nil {
		return fmt.Errorf("record the daemon's Claude config root, which every process needs to read the daemon's Claude conversations: %w", err)
	}
	followMessages := d.followMessageChanges(ctx)
	messagesDone := make(chan struct{})
	go func() {
		defer close(messagesDone)
		followMessages()
	}()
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
	d.startTriggers()
	d.sendWithdraws()
	d.startFederation(ctx)
	defer d.stopFederation()
	viewsBuilt := d.buildFirstViews(ctx)
	catalogDone := make(chan struct{})
	go func() {
		defer close(catalogDone)
		afterFirstViews(ctx, viewsBuilt, d.runCatalog)
	}()
	hostDone := make(chan struct{})
	go func() {
		defer close(hostDone)
		d.superviseClaudeHost(ctx)
	}()
	acpHostDone := make(chan struct{})
	go func() {
		defer close(acpHostDone)
		d.superviseACPHost(ctx)
	}()
	browserDone := make(chan struct{})
	go func() {
		defer close(browserDone)
		d.superviseBrowserHost(ctx)
	}()
	d.withdrawExtensionChangeAsks()
	d.settleExtensionGrants()
	extensionsDone := make(chan struct{})
	go func() {
		defer close(extensionsDone)
		d.superviseExtensions(ctx)
	}()
	go d.sweepUploads(ctx)
	go d.runActionReceiptPrunes(ctx)
	go trimCodexRolloutCache(ctx)
	go d.sweepSimulatorLeases(ctx)
	go d.runLimitResumes(ctx)
	noticesDone := make(chan struct{})
	go func() {
		defer close(noticesDone)
		d.runRemoteInboxNotices(ctx)
	}()
	eventsDone := make(chan struct{})
	go func() {
		defer close(eventsDone)
		d.runEventDeliveries(ctx)
	}()
	go d.runIdleCompaction(ctx)
	go d.runGoalSweeps(ctx)
	go d.runWorkCleans(ctx)
	d.keyPRItems()
	go d.prs.Run(ctx)
	go d.runReplacementAnnouncements(ctx)
	go d.runLedgerSweeps(ctx)
	d.settleUnranApprovals()
	go d.runAskSweeps(ctx)
	recovered, _ := d.startMessageContexts(ctx)
	d.startLedgerSorter(ctx, recovered)
	d.startTurnJudge(ctx)
	go d.runDecisionsRevision(ctx)
	d.background.start(d.runJournalSweeps)
	d.background.start(d.runJournalCaps)
	d.proxyUsageSets(time.Now())
	uiDone := make(chan struct{})
	go func() {
		defer close(uiDone)
		d.watchUI(ctx)
	}()
	observerTicker := time.NewTicker(d.pollInterval)
	defer observerTicker.Stop()
	d.planScan(ctx)
	for {
		select {
		case <-ctx.Done():
			d.observeJobs.wait()
			d.flushTurnPushes()
			d.background.stop()
			d.parkTurnJudgments()
			<-catalogDone
			<-hostDone
			<-acpHostDone
			<-browserDone
			<-extensionsDone
			<-uiDone
			<-noticesDone
			<-eventsDone
			<-messagesDone
			d.log.Printf("stopping")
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
	if stopDebug, err := d.startDebugSocket(); err != nil {
		d.log.Printf("debug socket unavailable: %s", err)
	} else {
		defer stopDebug()
	}
	if stopMCP, err := d.startMCPSocket(); err != nil {
		d.log.Printf("MCP socket unavailable: %s", err)
	} else {
		defer stopMCP()
	}
	if stopLocal, err := d.StartLocalSocket(); err != nil {
		d.log.Printf("local socket unavailable: %s", err)
	} else {
		defer stopLocal()
	}
	stopPeers, err := d.startClaudePeers(ctx)
	if err != nil {
		d.log.Printf("Claude peer registration unavailable: %s", err)
	} else {
		defer stopPeers()
	}
	return d.Serve(ctx)
}

// Serve runs the daemon with its dashboard until ctx ends, then shuts the
// dashboard down.
func (d *Daemon) Serve(ctx context.Context) error {
	d.readMessageBaseline()
	dashboard, err := d.startDashboard()
	if err != nil {
		return err
	}
	if dashboard != nil {
		defer func() {
			d.saveViews(dashboard)
			if shutdownErr := dashboard.shutdown(); shutdownErr != nil {
				d.log.Printf("dashboard shutdown: %s", shutdownErr)
			}
		}()
	}
	return d.Run(ctx)
}

func truncate(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n] + "…"
}
