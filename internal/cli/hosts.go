package cli

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/claudepick"
	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sessionstream"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/targets"
)

const hostsUsage = `usage: agenthail hosts [list] [--json]
       agenthail hosts invite
       agenthail hosts add <pairing-link> [--address <host-tailscale-ip>] [--name <name>]
       agenthail hosts remove <host>
       agenthail hosts name [new-name]
       agenthail hosts rotate-key [--revoke]

Paired hosts are other Agenthail daemons, reached over Tailscale. Target their sessions as host::target.
Paired hosts form one network: a host that pairs with any member is paired with every member, and
remove takes the host out of the network on every member.
rotate-key makes a new key for signing session handovers; --revoke also disowns what the old key signed.`

type hostRef = targets.Host

type remoteTarget = targets.Remote

type targetNotFoundError struct{ target string }

func (e targetNotFoundError) Error() string { return fmt.Sprintf("no session matched '%s'", e.target) }

func (a *App) resolveTarget(ctx context.Context, target string) (*surface.Session, surface.Surface, error) {
	session, adapter, remote, err := a.resolveAnyTarget(ctx, target)
	if err != nil {
		return nil, nil, err
	}
	if remote != nil {
		return nil, nil, fmt.Errorf("%s is a session on host %s; this command is not available for sessions on another host yet", remote.Label(), remote.Host.Name)
	}
	return session, adapter, nil
}

// resolveAnyTarget resolves host::target on the named host and an
// unqualified target across this host and every paired host. A target that
// matches on more than one host is an error, never a pick.
// resolveReadTarget resolves a target for reading its history. A registered
// session the provider no longer lists is still readable by any registry
// match; writes resolve with resolveAnyTarget, which never resumes one by name.
func (a *App) resolveReadTarget(ctx context.Context, target string) (*surface.Session, surface.Surface, *remoteTarget, error) {
	session, adapter, remote, err := a.resolveAnyTarget(ctx, target)
	if err == nil || a.Registry == nil || !errors.Is(err, surface.ErrSessionNotFound) {
		return session, adapter, remote, err
	}
	var sid string
	var lookupErr error
	if kindText, selector, qualified := strings.Cut(target, ":"); qualified && a.adapters().ForSurface(surface.SurfaceKind(strings.ToLower(kindText))) != nil {
		sid, lookupErr = a.Registry.ResolveSurfaceTarget(surface.SurfaceKind(strings.ToLower(kindText)), selector)
	} else {
		sid, lookupErr = a.Registry.ResolveTarget(target)
	}
	if lookupErr != nil {
		return nil, nil, nil, err
	}
	registered, lookupErr := a.Registry.Session(sid)
	if lookupErr != nil {
		return nil, nil, nil, err
	}
	registeredAdapter, adapterErr := a.adapters().For(registered)
	if adapterErr != nil {
		return nil, nil, nil, adapterErr
	}
	return registered, registeredAdapter, nil, nil
}

func (a *App) resolveAnyTarget(ctx context.Context, target string) (*surface.Session, surface.Surface, *remoteTarget, error) {
	if a.registry() == nil {
		session, adapter, err := a.resolveLocalTarget(ctx, target)
		return session, adapter, nil, err
	}
	local, remote, err := a.targetResolver().Resolve(ctx, target)
	if err != nil {
		return nil, nil, nil, err
	}
	if remote != nil {
		return a.remoteResolved(*remote)
	}
	return local.session, local.adapter, nil, nil
}

type localTarget struct {
	session *surface.Session
	adapter surface.Surface
}

func (a *App) targetResolver() targets.Resolver[localTarget] {
	return targets.Resolver[localTarget]{
		Registry:     a.registry(),
		Coordinators: a.coordinator(),
		CallerLead:   a.callerLead,
		Local: func(ctx context.Context, target string) (localTarget, error) {
			session, adapter, err := a.resolveLocalTarget(ctx, target)
			return localTarget{session: session, adapter: adapter}, err
		},
		LocalMissing: func(err error) bool {
			var notFound targetNotFoundError
			return errors.As(err, &notFound) || errors.Is(err, sql.ErrNoRows) || errors.Is(err, surface.ErrSessionNotFound)
		},
		LocalLabel: func(local localTarget) string { return a.resolveDisplay(local.session.ID) },
		Remote:     a.remoteMatches,
	}
}

func (a *App) expandTargetLead(target string, identity registry.HostIdentity) (string, error) {
	return a.targetResolver().ExpandTargetLead(target, identity)
}

func (a *App) remoteResolved(match remoteTarget) (*surface.Session, surface.Surface, *remoteTarget, error) {
	if !a.daemonIsRunning() {
		return nil, nil, nil, fmt.Errorf("%s is a session on host %s, reached through the local daemon, which is not running; start it with: agenthail daemon start", match.Label(), match.Host.Name)
	}
	return nil, nil, &match, nil
}

func (a *App) remoteMatches(ctx context.Context, hostID, target string) ([]remoteTarget, error) {
	if a.daemonIsRunning() {
		client, err := a.daemonAPI()
		if err != nil {
			return nil, err
		}
		query := url.Values{"scope": []string{"remote"}, "target": []string{target}}
		if hostID != "" {
			query.Set("host", hostID)
		}
		var answer struct {
			Matches   []remoteTarget `json:"matches"`
			Errors    []string       `json:"errors"`
			Ambiguous []string       `json:"ambiguous"`
		}
		if err := client.getJSON(ctx, "/api/v1/resolve", query, &answer); err != nil {
			return nil, fmt.Errorf("resolve %q on paired hosts: %w", target, err)
		}
		if len(answer.Ambiguous) > 0 {
			return nil, targets.AmbiguousError{Message: fmt.Sprintf("ambiguous target %q: %s", target, strings.Join(answer.Ambiguous, "; "))}
		}
		if len(answer.Errors) > 0 {
			return nil, fmt.Errorf("resolve target %q: %s", target, strings.Join(answer.Errors, "; "))
		}
		return answer.Matches, nil
	}
	found, err := a.registry().MatchHostSessions(hostID, target)
	if err != nil {
		return nil, fmt.Errorf("match mirrored sessions: %w", err)
	}
	paired, err := a.registry().ListHosts()
	if err != nil {
		return nil, err
	}
	names := map[string]registry.PairedHost{}
	for _, host := range paired {
		names[host.ID] = host
	}
	matches := make([]remoteTarget, 0, len(found))
	for _, match := range found {
		host := names[match.HostID]
		matches = append(matches, remoteTarget{ID: hosts.Qualify(match.HostID, match.ID), Surface: match.Surface, Name: match.Name, Alias: match.Alias, Host: hostRef{ID: host.ID, Name: host.Name, State: host.State}, Exact: true})
	}
	return matches, nil
}

func remoteReceipt(data []byte) (delivery.Receipt, error) {
	var response struct {
		Status string           `json:"status"`
		Result delivery.Receipt `json:"result"`
	}
	if err := json.Unmarshal(data, &response); err != nil {
		return delivery.Receipt{}, fmt.Errorf("decode daemon receipt: %w", err)
	}
	if response.Result.Status == "" && response.Status == string(registry.DeliveryIntentSubmitted) {
		return delivery.Receipt{Evidence: surface.EvidenceUnknown, Status: response.Status, Detail: "the request is still being applied; its outcome is unknown until the host confirms it"}, nil
	}
	return response.Result, nil
}

func (a *App) mirroredSession(remote *remoteTarget) *surface.Session {
	host, id, qualified := hosts.Split(remote.ID)
	if a.registry() == nil || !qualified {
		return nil
	}
	if owner, err := a.registry().SessionHost(id); err != nil || owner != host {
		return nil
	}
	session, err := a.registry().Session(id)
	if err != nil {
		return nil
	}
	return session
}

func (a *App) sendRemote(ctx context.Context, remote *remoteTarget, message string, args []string, timeout time.Duration) error {
	wantStream, wantReply, jsonOut := hasFlag(args, "--stream"), hasFlag(args, "--reply"), hasFlag(args, "--json")
	if hasFlag(args, "--no-queue") {
		return fmt.Errorf("--no-queue is not available for %s: the daemon holds a send to another host until that host answers", remote.Label())
	}
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	turnOptions, err := parseSendTurnOptions(args)
	if err != nil {
		return err
	}
	payload, err := actionPayload(turnOptions)
	if err != nil {
		return err
	}
	payload["action"], payload["sessionId"], payload["message"] = "send", remote.ID, message
	caller, err := a.sender(ctx, flagVal(args, "--from"))
	if err != nil {
		return err
	}
	caller.mark(payload)
	if model := flagVal(args, "--model"); model != "" {
		payload["model"] = model
	}
	var stream sessionstream.Subscription
	var unfollowable error
	terminalClaude := false
	if wantStream || wantReply {
		if mirrored := a.mirroredSession(remote); mirrored != nil {
			terminalClaude = mirrored.Surface == surface.KindClaude && mirrored.Transport == "uds" && !hostRunsClaude(mirrored)
		}
		if terminalClaude && !caller.person {
			return errTerminalPeerTurns
		}
		stream, err = a.prepareDaemonSessionStream(ctx, nil, remote.Session())
		if err != nil && !terminalClaude {
			return err
		}
		unfollowable = err
		defer func() {
			if stream.Cancel != nil {
				stream.Cancel()
			}
		}()
	}
	data, _, err := client.action(ctx, payload)
	if err != nil {
		return fmt.Errorf("send to %s: %w", remote.Label(), err)
	}
	receipt, err := remoteReceipt(data)
	if err != nil {
		return err
	}
	if failed, err := reportFailedReceipt(&receipt, jsonOut); failed {
		return err
	}
	if (wantStream || wantReply) && unfollowable != nil {
		fmt.Fprintf(os.Stderr, "this send's turn on %s cannot be followed (%s); read the reply with 'agenthail last %s'\n", remote.Label(), unfollowable, remote.Label())
		wantStream, wantReply = false, false
	} else if (wantStream || wantReply) && terminalClaude && receipt.Evidence == surface.EvidenceTransportAccepted {
		fmt.Fprintf(os.Stderr, "%s took this message through its socket, so its turn cannot be followed; read the reply with 'agenthail last %s'\n", remote.Label(), remote.Label())
		wantStream, wantReply = false, false
	}
	if wantStream || wantReply {
		if _, note := a.followReceipt(ctx, receipt, *remote.Session(), &stream); note != "" {
			fmt.Fprintln(os.Stderr, note)
			wantStream, wantReply = false, false
		} else if receipt.Started && !jsonOut {
			fmt.Println(receipt.Detail)
		}
	}
	if receipt.Evidence == surface.EvidenceQueued || receipt.Status == string(registry.DeliveryIntentSubmitted) {
		if jsonOut {
			return emit(receipt)
		}
		if receipt.Evidence == surface.EvidenceQueued {
			fmt.Printf("queued for %s: %s\n", remote.Label(), receipt.Detail)
		} else {
			fmt.Printf("delivery submitted to %s; %s %s\n", remote.Label(), receipt.Detail, uncertainNote(remote.Label()))
		}
		return nil
	}
	follow := followTurn(receipt.TurnID)
	if receipt.DeliveredAs == surface.PersonNote {
		follow = followMessage(receipt.TurnID, nil)
	}
	if wantStream {
		return consumeDaemonStreamOutput(ctx, stream, follow, timeout)
	}
	if wantReply {
		reply, err := consumeSessionReply(ctx, stream, follow)
		if err != nil {
			return err
		}
		receipt.Evidence = surface.EvidenceReplyObserved
		if jsonOut {
			return emit(map[string]any{"delivery": receipt, "reply": reply, "joinedRunningTurn": follow.joined})
		}
		if follow.joined {
			fmt.Println(joinedRunningTurnNote)
		}
		if reply != nil && reply.Text != "" {
			fmt.Println(reply.Text)
		}
		return nil
	}
	if jsonOut {
		return emit(receipt)
	}
	if remote.Surface == surface.KindAgent {
		fmt.Printf("%s: %s\n", remote.Label(), receipt.Detail)
		return nil
	}
	fmt.Printf("sent to %s (turn %s)\n", remote.Label(), receipt.TurnID)
	return nil
}

func actionPayload(options any) (map[string]any, error) {
	encoded, err := json.Marshal(options)
	if err != nil {
		return nil, err
	}
	payload := map[string]any{}
	if err := json.Unmarshal(encoded, &payload); err != nil {
		return nil, err
	}
	return payload, nil
}

func (a *App) steerRemote(ctx context.Context, remote *remoteTarget, caller sender, message string, jsonOut bool) error {
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	payload := map[string]any{"action": "steer", "sessionId": remote.ID, "message": message}
	caller.mark(payload)
	data, _, err := client.action(ctx, payload)
	if err != nil {
		if isNothingToSteer(err) {
			return idleSteerRefusal(remote.Label())
		}
		return fmt.Errorf("steer %s: %w", remote.Label(), err)
	}
	receipt, err := remoteReceipt(data)
	if err != nil {
		return err
	}
	if jsonOut {
		return emit(receipt)
	}
	printSteerReceipt(receipt, remote.Label())
	return nil
}

func (a *App) interruptRemote(ctx context.Context, remote *remoteTarget, args []string) error {
	return a.controlRemote(ctx, remote, "interrupt", "", args)
}

func (a *App) isLocalHost(ref string) (bool, error) {
	identity, err := a.registry().HostIdentity()
	if err != nil {
		return false, fmt.Errorf("read host identity: %w", err)
	}
	return strings.EqualFold(ref, identity.ID) || strings.EqualFold(ref, identity.Name), nil
}

// A calling agent starts the session through the daemon, bounded by its reach, on this host or a paired one.
func (a *App) createThreadThroughDaemon(hostText string, request threadCreateRequest, creator string, args []string) error {
	timeout, err := commandTimeout(args, a.DefaultTimeout)
	if err != nil {
		return err
	}
	ctx, cancel, err := a.deadlineContext(timeout)
	if err != nil {
		return err
	}
	defer cancel()
	where := " on host " + hostText
	if hostText == "" {
		where = ""
	}
	payload, err := actionPayload(struct {
		surface.TurnOptions
		surface.LaunchSettings
	}{request.options.TurnOptions, request.options.LaunchSettings})
	if err != nil {
		return err
	}
	fields := map[string]string{"action": "session-create", "host": hostText, "surface": string(request.surface), "message": request.message, "cwd": request.cwd, "alias": request.alias, "model": request.model, "approvalPolicy": request.approval, "name": request.options.Name, "worktree": request.branch, "base": request.base, "agent": request.options.Agent, "permissionMode": request.options.PermissionMode, "configRoot": request.options.ConfigRoot, "sourceSessionId": creator, "item": request.item}
	if request.worktree {
		fields["isolation"] = "worktree"
	}
	if request.task {
		payload["task"] = true
	}
	for key, value := range fields {
		if value != "" {
			payload[key] = value
		}
	}
	var data []byte
	var status int
	if a.agentEnvironment() {
		data, status, err = a.agentCreate(ctx, payload)
		if err != nil {
			return err
		}
	} else {
		client, clientErr := a.daemonAPI()
		if clientErr != nil {
			return clientErr
		}
		if hostText == "" {
			data, status, err = client.actionReceipt(ctx, payload)
		} else {
			data, status, err = client.action(ctx, payload)
		}
	}
	var response struct {
		OK         bool                `json:"ok"`
		Status     string              `json:"status"`
		Accepted   bool                `json:"accepted"`
		Retryable  bool                `json:"retryable"`
		Detail     string              `json:"detail"`
		Warning    string              `json:"warning"`
		DeliveryID int64               `json:"deliveryId"`
		Session    *surface.Session    `json:"session"`
		Result     *surface.SendResult `json:"result"`
		Account    *claudepick.Pick    `json:"account"`
		Worktree   *threadWorktree     `json:"worktree"`
		TaskID     int64               `json:"taskId"`
		Error      json.RawMessage     `json:"error"`
	}
	message, code := "", ""
	if err != nil {
		var statusErr hosts.StatusError
		if !errors.As(err, &statusErr) || statusErr.Status != http.StatusBadGateway {
			return fmt.Errorf("create%s: %w", where, err)
		}
		message, code = statusErr.Message, statusErr.Code
	} else if decodeErr := json.Unmarshal(data, &response); decodeErr != nil {
		return fmt.Errorf("decode create response (HTTP %d): %w", status, decodeErr)
	} else {
		message, code = createErrorText(response.Error), createErrorCode(response.Error)
	}
	output := threadCreateOutput{OK: err == nil && response.OK, Status: response.Status, Code: code, Accepted: response.Accepted, Retryable: response.Retryable, Detail: response.Detail, Warning: response.Warning, DeliveryID: response.DeliveryID, Session: response.Session, Delivery: response.Result, Alias: request.alias, Account: response.Account, Worktree: response.Worktree, TaskID: response.TaskID, Error: message}
	output.Unknown = code == "create_unknown"
	if !output.OK {
		if output.Error == "" {
			output.Error = fmt.Sprintf("create%s failed", where)
		}
		if output.Status == "" {
			output.Status = createFailureStatus(code)
		}
		failure := errors.New(output.Error)
		if output.Unknown {
			failure = surface.DeliveryOutcomeUnknown(failure)
		}
		return emitThreadFailure(request, output, failure)
	}
	if request.jsonOut {
		return emit(output)
	}
	if output.Session == nil {
		return fmt.Errorf("create%s started no session", where)
	}
	_, raw, _ := hosts.Split(output.Session.ID)
	label := string(output.Session.Surface) + "/" + raw
	if request.alias != "" {
		label = "@" + request.alias
	}
	if hostText != "" {
		label = hostText + hosts.Separator + label
	}
	switch {
	case output.Status == string(registry.DeliveryIntentSubmitted):
		fmt.Printf("created %s in %s; first turn submitted: %s\n", label, output.Session.Cwd, output.Detail)
	case output.Delivery != nil && output.Delivery.UUID != "":
		fmt.Printf("created %s in %s and started turn %s\n", label, output.Session.Cwd, output.Delivery.UUID)
	default:
		fmt.Printf("created %s in %s\n", label, output.Session.Cwd)
	}
	if output.TaskID != 0 {
		fmt.Printf("task %d: wait on it with agenthail_wait or read it with agenthail_result\n", output.TaskID)
	}
	printThreadWorktree(output.Worktree)
	printPickedAccount(output.Account)
	return nil
}

func createErrorCode(raw json.RawMessage) string {
	var envelope struct {
		Code string `json:"code"`
	}
	if json.Unmarshal(raw, &envelope) == nil {
		return envelope.Code
	}
	return ""
}

func createFailureStatus(code string) string {
	switch code {
	case "create_unknown":
		return "unknown"
	case "create_storage_failed":
		return "storage_failed"
	}
	return "failed"
}

// A create's error is text in its receipt and an object in the API's error envelope.
func createErrorText(raw json.RawMessage) string {
	var text string
	if json.Unmarshal(raw, &text) == nil {
		return text
	}
	var envelope struct {
		Message string `json:"message"`
	}
	if json.Unmarshal(raw, &envelope) == nil {
		return envelope.Message
	}
	return ""
}

func (a *App) cmdHosts(args []string) error {
	if hasFlag(args, "--help") {
		fmt.Println(hostsUsage)
		return nil
	}
	positional := stripFlags(args)
	sub := "list"
	if len(positional) > 0 {
		sub, positional = positional[0], positional[1:]
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	switch sub {
	case "list", "ls":
		if len(positional) != 0 {
			return errors.New(hostsUsage)
		}
		return hostsList(ctx, client, hasFlag(args, "--json"))
	case "invite":
		if len(positional) != 0 {
			return errors.New(hostsUsage)
		}
		var invite struct {
			PairingURL string    `json:"pairingURL"`
			ExpiresAt  time.Time `json:"expiresAt"`
		}
		data, _, err := client.call(ctx, http.MethodPost, "/api/v1/pairings", nil, map[string]any{"name": "Agenthail host", "scopes": []string{"read", "control", registry.HostScope}}, nil)
		if err != nil {
			return fmt.Errorf("create host invite: %w", err)
		}
		if err := json.Unmarshal(data, &invite); err != nil {
			return err
		}
		fmt.Printf("On the other host run, before %s:\n  agenthail hosts add '%s'\n", invite.ExpiresAt.Local().Format(time.Kitchen), invite.PairingURL)
		return nil
	case "add":
		if len(positional) != 1 {
			return errors.New(hostsUsage)
		}
		var added struct {
			Host struct {
				registry.PairedHost
				Notice string `json:"notice"`
			} `json:"host"`
			Repaired bool `json:"repaired"`
		}
		data, _, err := client.call(ctx, http.MethodPost, "/api/v1/hosts", nil, map[string]string{"pairingUrl": positional[0], "address": flagVal(args, "--address"), "name": flagVal(args, "--name")}, nil)
		if err != nil {
			return fmt.Errorf("pair host: %w", err)
		}
		if err := json.Unmarshal(data, &added); err != nil {
			return err
		}
		if added.Repaired {
			fmt.Printf("paired %s (%s) again at %s; its sessions, held sends and ledger sync carry on\n", added.Host.Name, added.Host.ID, added.Host.Address)
		} else {
			fmt.Printf("paired %s (%s) at %s; target its sessions as %s::<target>\n", added.Host.Name, added.Host.ID, added.Host.Address, added.Host.Name)
			fmt.Println("the other hosts in each network pair with each other in the next minute; 'agenthail hosts' lists them")
		}
		if added.Host.Notice != "" {
			fmt.Println(added.Host.Notice)
		}
		return nil
	case "remove", "rm":
		if len(positional) != 1 {
			return errors.New(hostsUsage)
		}
		if _, _, err := client.call(ctx, http.MethodDelete, "/api/v1/hosts", nil, map[string]string{"host": positional[0]}, nil); err != nil {
			return fmt.Errorf("remove host: %w", err)
		}
		fmt.Printf("removed %s and its sessions; every other host in the network removes it too\n", positional[0])
		return nil
	case "name":
		var self struct {
			Host hostRef `json:"host"`
		}
		switch len(positional) {
		case 0:
			if err := client.getJSON(ctx, "/api/v1/host", nil, &self); err != nil {
				return err
			}
		case 1:
			data, _, err := client.call(ctx, http.MethodPut, "/api/v1/host", nil, map[string]string{"name": positional[0]}, nil)
			if err != nil {
				return fmt.Errorf("rename host: %w", err)
			}
			if err := json.Unmarshal(data, &self); err != nil {
				return err
			}
		default:
			return errors.New(hostsUsage)
		}
		fmt.Printf("%s (%s)\n", self.Host.Name, self.Host.ID)
		return nil
	case "rotate-key":
		if len(positional) != 0 {
			return errors.New(hostsUsage)
		}
		revoke := hasFlag(args, "--revoke")
		var rotated struct {
			Key struct {
				KeyID string `json:"keyId"`
			} `json:"key"`
		}
		data, _, err := client.call(ctx, http.MethodPost, "/api/v1/host/signing-key", nil, map[string]bool{"revoke": revoke}, nil)
		if err != nil {
			return fmt.Errorf("rotate signing key: %w", err)
		}
		if err := json.Unmarshal(data, &rotated); err != nil {
			return err
		}
		if revoke {
			fmt.Printf("new signing key %s; the old key is revoked, so paired hosts no longer accept handovers it signed\n", rotated.Key.KeyID)
		} else {
			fmt.Printf("new signing key %s; paired hosts still accept handovers the old key signed\n", rotated.Key.KeyID)
		}
		return nil
	}
	return fmt.Errorf("unknown hosts command %q\n%s", sub, hostsUsage)
}

func hostsList(ctx context.Context, client *daemonAPIClient, jsonOut bool) error {
	var listing struct {
		Host  hostRef `json:"host"`
		Hosts []struct {
			registry.PairedHost
			Detail       string `json:"detail"`
			Notice       string `json:"notice"`
			Problem      string `json:"problem"`
			SessionCount int    `json:"sessionCount"`
		} `json:"hosts"`
	}
	data, _, err := client.call(ctx, http.MethodGet, "/api/v1/hosts", nil, nil, nil)
	if err != nil {
		return err
	}
	if jsonOut {
		_, err := os.Stdout.Write(data)
		return err
	}
	if err := json.Unmarshal(data, &listing); err != nil {
		return err
	}
	fmt.Printf("this host: %s (%s)\n", listing.Host.Name, listing.Host.ID)
	if len(listing.Hosts) == 0 {
		fmt.Println("no paired hosts; pair one with 'agenthail hosts invite' on the other host")
		return nil
	}
	fmt.Printf("%-16s %-14s %-13s %-8s %-16s %s\n", "HOST", "ID", "STATE", "SESSIONS", "ADDRESS", "CONNECTED")
	for _, host := range listing.Hosts {
		contact := "never"
		if at, err := time.Parse(time.RFC3339Nano, host.ConnectedAt); err == nil {
			contact = relTime(at)
		}
		fmt.Printf("%-16s %-14s %-13s %-8d %-16s %s\n", truncate(host.Name, 16), host.ID, host.State, host.SessionCount, host.Address, contact)
		if detail := host.Detail; detail != "" {
			fmt.Printf("  %s\n", detail)
		} else if host.LastError != "" {
			fmt.Printf("  %s\n", host.LastError)
		}
		if host.Notice != "" {
			fmt.Printf("  %s\n", host.Notice)
		}
		if host.Problem != "" {
			fmt.Printf("  problem: %s\n", host.Problem)
		}
	}
	return nil
}

type listHostRow struct {
	Host        hostRef
	Alias       string
	Unavailable string
	QueueCount  int
}

func listRemoteSession(record registry.CatalogSessionState) (surface.Session, listHostRow) {
	var projection struct {
		Alias      string            `json:"alias"`
		Subagent   *surface.Subagent `json:"subagent"`
		Host       *hostRef          `json:"host"`
		QueueCount int               `json:"queueCount"`
	}
	_ = json.Unmarshal([]byte(record.ProjectionFingerprint), &projection)
	session := record.Session
	session.ID = hosts.Qualify(record.HostID, record.Session.ID)
	session.Subagent = projection.Subagent
	row := listHostRow{Host: hostRef{ID: record.HostID, Name: record.HostID}, Alias: projection.Alias, Unavailable: record.UnavailableReason, QueueCount: projection.QueueCount}
	if projection.Host != nil {
		row.Host = *projection.Host
	}
	return session, row
}

// channelMember resolves a channel member on this host or a paired host. A
// member on a paired host is stored as its mirrored row; whether it can take
// a message is that host's call when the channel sends; whether one here can
// is the daemon's call when it joins.
func (a *App) channelMember(ctx context.Context, target string, joining bool) (string, string, error) {
	resolve := a.resolveAnyTarget
	if joining {
		resolve = a.resolveDeliveryTarget
	}
	session, _, remote, err := resolve(ctx, target)
	if err != nil {
		return "", "", err
	}
	if remote != nil {
		_, raw, _ := hosts.Split(remote.ID)
		return raw, remote.Label(), nil
	}
	return session.ID, a.resolveDisplay(session.ID), nil
}

func relayRef(session *surface.Session, remote *remoteTarget) string {
	if remote != nil {
		return remote.ID
	}
	return session.ID
}

// addHostRelay creates a relay with an end on a paired host through the
// daemon, which stores it with its source: on that host when the source is
// there, otherwise here.
func (a *App) addHostRelay(ctx context.Context, from *surface.Session, fromRemote *remoteTarget, to *surface.Session, toRemote *remoteTarget, pattern string, once bool, handoff string) error {
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	payload := map[string]any{"action": "relay-add", "fromId": relayRef(from, fromRemote), "toId": relayRef(to, toRemote), "pattern": pattern, "once": once, "handoff": handoff}
	if _, _, err := client.action(ctx, payload); err != nil {
		return err
	}
	where := "this host"
	if fromRemote != nil {
		where = "host " + fromRemote.Host.Name
	}
	fromLabel, toLabel := a.resolveDisplay(relayRef(from, fromRemote)), a.resolveDisplay(relayRef(to, toRemote))
	if fromRemote != nil {
		fromLabel = fromRemote.Label()
	}
	if toRemote != nil {
		toLabel = toRemote.Label()
	}
	fmt.Printf("relay on %s: %s -> %s (pattern /%s/, %s)\n", where, fromLabel, toLabel, pattern, handoff)
	return nil
}

type hostRelays struct {
	Host   string              `json:"host"`
	Relays []registry.RouteRow `json:"relays,omitempty"`
	Error  string              `json:"error,omitempty"`
}

// pairedHostRelays reads each paired host's relays through the daemon. A
// host that cannot answer is listed with why.
func (a *App) pairedHostRelays(ctx context.Context) ([]hostRelays, error) {
	paired, err := a.registry().ListHosts()
	if err != nil || len(paired) == 0 {
		return nil, err
	}
	client, err := a.daemonAPI()
	if err != nil {
		return nil, err
	}
	result := make([]hostRelays, 0, len(paired))
	for _, host := range paired {
		var page struct {
			Relays []registry.RouteRow `json:"relays"`
		}
		entry := hostRelays{Host: host.Name}
		if err := client.getJSON(ctx, "/api/v1/relays", url.Values{"host": []string{host.ID}}, &page); err != nil {
			entry.Error = err.Error()
		} else {
			entry.Relays = page.Relays
		}
		result = append(result, entry)
	}
	return result, nil
}

// sessionDisplay names a session on this host or a paired host: a raw
// mirrored id or a host-qualified id reads as host::@alias or
// host::surface/name, the way its host lists it.
func (a *App) sessionDisplay(id string) string {
	if a.registry() == nil {
		return truncate(id, 24)
	}
	hostID, raw, qualified := hosts.Split(id)
	if !qualified {
		owner, err := a.registry().SessionHost(id)
		if err != nil || owner == "" {
			return a.resolveDisplay(id)
		}
		hostID = owner
	} else if identity, err := a.registry().HostIdentity(); err == nil && identity.ID == hostID {
		return a.resolveDisplay(raw)
	}
	name := hostID
	if paired, err := a.registry().ListHosts(); err == nil {
		for _, host := range paired {
			if host.ID == hostID {
				name = host.Name
			}
		}
	}
	rows, err := a.registry().HostCatalogRows(hostID)
	if err == nil {
		for _, record := range rows {
			if record.Session.ID != raw {
				continue
			}
			session, row := listRemoteSession(record)
			if row.Alias != "" {
				return name + hosts.Separator + "@" + row.Alias
			}
			if session.Name != "" {
				return name + hosts.Separator + fmt.Sprintf("%s/%s", session.Surface, truncate(session.Name, 20))
			}
		}
	}
	return name + hosts.Separator + truncate(raw, 24)
}
