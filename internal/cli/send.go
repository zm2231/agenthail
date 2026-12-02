package cli

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/coordinator"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sessionstream"
	"github.com/zm2231/agenthail/internal/surface"
)

func (a *App) cmdSend(args []string) error {
	positional := stripFlags(args)
	if len(positional) < 2 {
		return fmt.Errorf(`usage: agenthail send <target> "message" [--from <name>] [--stream] [--reply] [--json]`)
	}
	target := positional[0]
	message, err := messageText(strings.Join(positional[1:], " "))
	if err != nil {
		return err
	}
	if positional[1] != "-" && len(message) > 8000 {
		fmt.Fprintf(os.Stderr, "warning: message is %d chars; shell may have truncated it. Use '-' to read from stdin for long messages:\n  echo '...' | agenthail send %s -\n  agenthail send %s - < file.txt\n", len(message), target, target)
	}
	if message == "" {
		return fmt.Errorf("message is empty")
	}
	wantStream := hasFlag(args, "--stream")
	wantReply := hasFlag(args, "--reply")
	jsonOut := hasFlag(args, "--json")
	if wantStream && wantReply {
		return fmt.Errorf("--stream and --reply cannot be combined; choose live deltas or the completed reply")
	}
	if wantStream && jsonOut {
		return fmt.Errorf("--stream and --json cannot be combined; JSON event streaming is not implemented")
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

	fromLabel := flagVal(args, "--from")
	caller, err := a.sender(ctx, fromLabel)
	if err != nil {
		return err
	}
	source := caller.session
	if fromLabel != "" {
		message = fmt.Sprintf("[from %s] %s", fromLabel, message)
	}

	_, peerLead, err := a.leadTarget(target)
	if err != nil {
		return err
	}
	if peerLead != nil && !hasFlag(args, "--stream") && !hasFlag(args, "--reply") {
		return a.sendToNamedCoordinator(ctx, *peerLead, message, args)
	}
	if target, err = a.expandLead(target); err != nil {
		return err
	}
	coord := a.coordinator()
	_, byName := coord.Named(target)
	if spec, named := coord.Named(target); named && !coord.Started(spec) {
		return a.sendToNamedCoordinator(ctx, spec, message, args)
	}
	sess, surf, remote, err := a.resolveDeliveryTarget(ctx, target)
	if err != nil {
		return err
	}
	if (wantStream || wantReply) && a.isAgentIdentityTarget(sess, remote) {
		return fmt.Errorf("%s is an agent identity: a message to it waits in its inbox and nothing replies here, so --reply and --stream have nothing to wait for. Send without them; its agent answers by sending to you", target)
	}
	if remote != nil {
		if _, err := a.payloadScope(ctx, "send", map[string]any{"action": "send", "sessionId": remote.ID, "message": message, "busyDelivery": "queue", "noQueue": hasFlag(args, "--no-queue")}); err != nil {
			return err
		}
		return a.sendRemote(ctx, remote, message, args, timeout)
	}
	spec, coordinated := coord.Of(sess.ID)
	if coordinated {
		_, err = a.agentScope(ctx, daemonapi.ScopeRequest{Action: "lead-send", Project: spec.ProjectID})
	} else {
		_, err = a.payloadScope(ctx, "send", map[string]any{"action": "send", "sessionId": sess.ID, "message": message, "busyDelivery": "queue", "noQueue": hasFlag(args, "--no-queue")})
	}
	if err != nil {
		return err
	}
	route, unreadable := coord.RouteOf(ctx, sess.ID, coordinator.FromAgent("", source))
	if unreadable != nil && (!surface.IsDeliveryUnavailable(unreadable) || hasFlag(args, "--no-queue")) {
		return unreadable
	}
	if route.Moved {
		fmt.Fprintf(os.Stderr, "Sending to @%s instead: %s.\n", spec.Name, route.Reason)
		if sess, surf, _, err = a.resolveAnyTarget(ctx, route.Current); err != nil {
			return err
		}
	} else if route.Replaced {
		coordinated = false
	}
	if !surf.Capabilities().Send {
		return fmt.Errorf("%s does not support send", surf.Name())
	}
	if err := a.ensureWritableTarget(ctx, sess, surf); err != nil {
		return err
	}
	if surface.RouteFor(surf, sess, caller.author()) == surface.RoutePeer && !hostRunsClaude(sess) && (wantStream || wantReply) {
		return errTerminalPeerTurns
	}

	if wantStream && !surf.Capabilities().Stream {
		return fmt.Errorf("%s does not support stream", surf.Name())
	}
	baseline := ""
	var daemonStream sessionstream.Subscription
	useDaemonStream := a.daemonIsRunning() && (wantStream || wantReply)
	if useDaemonStream {
		daemonStream, err = a.prepareDaemonSessionStream(ctx, surf, sess)
		if err != nil {
			return err
		}
		defer func() {
			if daemonStream.Cancel != nil {
				daemonStream.Cancel()
			}
		}()
	} else if wantReply {
		observation, observeErr := surf.Observe(ctx, sess)
		if observeErr != nil {
			return fmt.Errorf("establish reply cursor before send: %w", observeErr)
		}
		if observation != nil {
			baseline = observation.CompletedTurnID
		}
	}
	turnOptions, err := parseSendTurnOptions(args)
	if err != nil {
		return err
	}
	options := surface.SendOptions{Model: flagVal(args, "--model"), TurnOptions: turnOptions, SourceSessionID: source, Author: caller.author()}
	addressed := *sess
	followsJournal := false
	dispatcher := a.dispatcher()
	var receipt *delivery.Receipt
	syntheticNotion := surf.Name() == surface.KindNotion && (sess.ID == "new" || strings.HasPrefix(sess.ID, "new:"))
	syntheticNotionName := ""
	var notionName registry.AliasReservation
	if syntheticNotion {
		syntheticNotionName = sess.Name
		if a.registry() != nil {
			if notionName, err = a.registry().ReserveAlias(syntheticNotionName, time.Now().Add(timeout+threadNameMargin)); err != nil {
				return fmt.Errorf("reserve thread alias: %w", err)
			}
			defer a.cleanUp("free the name @"+notionName.Name, func() error { return a.registry().ReleaseAliasReservation(notionName) })
		}
	}
	if unreadable != nil {
		receipt, err = coord.Hold(sess, message, options, unreadable)
	} else if coordinated {
		var answer coordinatorSendAnswer
		if answer, err = a.coordinatorSend(ctx, spec, message, options, hasFlag(args, "--no-queue")); err == nil {
			route.Annotate(&answer.Result, spec.Name)
			receipt = &answer.Result
			ref := target
			if !byName && answer.Started {
				ref = answer.Result.SessionID
			}
			sess = a.receiptSession(answer.Result, addressed)
			if wantStream || wantReply {
				following, note := a.followReceipt(ctx, answer.Result, addressed, &daemonStream)
				if note != "" {
					fmt.Fprintln(os.Stderr, note)
					wantStream, wantReply = false, false
				} else if following.ID != addressed.ID {
					if !jsonOut {
						fmt.Println(answer.Result.Detail)
					}
					addressed, useDaemonStream, followsJournal = *following, true, true
				}
			}
			if answer.Started && !wantStream && !wantReply {
				return printCoordinatorAnswer(answer, ref, jsonOut)
			}
		}
	} else if hostRunsClaude(sess) && a.daemonIsRunning() {
		// The daemon runs the Claude host; this process may not share the
		// environment that says where its Claude processes keep their sockets.
		receipt, err = a.sendThroughDaemon(ctx, sess, message, options, hasFlag(args, "--no-queue"))
	} else if hasFlag(args, "--no-queue") || syntheticNotion {
		receipt, err = dispatcher.DeliverWithoutQueue(ctx, surf, sess, message, "", options)
	} else {
		receipt, err = dispatcher.DeliverWithOptions(ctx, surf, sess, message, "", options)
	}
	if errors.Is(err, surface.ErrOpenIsTheDaemons) {
		receipt, err = a.sendThroughDaemon(ctx, sess, message, options, hasFlag(args, "--no-queue"))
	}
	if err != nil {
		if syntheticNotion && errors.Is(err, delivery.ErrTargetBusy) {
			return fmt.Errorf("a new Notion thread must be created immediately and cannot be queued; retry 'agenthail send %s ...'", target)
		}
		if hasFlag(args, "--no-queue") && isTargetBusy(err) {
			return busyRefusal(target)
		}
		return err
	}

	if receipt.Evidence == surface.EvidenceQueued {
		warnQueuedWithoutDaemon(os.Stderr)
		if jsonOut {
			return emit(receipt)
		} else {
			if receipt.WaitingOn != nil {
				fmt.Printf("queued #%d for %s, which is waiting on %s; it delivers %s\n", receipt.QueueID, a.sendTarget(sess), receipt.WaitedOn, delivery.AfterAnswer(receipt.WaitedOn))
			} else {
				steerTarget := target
				if coordinated && !byName {
					steerTarget = sess.ID
				}
				fmt.Printf("target is active; queued #%d for %s and will deliver when the current turn finishes (use 'agenthail steer %s \"message\"' to affect the current turn)\n", receipt.QueueID, a.sendTarget(sess), steerTarget)
			}
		}
		return nil
	}
	if failed, err := reportFailedReceipt(receipt, jsonOut); failed {
		return err
	}
	if receipt.Status == string(registry.DeliveryIntentSubmitted) {
		if jsonOut {
			return emit(receipt)
		}
		if receipt.DeliveryID != 0 {
			fmt.Printf("delivery submitted (id %d); %s %s\n", receipt.DeliveryID, receipt.Detail, uncertainNote(target))
		} else {
			fmt.Printf("delivery submitted; %s %s\n", receipt.Detail, uncertainNote(target))
		}
		return nil
	}
	if syntheticNotion && receipt.TurnID != "" {
		sess.ID = receipt.TurnID
		sess.Name = syntheticNotionName
		receipt.SessionID = sess.ID
		if a.registry() != nil {
			if err := a.registry().RecordObservedSession(*sess); err != nil {
				return fmt.Errorf("Notion thread %s was created but could not be registered: %w", sess.ID, err)
			}
			if err := a.registry().BindReservedAlias(notionName, sess.ID); err != nil {
				return fmt.Errorf("Notion thread %s was created but alias %q could not be registered: %w", sess.ID, syntheticNotionName, err)
			}
		}
	}

	if (wantStream || wantReply) && !followsJournal && sess.Surface == surface.KindClaude && (sess.ID != addressed.ID || surface.RouteFor(surf, sess, options.Author).TransportOnly() && !hostRunsClaude(sess)) {
		fmt.Fprintf(os.Stderr, "the closed session was resumed as %s, whose turns this send cannot follow; read the reply with 'agenthail last %s'\n", sess.ID, target)
		wantStream, wantReply = false, false
	}
	follow := followTurn(receipt.TurnID)
	if surface.RouteFor(surf, sess, options.Author) == surface.RoutePeer {
		follow = followMessage(receipt.TurnID, deliverySettled(a.registry(), receipt.DeliveryID))
	}
	if wantStream {
		if useDaemonStream {
			return repeatIsANote(consumeDaemonStreamOutput(ctx, daemonStream, follow, timeout))
		}
		return streamDirectOutput(ctx, surf, sess, receipt.TurnID, timeout)
	}

	if wantReply {
		var reply *surface.ReplyResult
		if useDaemonStream {
			reply, err = consumeSessionReply(ctx, daemonStream, follow)
		} else {
			reply, err = waitForReply(ctx, surf, sess, baseline, receipt.TurnID, timeout)
		}
		if errors.Is(err, errRepeatDropped) && jsonOut {
			receipt.Evidence, receipt.Status, receipt.Detail = surface.EvidenceFailed, string(registry.DeliveryIntentFailed), registry.PeerRepeatFailure
			return emit(map[string]any{"delivery": receipt, "reply": nil, "joinedRunningTurn": follow.joined})
		}
		if err != nil {
			return repeatIsANote(err)
		}
		receipt.Evidence = surface.EvidenceReplyObserved
		if a.registry() != nil {
			text := ""
			if reply != nil {
				text = reply.Text
			}
			_ = a.registry().RecordHistory(registry.HistoryEntry{Kind: "reply", SessionID: sess.ID, CompletionID: receipt.TurnID, Result: text})
		}
		if jsonOut {
			return emit(map[string]any{"delivery": receipt, "reply": reply, "joinedRunningTurn": follow.joined})
		}
		if follow.joined {
			fmt.Println(joinedRunningTurnNote)
		}
		if reply != nil && reply.Text != "" {
			fmt.Println(reply.Text)
		}
	}

	if jsonOut {
		return emit(receipt)
	} else if surface.IsAgentIdentity(sess) {
		fmt.Println(receipt.Detail)
	} else if receipt.Evidence == surface.EvidenceTransportAccepted {
		fmt.Printf("accepted by Claude socket (message %s); receiver policy and model completion are pending\n", receipt.TurnID)
	} else if follow.messageID != "" && follow.turnID != "" {
		fmt.Printf("sent (message %s, turn %s)\n", receipt.TurnID, follow.turnID)
	} else {
		fmt.Printf("sent (turn %s)\n", receipt.TurnID)
	}
	if receipt.Notice != "" && !jsonOut {
		fmt.Println(receipt.Notice)
	}
	return nil
}

func (a *App) isAgentIdentityTarget(sess *surface.Session, remote *remoteTarget) bool {
	if remote == nil {
		return surface.IsAgentIdentity(sess)
	}
	return remote.Surface == surface.KindAgent
}

func waitForReply(ctx context.Context, adapter surface.Surface, session *surface.Session, baseline, turnID string, timeout time.Duration) (*surface.ReplyResult, error) {
	deadline := time.NewTimer(timeout)
	defer deadline.Stop()
	ticker := time.NewTicker(300 * time.Millisecond)
	defer ticker.Stop()
	seenActiveTurn := false
	for {
		select {
		case <-ctx.Done():
			return nil, fmt.Errorf("timed out waiting for reply after %s: %w", timeout, ctx.Err())
		case <-deadline.C:
			return nil, fmt.Errorf("timed out waiting for reply after %s", timeout)
		case <-ticker.C:
			observation, err := adapter.Observe(ctx, session)
			if err != nil {
				return nil, err
			}
			if observation != nil && observation.ActiveTurnID != "" && (turnID == "" || observation.ActiveTurnID == turnID) {
				seenActiveTurn = true
			}
			if observation != nil && adapter.Name() == surface.KindCodex && turnID != "" && observation.TerminalTurnID == turnID && observation.CompletedTurnID != turnID {
				return nil, fmt.Errorf("turn %s ended without an assistant reply", turnID)
			}
			if seenActiveTurn && observation != nil && observation.Status == surface.StatusIdle && observation.ActiveTurnID == "" && observation.CompletedTurnID == baseline {
				return nil, fmt.Errorf("turn %s ended without a completed assistant reply", turnID)
			}
			if observation == nil || observation.Reply == nil || !observation.Reply.Done {
				continue
			}
			if observation.CompletedTurnID == baseline {
				continue
			}
			if observation.Reply.Error != "" {
				return nil, fmt.Errorf("turn %s did not complete successfully: %s", observation.CompletedTurnID, observation.Reply.Error)
			}
			if turnID != "" && observation.CompletedTurnID != turnID && adapter.Name() == surface.KindCodex {
				continue
			}
			return observation.Reply, nil
		}
	}
}

func commandTimeout(args []string, fallback time.Duration) (time.Duration, error) {
	value := flagVal(args, "--timeout")
	if value == "" {
		return fallback, nil
	}
	timeout, err := time.ParseDuration(value)
	if err != nil || timeout <= 0 {
		return 0, fmt.Errorf("--timeout must be a positive duration such as 30s or 2m")
	}
	return timeout, nil
}

func sessionReadBefore(args []string) (int64, error) {
	value := flagVal(args, "--before")
	if value == "" {
		return 0, nil
	}
	cursor, err := strconv.ParseInt(value, 10, 64)
	if err != nil || cursor <= 0 {
		return 0, fmt.Errorf("--before must be a positive activity cursor")
	}
	return cursor, nil
}
