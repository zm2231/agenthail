package daemon

import (
	"encoding/json"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
)

type dashboardActionRequest struct {
	surface.TurnOptions
	surface.LaunchSettings
	Name            string                     `json:"name"`
	Worktree        string                     `json:"worktree"`
	Isolation       string                     `json:"isolation"`
	Base            string                     `json:"base"`
	RemoveIgnored   []string                   `json:"removeIgnored"`
	Op              string                     `json:"op"`
	PR              string                     `json:"pr"`
	Repo            string                     `json:"repo"`
	Item            string                     `json:"item"`
	StartItem       *startItem                 `json:"startItem,omitempty"`
	Agent           string                     `json:"agent"`
	PermissionMode  string                     `json:"permissionMode"`
	ConfigRoot      string                     `json:"configRoot"`
	Proxy           string                     `json:"proxy"`
	Account         string                     `json:"account"`
	StopTerminal    bool                       `json:"stopTerminal"`
	WaitMS          int64                      `json:"waitMs"`
	NoQueue         bool                       `json:"noQueue"`
	Fork            surface.ForkOptions        `json:"fork"`
	NativeQueue     surface.NativeQueueRequest `json:"nativeQueue"`
	Action          string                     `json:"action"`
	SourceSessionID string                     `json:"sourceSessionId"`
	SentAt          time.Time                  `json:"sentAt,omitzero"`
	SessionID       string                     `json:"sessionId"`
	Message         string                     `json:"message"`
	Quote           string                     `json:"quote,omitempty"`
	View            *ledger.ViewPin            `json:"view,omitempty"`
	Alias           string                     `json:"alias"`
	Unalias         string                     `json:"unalias"`
	Model           string                     `json:"model"`
	Setting         string                     `json:"setting"`
	Value           string                     `json:"value"`
	BusyDelivery    string                     `json:"busyDelivery"`
	QueueID         int64                      `json:"queueId"`
	Senders         []string                   `json:"senders"`
	Channel         string                     `json:"channel"`
	NewChannel      string                     `json:"newChannel"`
	TargetID        string                     `json:"targetId"`
	FromID          string                     `json:"fromId"`
	ToID            string                     `json:"toId"`
	Pattern         string                     `json:"pattern"`
	Handoff         string                     `json:"handoff"`
	Once            *bool                      `json:"once"`
	RelayID         int64                      `json:"relayId"`
	RelayHops       int                        `json:"relayHops"`
	DeliveryID      int64                      `json:"deliveryId"`
	ReplacementID   int64                      `json:"replacementId"`
	Surface         string                     `json:"surface"`
	Cwd             string                     `json:"cwd"`
	Launcher        string                     `json:"launcher"`
	Approval        string                     `json:"approvalPolicy"`
	Author          surface.Author             `json:"author"`
	PersonName      string                     `json:"personName"`
	PID             int                        `json:"pid"`
	PIDStartedAt    int64                      `json:"pidStartedAt"`
	ProjectID       string                     `json:"projectId"`
	SourceProjectID string                     `json:"sourceProjectId"`
	ScopeProjectID  string                     `json:"scopeProjectId"`
	ScopeRank       string                     `json:"scopeRank"`
	ScopeOverseen   string                     `json:"scopeOverseen"`
	ScopeControl    string                     `json:"scopeControl"`
	ScopeCrossSend  string                     `json:"scopeCrossSend"`
	ScopeCrossSteer string                     `json:"scopeCrossSteer"`
	ExceptHosts     []string                   `json:"exceptHosts"`
	Project         string                     `json:"project"`
	Path            string                     `json:"path"`
	Title           string                     `json:"title"`
	Survivor        string                     `json:"survivor"`
	Attachments     []string                   `json:"attachments"`
	RequestID       string                     `json:"requestId"`
	WorkItem        string                     `json:"workItem"`
	DismissedBy     string                     `json:"dismissedBy"`
	WorkItems       []string                   `json:"workItems"`
	Submits         map[string]int             `json:"submits,omitempty"`
	LedgerKey       string                     `json:"ledgerKey"`
	Verdict         string                     `json:"verdict"`
	Note            string                     `json:"note"`
	Decision        surface.Response           `json:"decision"`
	WaitSnooze      *waitSnoozeRequest         `json:"waitSnooze,omitempty"`
	Wakeup          *mcpWakeupInput            `json:"wakeup,omitempty"`
	Condition       string                     `json:"condition,omitempty"`
	Instructions    *string                    `json:"instructions"`
	Replace         bool                       `json:"replace"`
	ChangedAt       time.Time                  `json:"changedAt"`
	Until           time.Time                  `json:"until"`
	Wake            string                     `json:"wake"`
	Revision        string                     `json:"revision"`
	ChangedBy       string                     `json:"changedBy"`
	Ceiling         json.RawMessage            `json:"ceiling,omitempty"`
	Task            bool                       `json:"task,omitempty"`
	Host            string                     `json:"host,omitempty"`
	Join            string                     `json:"join,omitempty"`
	JoinKey         string                     `json:"joinKey,omitempty"`
	LedgerOwner     string                     `json:"ledgerOwner,omitempty"`
	Check           bool                       `json:"check,omitempty"`
}
