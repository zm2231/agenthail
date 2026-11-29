package cli

import (
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func (a *App) cmdThreadOperation(args []string) (operationErr error) {
	defer func() {
		if operationErr != nil && hasFlag(args, "--json") {
			_ = emit(map[string]any{"ok": false, "unknown": surface.IsDeliveryOutcomeUnknown(operationErr), "error": operationErr.Error()})
		}
	}()
	if err := validateThreadOperationArgs(args); err != nil {
		return err
	}
	positional := stripFlags(args)
	if len(positional) < 2 {
		return fmt.Errorf("%s", threadUsage)
	}
	timeout, err := commandTimeout(args, a.DefaultTimeout)
	if err != nil {
		return err
	}
	ctx, cancel, err := a.deadlineContext(timeout)
	if err != nil {
		return err
	}
	defer cancel()
	operation, target := positional[0], positional[1]
	var session *surface.Session
	var adapter surface.Surface
	if operation == "stop" || operation == "resume" || operation == "logs" || operation == "status" {
		if a.registry() != nil {
			selector := strings.TrimPrefix(target, "claude:")
			if id, e := a.registry().ResolveTarget(selector); e == nil {
				session, _ = a.registry().Session(id)
			}
		}
		if session != nil {
			adapter, err = a.adapters().For(session)
			if err != nil {
				return err
			}
		}
	}
	if session == nil {
		var remote *remoteTarget
		session, adapter, remote, err = a.resolveAnyTarget(ctx, target)
		if err != nil {
			return err
		}
		if remote != nil {
			if operation != "logs" && operation != "status" {
				if err := a.controlScope(ctx, nil, remote); err != nil {
					return err
				}
			}
			return a.threadOperationRemote(ctx, remote, operation, positional, args)
		}
	}
	if operation != "logs" && operation != "status" {
		if err := a.controlScope(ctx, session, nil); err != nil {
			return err
		}
	}
	var output any
	switch operation {
	case "fork":
		forker, ok := adapter.(surface.SessionForker)
		if !ok {
			return surface.ErrUnsupported
		}
		creator, err := a.sourceSessionID(ctx, flagVal(args, "--from"))
		if err != nil {
			return err
		}
		var name registry.AliasReservation
		if a.registry() != nil {
			if name, err = a.registry().ReserveAlias(strings.TrimPrefix(flagVal(args, "--alias"), "@"), time.Now().Add(timeout+threadNameMargin)); err != nil {
				return fmt.Errorf("reserve fork alias: %w", err)
			}
			defer a.cleanUp("free the name @"+name.Name, func() error { return a.registry().ReleaseAliasReservation(name) })
		}
		fork, err := forker.ForkSession(ctx, session, surface.ForkOptions{Model: flagVal(args, "--model"), LastTurnID: flagVal(args, "--last-turn")})
		if errors.Is(err, surface.ErrOpenIsTheDaemons) {
			target, err := a.throughDaemon(session)
			if err != nil {
				return err
			}
			if err := a.registry().ReleaseAliasReservation(name); err != nil {
				return err
			}
			return a.threadOperationRemote(ctx, target, operation, positional, args)
		}
		if err != nil {
			return err
		}
		if fork == nil {
			return fmt.Errorf("fork returned no session")
		}
		if a.registry() != nil {
			if err := a.registry().RecordObservedSession(*fork); err != nil {
				return err
			}
			if err := a.registry().BindReservedAlias(name, fork.ID); err != nil {
				return err
			}
			if err := a.registry().RecordSessionOrigin(registry.OriginOf(fork.ID, creator)); err != nil {
				return fmt.Errorf("fork %s was created, but who started it could not be recorded: %w", fork.ID, err)
			}
		}
		output = map[string]any{"session": fork}
	case "queue":
		if len(positional) < 3 {
			return fmt.Errorf("native queue action is required")
		}
		queue, ok := adapter.(surface.NativeQueuer)
		if !ok {
			return surface.ErrUnsupported
		}
		request, generated := nativeQueueRequest(positional, args)
		output, err = queue.NativeQueue(ctx, session, request)
		err = retryWithClientID(err, generated, request.ClientID)
	case "status", "stop", "resume", "logs":
		lifecycle, ok := adapter.(surface.SessionLifecycle)
		if !ok {
			return surface.ErrUnsupported
		}
		if operation == "resume" {
			if daemonOwned, ownerErr := a.registry().StartedByDaemon(session.ID); ownerErr != nil || daemonOwned {
				return errors.Join(ownerErr, registry.ErrDaemonSession)
			}
		}
		addressed := *session
		output, err = lifecycle.SessionAction(ctx, session, operation)
		if errors.Is(err, surface.ErrOpenIsTheDaemons) {
			target, err := a.throughDaemon(session)
			if err != nil {
				return err
			}
			return a.threadOperationRemote(ctx, target, operation, positional, args)
		}
		if err == nil && operation == "resume" {
			err = (delivery.Dispatcher{Registry: a.registry()}).RegisterReached(&addressed, session)
		}
	default:
		return fmt.Errorf("%s", threadUsage)
	}
	if err != nil {
		return err
	}
	if a.registry() != nil && operation != "status" && operation != "logs" && !(operation == "queue" && len(positional) > 2 && positional[2] == "list") {
		_ = a.registry().RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: strings.Join(positional[:min(3, len(positional))], " ")})
	}
	return emit(output)
}

func validateThreadOperationArgs(args []string) error {
	if len(args) == 0 {
		return fmt.Errorf("%s", threadUsage)
	}
	allowed := map[string]bool{"--timeout": true, "--json": true}
	switch args[0] {
	case "fork":
		for _, flag := range []string{"--model", "--last-turn", "--alias", "--from"} {
			allowed[flag] = true
		}
	case "queue":
		for _, flag := range []string{"--id", "--ids", "--client-id", "--cursor"} {
			allowed[flag] = true
		}
	case "status", "stop", "resume", "logs":
	default:
		return fmt.Errorf("%s", threadUsage)
	}
	for i := 1; i < len(args); i++ {
		if args[i] == "--" {
			break
		}
		if !strings.HasPrefix(args[i], "--") {
			continue
		}
		if !allowed[args[i]] {
			return fmt.Errorf("%s does not accept %s", args[0], args[i])
		}
		if args[i] != "--json" {
			i++
		}
	}
	return nil
}

func nativeQueueRequest(positional, args []string) (request surface.NativeQueueRequest, generated bool) {
	request = surface.NativeQueueRequest{Action: positional[2], Message: strings.Join(positional[3:], " "), ID: flagVal(args, "--id"), ClientID: flagVal(args, "--client-id"), Cursor: flagVal(args, "--cursor")}
	if ids := flagVal(args, "--ids"); ids != "" {
		request.IDs = strings.Split(ids, ",")
	}
	if request.Action == "add" && request.ClientID == "" {
		request.ClientID, generated = "cli-"+uuid.NewString(), true
	}
	return request, generated
}

func retryWithClientID(err error, generated bool, clientID string) error {
	if err == nil || !generated {
		return err
	}
	return fmt.Errorf("%w (it may have been queued; retry with --client-id %s so it is not queued twice)", err, clientID)
}
