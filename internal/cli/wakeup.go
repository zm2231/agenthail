package cli

import (
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"net/http"
	"strconv"
	"strings"
	"time"
)

const wakeupUsage = `usage: agenthail wakeup <me|@alias|session-id> (--at <time with zone offset> | --in <duration>) [message] [--json]
       agenthail wakeup list [--json]
       agenthail wakeup cancel <id> [--json]`

type wakeupLine struct {
	ID      int64     `json:"id"`
	From    string    `json:"from"`
	For     string    `json:"for"`
	Due     time.Time `json:"due"`
	Message string    `json:"message,omitempty"`
}

func (a *App) cmdWakeup(args []string) error {
	positional := stripFlags(args)
	if len(positional) == 0 || hasFlag(args, "--help") {
		return errors.New(wakeupUsage)
	}
	request := map[string]any{}
	switch positional[0] {
	case "list":
		if len(positional) != 1 {
			return errors.New(wakeupUsage)
		}
		request["list"] = true
	case "cancel":
		if len(positional) != 2 {
			return errors.New(wakeupUsage)
		}
		id, err := strconv.ParseInt(positional[1], 10, 64)
		if err != nil || id < 1 {
			return fmt.Errorf("cancel takes a wakeup's id, as agenthail wakeup list shows it")
		}
		request["cancel"] = id
	default:
		at, in := flagVal(args, "--at"), flagVal(args, "--in")
		if (at == "") == (in == "") {
			return fmt.Errorf("say when with --at or --in, not both\n%s", wakeupUsage)
		}
		request["target"] = positional[0]
		if at != "" {
			request["at"] = at
		} else {
			minutes, err := wakeupMinutes(in)
			if err != nil {
				return err
			}
			request["after"] = minutes
		}
		if len(positional) > 1 {
			message, err := messageText(strings.Join(positional[1:], " "))
			if err != nil {
				return err
			}
			request["message"] = message
		}
	}
	ctx, cancel, err := a.timedContext(args, controlCommandTimeout)
	if err != nil {
		return err
	}
	defer cancel()
	caller, err := a.sender(ctx, "")
	if err != nil {
		return err
	}
	if caller.session == "" {
		return errors.New("a wakeup is set by an agent session: run agenthail wakeup inside one")
	}
	client, err := a.daemonAPI()
	if err != nil {
		return fmt.Errorf("the daemon keeps wakeups: %w", err)
	}
	payload := map[string]any{"action": "wakeup", "wakeup": request}
	caller.mark(payload)
	data, status, err := client.actionReceipt(ctx, payload)
	if err != nil {
		return err
	}
	if status != http.StatusOK {
		return actionError(data)
	}
	var reply struct {
		Wakeup    *wakeupLine  `json:"wakeup"`
		Cancelled *wakeupLine  `json:"cancelled"`
		Wakeups   []wakeupLine `json:"wakeups"`
	}
	if err := json.Unmarshal(data, &reply); err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(json.RawMessage(data))
	}
	switch {
	case reply.Wakeup != nil:
		fmt.Printf("Wakeup %d for %s at %s\n", reply.Wakeup.ID, reply.Wakeup.For, reply.Wakeup.Due.Local().Format("Mon Jan 2 15:04 MST"))
	case reply.Cancelled != nil:
		fmt.Printf("Cancelled wakeup %d for %s\n", reply.Cancelled.ID, reply.Cancelled.For)
	case len(reply.Wakeups) == 0:
		fmt.Println("No wakeups pending")
	default:
		for _, w := range reply.Wakeups {
			fmt.Printf("%d\t%s\t%s -> %s\t%s\n", w.ID, w.Due.Local().Format("Mon Jan 2 15:04 MST"), w.From, w.For, w.Message)
		}
	}
	return nil
}

func wakeupMinutes(value string) (int, error) {
	if minutes, err := strconv.Atoi(value); err == nil && minutes > 0 {
		return minutes, nil
	}
	duration, err := time.ParseDuration(value)
	if err != nil || duration < time.Minute {
		return 0, fmt.Errorf("--in is a duration of a minute or more, such as 90m or 2h")
	}
	return int(math.Ceil(duration.Minutes())), nil
}
