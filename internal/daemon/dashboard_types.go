package daemon

import (
	"time"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/signin"
	"github.com/zm2231/agenthail/internal/surface"
)

type dashboardSurface struct {
	Name         string                 `json:"name"`
	Label        string                 `json:"label,omitempty"`
	Connected    bool                   `json:"connected"`
	Error        string                 `json:"error,omitempty"`
	Health       string                 `json:"health"`
	HealthDetail string                 `json:"healthDetail,omitempty"`
	Runtime      *surface.RuntimeStatus `json:"runtime,omitempty"`
	RepairAction string                 `json:"repairAction,omitempty"`
	RepairLabel  string                 `json:"repairLabel,omitempty"`
	Capabilities surface.Capabilities   `json:"capabilities"`
}

type dashboardSession struct {
	Display          *daemonapi.SessionDisplay       `json:"display,omitempty"`
	Attention        *daemonapi.SessionAttention     `json:"attention,omitempty"`
	HeldBy           string                          `json:"heldBy,omitempty"`
	HeldByName       string                          `json:"heldByName,omitempty"`
	SetAside         string                          `json:"setAside,omitempty"`
	ID               string                          `json:"id"`
	Surface          surface.SurfaceKind             `json:"surface"`
	RuntimeKind      surface.RuntimeKind             `json:"runtimeKind,omitempty"`
	ClaudeConfigRoot *surface.SessionConfigRoot      `json:"claudeConfigRoot,omitempty"`
	Name             string                          `json:"name"`
	Cwd              string                          `json:"cwd,omitempty"`
	Alias            string                          `json:"alias,omitempty"`
	Status           surface.SessionStatus           `json:"status"`
	Ended            bool                            `json:"ended,omitempty"`
	WaitingOn        *surface.Waiting                `json:"waitingOn,omitempty"`
	BackgroundTasks  *surface.BackgroundTasks        `json:"backgroundTasks,omitempty"`
	UsageLimit       *surface.UsageLimit             `json:"usageLimit,omitempty"`
	TurnStop         *surface.TurnStop               `json:"turnStop,omitempty"`
	Settings         *surface.ObservedSettings       `json:"settings,omitempty"`
	LimitResume      *dashboardLimitResume           `json:"limitResume,omitempty"`
	Activity         *surface.Activity               `json:"activity,omitempty"`
	Plan             *surface.Plan                   `json:"plan,omitempty"`
	LastActive       time.Time                       `json:"lastActive,omitzero"`
	RegisteredAt     time.Time                       `json:"registeredAt,omitzero"`
	QueueCount       int                             `json:"queueCount"`
	Open             bool                            `json:"open"`
	Current          bool                            `json:"current"`
	Archived         bool                            `json:"archived,omitempty"`
	PinnedAt         time.Time                       `json:"pinnedAt,omitzero"`
	ReadState        *surface.ReadState              `json:"readState,omitempty"`
	Snooze           *dashboardSnooze                `json:"snooze,omitempty"`
	InboxSection     string                          `json:"inboxSection,omitempty"`
	EndTurn          *dashboardEndTurn               `json:"endTurn,omitempty"`
	TurnState        *dashboardTurnState             `json:"turnState,omitempty"`
	Ask              *dashboardAsk                   `json:"ask,omitempty"`
	TurnCompletion   *dashboardTurnCompletion        `json:"turnCompletion,omitempty"`
	CurrentReason    string                          `json:"currentReason,omitempty"`
	Capabilities     surface.Capabilities            `json:"capabilities"`
	ReadOnly         bool                            `json:"readOnly,omitempty"`
	ReadOnlyReason   string                          `json:"readOnlyReason,omitempty"`
	Source           string                          `json:"source,omitempty"`
	Transport        string                          `json:"transport,omitempty"`
	ForkedFrom       string                          `json:"forkedFrom,omitempty"`
	Project          *projectresolve.CatalogProject  `json:"project,omitempty"`
	Checkout         *projectresolve.CatalogCheckout `json:"checkout,omitempty"`
	Worktree         *workView                       `json:"worktree,omitempty"`
	PRs              []prwatch.View                  `json:"prs,omitempty"`
	Launches         []launchView                    `json:"launches,omitempty"`
	HeldWork         []heldWorkRow                   `json:"heldWork,omitempty"`
	Move             *moveView                       `json:"move,omitempty"`
	ObservedAt       time.Time                       `json:"observedAt,omitzero"`
	// StatusReadAt is when Status was read from the surface, zero for a row
	// rebuilt from a stored projection or the registry.
	StatusReadAt      time.Time                  `json:"-"`
	UnavailableReason string                     `json:"unavailableReason,omitempty"`
	Runtime           *surface.Runtime           `json:"runtime,omitempty"`
	Freshness         *registry.CatalogFreshness `json:"freshness,omitempty"`
	Subagent          *surface.Subagent          `json:"subagent,omitempty"`
	StartedBy         string                     `json:"startedBy,omitempty"`
	Task              bool                       `json:"task,omitempty"`
	Delegated         bool                       `json:"delegated,omitempty"`
	Subagents         *surface.SubagentRollup    `json:"subagents,omitempty"`
	Holders           []surface.Holder           `json:"holders,omitempty"`
	// ReplacedLead lists when a conversation a restart replaced held a coordinator's name.
	ReplacedLead        []registry.CoordinatorTenure `json:"replacedLead,omitempty"`
	ObservedSubagents   *surface.SubagentRollup      `json:"observedSubagents,omitempty"`
	HiddenSubagents     *surface.SubagentRollup      `json:"hiddenSubagents,omitempty"`
	LiveHiddenSubagents *surface.SubagentRollup      `json:"liveHiddenSubagents,omitempty"`
	Listed              bool                         `json:"listed"`
	Host                *dashboardHost               `json:"host,omitempty"`
	Placement           string                       `json:"placement,omitempty"`
}

type dashboardPerson struct {
	Name string `json:"name"`
	Set  bool   `json:"set"`
}

type dashboardState struct {
	UpdatedAt            time.Time                      `json:"updatedAt"`
	EventCursor          uint64                         `json:"eventCursor"`
	HostEpoch            string                         `json:"hostEpoch"`
	CatalogSeq           uint64                         `json:"catalogSeq"`
	Daemon               map[string]any                 `json:"daemon"`
	Surfaces             []dashboardSurface             `json:"surfaces"`
	Sessions             []dashboardSession             `json:"sessions"`
	RetiredClock         *int64                         `json:"retiredClock,omitempty"`
	RetiredIDs           []string                       `json:"retiredIds,omitempty"`
	TotalSessions        int                            `json:"totalSessions"`
	Counts               map[string]int                 `json:"counts,omitempty"`
	Projects             []dashboardProject             `json:"projects,omitempty"`
	NextCursor           string                         `json:"nextCursor,omitempty"`
	Queue                []dashboardQueue               `json:"queue"`
	Channels             []dashboardChannel             `json:"channels"`
	Relays               []dashboardRelay               `json:"relays"`
	History              []dashboardHistory             `json:"history"`
	CodexRecentHours     int                            `json:"codexRecentHours"`
	BusyDelivery         string                         `json:"busyDelivery"`
	Signin               []signin.Status                `json:"signin"`
	Rekeyed              map[string]string              `json:"rekeyed,omitempty"`
	Coordinators         []registry.CoordinatorEntry    `json:"coordinators"`
	ProjectLinks         []registry.ProjectLink         `json:"projectLinks"`
	ProjectMoves         []registry.ProjectMove         `json:"projectMoves"`
	ProjectMoveRefusals  []registry.ProjectMoveRefusal  `json:"projectMoveRefusals"`
	ProjectSettings      []registry.ProjectSetting      `json:"projectSettings"`
	AgentRoles           []registry.AgentRoleRecord     `json:"agentRoles"`
	AgentRoleAssignments []registry.AgentRoleAssignment `json:"agentRoleAssignments"`
	TileOrder            registry.TileOrder             `json:"tileOrder"`
	MovedSessions        []registry.MovedSession        `json:"movedSessions,omitempty"`
	ClaudePool           *registry.ClaudePool           `json:"claudePool,omitempty"`
	LeadReplacements     []dashboardLeadReplacement     `json:"leadReplacements"`
	Person               dashboardPerson                `json:"person"`
	DecisionsRev         string                         `json:"decisionsRev"`
	OwnDecisionsRev      string                         `json:"ownDecisionsRev"`
	// presented is set on a saved overview whose sessions were presented
	// when it was saved, so serving it does not wait for the session view.
	presented          bool
	catalogPageApplied bool
	catalogPageFilter  string
	catalogPageOffset  int
	catalogPageLimit   int
	catalogPageHasMore bool
}

type dashboardQueue struct {
	surface.TurnOptions
	SourceSessionID string                   `json:"sourceSessionId,omitempty"`
	ID              int64                    `json:"id"`
	SessionID       string                   `json:"sessionId"`
	Target          string                   `json:"target"`
	Message         string                   `json:"message"`
	Shown           string                   `json:"shown,omitempty"`
	Model           string                   `json:"model,omitempty"`
	Status          string                   `json:"status"`
	Attempts        int                      `json:"attempts"`
	LastError       string                   `json:"lastError,omitempty"`
	QueuedAt        string                   `json:"queuedAt"`
	HeldBy          registry.QueueHold       `json:"heldBy,omitempty"`
	Historical      bool                     `json:"historical"`
	Evidence        surface.DeliveryEvidence `json:"evidence"`
	Operation       registry.QueueOperation  `json:"operation"`
	BusyDelivery    string                   `json:"busyDelivery,omitempty"`
	Attachments     []map[string]any         `json:"attachments,omitempty"`
	Author          surface.Author           `json:"author"`
	AskID           string                   `json:"askId,omitempty"`
	SenderNames     *[]string                `json:"senderNames,omitempty"`
}

type dashboardChannel struct {
	Name          string                   `json:"name"`
	Members       []string                 `json:"members"`
	MemberDetails []dashboardChannelMember `json:"memberDetails"`
}

type dashboardChannelMember struct {
	ID      string `json:"id"`
	Display string `json:"display"`
}

type dashboardRelay struct {
	Handoff      string `json:"handoff"`
	EventCursor  int64  `json:"eventCursor"`
	PendingCount int64  `json:"pendingCount"`
	LastError    string `json:"lastError,omitempty"`
	State        string `json:"state"`
	ID           int64  `json:"id"`
	From         string `json:"from"`
	To           string `json:"to"`
	Pattern      string `json:"pattern"`
	Once         bool   `json:"once"`
	Active       bool   `json:"active"`
	Paused       bool   `json:"paused"`
	PausedAt     string `json:"pausedAt,omitempty"`
	FireCount    int64  `json:"fireCount"`
	LastFiredAt  string `json:"lastFiredAt,omitempty"`
}

type dashboardHistory struct {
	ID              int64                    `json:"id"`
	CreatedAt       string                   `json:"createdAt"`
	Kind            string                   `json:"kind"`
	SessionID       string                   `json:"sessionId,omitempty"`
	SourceSessionID string                   `json:"sourceSessionId,omitempty"`
	Target          string                   `json:"target,omitempty"`
	Source          string                   `json:"source,omitempty"`
	QueueID         int64                    `json:"queueId,omitempty"`
	CompletionID    string                   `json:"completionId,omitempty"`
	Message         string                   `json:"message,omitempty"`
	Shown           string                   `json:"shown,omitempty"`
	Result          string                   `json:"result,omitempty"`
	Error           string                   `json:"error,omitempty"`
	Evidence        surface.DeliveryEvidence `json:"evidence,omitempty"`
	Operation       registry.QueueOperation  `json:"operation,omitempty"`
}
