package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

func replyWith(write func(http.ResponseWriter)) actionReply {
	recorder := newActionRecorder()
	write(recorder)
	return recorder.reply()
}

func (d *Daemon) routeHostAction(ctx context.Context, p principal, raw []byte, key string) actionReply {
	if len(raw) > actionRequestBodyLimit {
		return replyWith(func(w http.ResponseWriter) {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "invalid dashboard request")
		})
	}
	var request map[string]any
	if json.Unmarshal(raw, &request) != nil {
		return d.decodeAction(ctx, p, raw, key)
	}
	if author, _ := request["author"].(string); p.Kind == principalSession && author != "" {
		return replyWith(func(w http.ResponseWriter) {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "a session cannot name an author; its messages are its own")
		})
	}
	if action, _ := request["action"].(string); !p.forThePerson() && personOnlyActions[action] != nil && !sessionDismissal(request) {
		return replyWith(func(w http.ResponseWriter) { writeActionResult(w, actionResult{}, personOnlyActions[action]) })
	}
	if attempt := attemptFrom(ctx); attempt != nil && attempt.prior != nil {
		return d.resendHostAction(ctx, p, key, *attempt.prior)
	}
	if err := d.resolveStartItem(ctx, request); err != nil {
		return replyWith(func(w http.ResponseWriter) { writeActionResult(w, actionResult{}, err) })
	}
	host, rewritten, err := d.routeActionRequest(ctx, request)
	if err != nil {
		return replyWith(func(w http.ResponseWriter) {
			var owned registry.SessionOwnedError
			var failure *actionError
			switch {
			case errors.As(err, &owned):
				writeRouteError(w, err)
			case errors.As(err, &failure):
				writeActionResult(w, actionResult{}, err)
			default:
				writeAPIError(w, http.StatusBadRequest, "invalid_request", err.Error())
			}
		})
	}
	if host == nil {
		if rewritten || request["startItem"] != nil {
			raw, _ = json.Marshal(request)
		}
		return d.decodeAction(ctx, p, raw, key)
	}
	if err := d.hostTransit(ctx, host); err != nil {
		return replyWith(func(w http.ResponseWriter) { writeActionResult(w, actionResult{}, err) })
	}
	if err := incompatibleHost(host); err != nil {
		return replyWith(func(w http.ResponseWriter) { writeActionResult(w, actionResult{}, err) })
	}
	if action, _ := request["action"].(string); action == "send" || action == "channel-send" {
		if _, fromHost := requestingHost(ctx); !fromHost || request["sentAt"] == nil {
			request["sentAt"] = time.Now().UTC().Format(time.RFC3339Nano)
		}
	}
	hostTask := false
	if task, _ := request["task"].(bool); task && request["action"] == "session-create" {
		if err := d.hostTaskParent(request); err != nil {
			return replyWith(func(w http.ResponseWriter) { writeActionResult(w, actionResult{}, err) })
		}
		hostTask = true
	}
	body, _ := json.Marshal(request)
	release := d.holdArchiveNotices(p, request)
	reply := d.forwardHostAction(ctx, p, key, host, request, body)
	d.cancelForwardedArchiveTask(p, request, reply)
	release()
	if hostTask && !provisionalActionReply(reply) {
		reply = d.recordHostTask(host, request, reply)
	}
	return reply
}

// Only the host a forward last reached holds a receipt for its key, so a
// resend goes there with the bytes it sent, whatever the route says now. A
// host that never got the request answers that the session moved, and the
// forward follows it.
func (d *Daemon) resendHostAction(ctx context.Context, p principal, key string, prior actionForward) actionReply {
	host, paired := d.pairedHost(prior.Host)
	if !paired {
		return replyWith(func(w http.ResponseWriter) {
			writeAPIError(w, http.StatusConflict, "action_outcome_unknown", "This request was forwarded to a host that is no longer paired, and it did not answer, so it may have happened. Check what it was meant to change before sending it again as a new request.")
		})
	}
	if err := d.hostTransit(ctx, host); err != nil {
		return replyWith(func(w http.ResponseWriter) { writeActionResult(w, actionResult{}, err) })
	}
	if err := incompatibleHost(host); err != nil {
		return replyWith(func(w http.ResponseWriter) { writeActionResult(w, actionResult{}, err) })
	}
	var request map[string]any
	_ = json.Unmarshal(prior.Body, &request)
	release := d.holdArchiveNotices(p, request)
	reply := d.forwardHostAction(ctx, p, key, host, request, prior.Body)
	d.cancelForwardedArchiveTask(p, request, reply)
	release()
	if task, _ := request["task"].(bool); !task || request["action"] != "session-create" || provisionalActionReply(reply) {
		return reply
	}
	if reply.Status >= http.StatusOK && reply.Status < http.StatusMultipleChoices {
		if err := d.hostTaskParent(request); err != nil {
			return replyWith(func(w http.ResponseWriter) {
				writeAPIError(w, http.StatusConflict, "task_parent_moved", fmt.Sprintf("The session started on host %s, but the session that asked for it is no longer on this computer, so it is not recorded as its task here: %s", host.record.Name, err))
			})
		}
	}
	return d.recordHostTask(host, request, reply)
}

func (d *Daemon) decodeAction(ctx context.Context, p principal, raw []byte, key string) actionReply {
	var request dashboardActionRequest
	if err := json.NewDecoder(io.LimitReader(bytes.NewReader(raw), actionRequestBodyLimit)).Decode(&request); err != nil {
		return replyWith(func(w http.ResponseWriter) {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "invalid dashboard request: "+err.Error())
		})
	}
	if _, fromHost := requestingHost(ctx); !fromHost {
		request.SentAt = time.Time{}
	}
	return d.doAction(withActionKey(ctx, key), p, request)
}

func apiV1Reply(reply actionReply) actionReply {
	return replyWith(func(w http.ResponseWriter) { apiV1Respond(w, reply.write) })
}
