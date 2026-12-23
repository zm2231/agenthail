package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"time"

	"github.com/google/jsonschema-go/jsonschema"
	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/agenttools"
	"github.com/zm2231/agenthail/internal/apitime"
	"github.com/zm2231/agenthail/internal/httpdrain"
)

const mcpOutputLimit = 16 << 10

// Every tool answers in structuredContent, which 2025-06-18 introduced.
var mcpProtocolVersions = []string{"2026-07-28", "2025-11-25", "2025-06-18"}

type mcpRefusal struct {
	Code         string         `json:"code"`
	Message      string         `json:"message"`
	Retryable    bool           `json:"retryable"`
	Detail       map[string]any `json:"detail,omitempty"`
	target       string
	actionCode   string
	audited      bool
	crossProject bool
}

func (r *mcpRefusal) Error() string { return r.Code + ": " + r.Message }

func (r *mcpRefusal) about(target string) *mcpRefusal {
	r.target = target
	return r
}

func refuse(code, message string) *mcpRefusal {
	return &mcpRefusal{Code: code, Message: message}
}

func scopeRefusal(target, rule, message string) *mcpRefusal {
	return &mcpRefusal{Code: "out_of_scope", Message: message, Detail: map[string]any{"rule": rule}, target: target}
}

func (d *Daemon) mcpHandler() http.Handler {
	stream := mcp.NewStreamableHTTPHandler(d.mcpServerFor(d.newMCPServer()), mcpStreamOptions)
	local := d.mcpAuth(http.NewCrossOriginProtection().Handler(stream))
	remote := d.remoteMCP().handler
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if remoteRequest(r) {
			remote.ServeHTTP(w, r)
			return
		}
		local.ServeHTTP(w, r)
	})
}

var mcpStreamOptions = &mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true}

func (d *Daemon) newMCPServer() *mcp.Server {
	server := d.newBareMCPServer()
	d.registerMCPTools(server)
	return server
}

func (d *Daemon) newBareMCPServer() *mcp.Server {
	return d.mcpServer(&mcp.ServerOptions{Instructions: agenttools.ServerInstructions})
}

func (d *Daemon) mcpServer(options *mcp.ServerOptions) *mcp.Server {
	options.SupportedProtocolVersions = mcpProtocolVersions
	server := mcp.NewServer(&mcp.Implementation{Name: "agenthail", Version: d.build.Version}, options)
	server.AddReceivingMiddleware(endListensAtStop)
	return server
}

// A listen is a POST that stands open until its caller leaves.
func endListensAtStop(next mcp.MethodHandler) mcp.MethodHandler {
	return func(ctx context.Context, method string, req mcp.Request) (mcp.Result, error) {
		if method == "subscriptions/listen" {
			httpdrain.Stream(ctx)
		}
		return next(ctx, method, req)
	}
}

func (d *Daemon) registerMCPTools(server *mcp.Server) {
	handlers := d.mcpHandlers()
	schemas := make(map[string]*jsonschema.Schema, len(agenttools.Tools))
	for _, tool := range agenttools.Tools {
		register, ok := handlers[tool.Name]
		if !ok {
			panic("agenthail MCP tool " + tool.Name + " has no handler")
		}
		registered := mcpTool(tool)
		register(server, registered)
		schemas[tool.Name] = registered.InputSchema.(*jsonschema.Schema)
	}
	server.AddReceivingMiddleware(d.roleToolList, d.unknownToolFields(schemas))
}

// roleToolList leaves out of a tool list the agenthail tools the caller's
// role does not see; callMCPTool refuses them too.
func (d *Daemon) roleToolList(next mcp.MethodHandler) mcp.MethodHandler {
	return func(ctx context.Context, method string, req mcp.Request) (mcp.Result, error) {
		result, err := next(ctx, method, req)
		list, ok := result.(*mcp.ListToolsResult)
		if err != nil || !ok {
			return result, err
		}
		caller := mcpCallerFrom(ctx)
		if _, info := remoteName(req.GetExtra()); caller == nil && info != nil {
			if caller, err = d.remoteCaller(info); err != nil {
				return nil, err
			}
		}
		extension := caller != nil && caller.extension != ""
		seen := make([]*mcp.Tool, 0, len(list.Tools))
		for _, tool := range list.Tools {
			spec, agenthail := agenttools.Lookup(tool.Name)
			if agenthail && (spec.ExtensionOnly && !extension || caller != nil && caller.role != nil && !caller.role.Sees(tool.Name)) {
				continue
			}
			seen = append(seen, tool)
		}
		filtered := *list
		filtered.Tools = seen
		return &filtered, nil
	}
}

const mcpAlwaysLoadMeta = "anthropic/alwaysLoad"

func mcpTool(tool agenttools.Tool) *mcp.Tool {
	out := &mcp.Tool{Name: tool.Name, Description: tool.Description}
	if tool.AlwaysLoad {
		out.Meta = mcp.Meta{mcpAlwaysLoadMeta: true}
	}
	return out
}

type mcpRegistrar func(*mcp.Server, *mcp.Tool)

func bindMCP[In any](d *Daemon, run func(context.Context, *mcpCaller, In) (any, error)) mcpRegistrar {
	return func(server *mcp.Server, tool *mcp.Tool) { addMCPTool(d, server, tool, run) }
}

func (d *Daemon) mcpHandlers() map[string]mcpRegistrar {
	return map[string]mcpRegistrar{
		"agenthail_whoami":           bindMCP(d, d.mcpWhoami),
		"agenthail_sessions":         bindMCP(d, d.mcpSessions),
		"agenthail_capabilities":     bindMCP(d, d.mcpCapabilities),
		"agenthail_requests":         bindMCP(d, d.mcpRequests),
		"agenthail_ledger_read":      bindMCP(d, d.mcpLedgerRead),
		"agenthail_read":             bindMCP(d, d.mcpRead),
		"agenthail_projects":         bindMCP(d, d.mcpProjects),
		"agenthail_channel_send":     bindMCP(d, d.mcpChannelSend),
		"agenthail_coordinator":      bindMCP(d, d.mcpCoordinator),
		"agenthail_brief":            bindMCP(d, d.mcpBrief),
		"agenthail_archive":          bindMCP(d, d.mcpArchive),
		"agenthail_history":          bindMCP(d, d.mcpHistory),
		"agenthail_ledger_write":     bindMCP(d, d.mcpLedgerWrite),
		"agenthail_create":           bindMCP(d, d.mcpCreate),
		agenttools.EndTurn:           bindMCP(d, d.mcpEndTurn),
		agenttools.Ask:               bindMCP(d, d.mcpAsk),
		"agenthail_report":           bindMCP(d, d.mcpReport),
		"agenthail_result":           bindMCP(d, d.mcpResult),
		"agenthail_wait":             bindMCP(d, d.mcpWait),
		"agenthail_send":             bindMCP(d, d.mcpSend),
		"agenthail_view":             bindMCP(d, d.mcpView),
		"agenthail_wakeup":           bindMCP(d, d.mcpWakeup),
		"agenthail_steer":            bindMCP(d, d.mcpSteer),
		"agenthail_interrupt":        bindMCP(d, d.mcpInterrupt),
		"agenthail_goal":             bindMCP(d, d.mcpGoal),
		"agenthail_answer":           bindMCP(d, d.mcpAnswer),
		"agenthail_session_settings": bindMCP(d, d.mcpSessionSettings),
		"agenthail_alias":            bindMCP(d, d.mcpAlias),
		"agenthail_pr":               bindMCP(d, d.mcpPR),
		"agenthail_run":              bindMCP(d, d.mcpRun),
		"agenthail_queue":            bindMCP(d, d.mcpQueue),
		"agenthail_limit_release":    bindMCP(d, d.mcpLimitRelease),
		"agenthail_claude_pool":      bindMCP(d, d.mcpClaudePool),
		"agenthail_relay":            bindMCP(d, d.mcpRelay),
		"agenthail_channel":          bindMCP(d, d.mcpChannel),
		"agenthail_browser":          bindMCP(d, d.mcpBrowser),
		"agenthail_simulator":        bindMCP(d, d.mcpSimulator),
	}
}

func addMCPTool[In any](d *Daemon, server *mcp.Server, tool *mcp.Tool, run func(context.Context, *mcpCaller, In) (any, error)) {
	tool.InputSchema = mcpInputSchema[In]()
	mcp.AddTool(server, tool, func(ctx context.Context, req *mcp.CallToolRequest, input In) (*mcp.CallToolResult, any, error) {
		started := time.Now()
		caller, err := d.mcpToolCaller(ctx, req)
		if err != nil {
			return nil, nil, err
		}
		result, refusal, err := callMCPTool(d, ctx, caller, tool.Name, codexTurnTrigger(req), input, run)
		d.logMCPCall(ctx, caller, tool.Name, time.Since(started), refusal)
		d.recordRemoteCall(caller, tool.Name, refusal)
		return result, nil, err
	})
}

func (d *Daemon) mcpToolCaller(ctx context.Context, req *mcp.CallToolRequest) (*mcpCaller, error) {
	caller := mcpCallerFrom(ctx)
	if _, info := remoteName(req.Extra); caller == nil && info != nil {
		return d.remoteCaller(info)
	}
	return caller, nil
}

func (d *Daemon) mcpCallAllowed(ctx context.Context, caller *mcpCaller, tool string, trigger *string) *mcpRefusal {
	if caller == nil {
		return mcpNoCallerRefusal(ctx)
	}
	if _, allowed := extensionTools[tool]; caller.extension != "" && !allowed {
		return &mcpRefusal{Code: "not_for_extensions", Message: tool + " belongs to agent sessions; extensions cannot call it."}
	}
	if spec, _ := agenttools.Lookup(tool); spec.ExtensionOnly && caller.extension == "" {
		return &mcpRefusal{Code: "extensions_only", Message: tool + " belongs to extensions; sessions cannot call it."}
	}
	if refusal := d.voiceBoundRefusal(caller, tool, trigger); refusal != nil {
		return refusal
	}
	if !caller.role.Lists(tool) {
		return &mcpRefusal{Code: "capability_missing", Message: tool + " is not among the tools your role, " + caller.role.Name + ", sees.", Detail: map[string]any{"rule": "role_tools", "role": caller.role.Name}}
	}
	return nil
}

// callMCPTool answers within the tool's bound; past it the caller is told so
// and the work, which cannot be cancelled everywhere, finishes on its own.
func callMCPTool[In any](d *Daemon, ctx context.Context, caller *mcpCaller, tool string, trigger *string, input In, run func(context.Context, *mcpCaller, In) (any, error)) (*mcp.CallToolResult, *mcpRefusal, error) {
	if refusal := d.mcpCallAllowed(ctx, caller, tool, trigger); refusal != nil {
		return mcpRefused(refusal), refusal, nil
	}
	_, waits := any(input).(mcpOwnTimeout)
	cancelAtBound := waits || mcpReadTools[tool]
	httpdrain.Describe(ctx, tool, !cancelAtBound)
	value, err := withinBound(d, ctx, tool, mcpCallBound(tool, input), func(bounded context.Context) (mcpToolOutcome, error) {
		work := ctx
		if cancelAtBound {
			work = bounded
		}
		work, replay := d.replayMCPWrite(work, caller, tool, input)
		if replay.done {
			return mcpToolOutcome{value: replay.result, err: replay.err, replayed: true}, nil
		}
		value, err := run(work, caller, input)
		return mcpToolOutcome{value: value, err: err}, nil
	})
	var stall *mcpStallError
	if errors.As(err, &stall) {
		refusal := mcpStalledCall(tool, input, stall)
		return mcpRefused(refusal), refusal, nil
	}
	if err == nil {
		err = value.err
	}
	if err != nil {
		refusal := mcpRefusalFor(err)
		if !value.replayed {
			d.recordMCPScopeRefusal(caller, tool, refusal)
		}
		return mcpRefused(refusal), refusal, nil
	}
	encoded, err := apitime.Marshal(value.value)
	if err != nil {
		return nil, nil, err
	}
	if refusal := mcpOversize(encoded); refusal != nil {
		if _, write := any(input).(interface{ writeRequest() mcpWrite }); write {
			return mcpEncoded(mcpWriteDone(encoded)), nil, nil
		}
		return mcpRefused(refusal), refusal, nil
	}
	return mcpEncoded(encoded), nil, nil
}

const mcpReadbackBytes = 1 << 10

// mcpWriteDone answers a write that was made but whose reply is too large: a
// refusal would tell the caller it failed, and a retry would act twice.
func mcpWriteDone(encoded []byte) []byte {
	var reply struct {
		Readback string `json:"readback"`
	}
	_ = json.Unmarshal(encoded, &reply)
	done, _ := json.Marshal(map[string]any{
		"done":     true,
		"readback": clipHead(reply.Readback, mcpReadbackBytes),
		"omitted":  fmt.Sprintf("The change was made; its full reply exceeds %d bytes, so it is left out.", mcpOutputLimit),
	})
	return done
}

type mcpToolOutcome struct {
	value    any
	err      error
	replayed bool
}

func mcpOversize(encoded []byte) *mcpRefusal {
	if len(encoded) > mcpOutputLimit {
		return &mcpRefusal{Code: "invalid", Message: fmt.Sprintf("The result exceeds %d bytes; ask for a smaller limit.", mcpOutputLimit)}
	}
	return nil
}

func mcpEncoded(encoded []byte) *mcp.CallToolResult {
	if refusal := mcpOversize(encoded); refusal != nil {
		return mcpRefused(refusal)
	}
	return &mcp.CallToolResult{StructuredContent: json.RawMessage(encoded), Content: []mcp.Content{&mcp.TextContent{Text: string(encoded)}}}
}

func mcpRefused(refusal *mcpRefusal) *mcp.CallToolResult {
	encoded, _ := json.Marshal(refusal)
	return &mcp.CallToolResult{IsError: true, StructuredContent: json.RawMessage(encoded), Content: []mcp.Content{&mcp.TextContent{Text: string(encoded)}}}
}

// codexTurnTrigger is what started the Codex turn making this tool call, ""
// for a person's own turn, or nil when the call carries no turn metadata.
func codexTurnTrigger(req *mcp.CallToolRequest) *string {
	if req == nil || req.Params == nil {
		return nil
	}
	turn, ok := req.Params.Meta["x-codex-turn-metadata"].(map[string]any)
	if !ok {
		return nil
	}
	trigger, _ := turn["turn_trigger"].(string)
	return &trigger
}
