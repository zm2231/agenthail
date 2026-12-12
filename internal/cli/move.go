package cli

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

const moveUsage = `usage: agenthail move <target> --to <host> [--root <account>] [--wait <duration>] [--stop-terminal] [--json]
       agenthail move <target> --root <account> [--wait <duration>] [--stop-terminal] [--json]
       agenthail move list [--unfinished] [--json]
       agenthail move cancel <move id> [--json]

A session that is busy (a turn, a background task, an open question) is not
moved now: the move waits, recorded in the daemon, and runs once the session
is idle. --wait sets how long it may wait (default 24h).`

func (a *App) cmdMove(args []string) (moveErr error) {
	if hasFlag(args, "--help") {
		fmt.Println(moveUsage)
		return nil
	}
	jsonOut := hasFlag(args, "--json")
	positional := stripFlags(args)
	if len(positional) >= 1 && positional[0] == "list" {
		return a.cmdMoveList(args)
	}
	if len(positional) >= 1 && positional[0] == "cancel" {
		return a.cmdMoveCancel(args, positional[1:])
	}
	answered := false
	defer func() {
		if moveErr != nil && jsonOut && !answered {
			_ = emit(map[string]any{"ok": false, "error": moveErr.Error()})
		}
	}()
	host, root := flagVal(args, "--to"), flagVal(args, "--root")
	if len(positional) != 1 || host == "" && root == "" {
		return errors.New(moveUsage)
	}
	wait := time.Duration(0)
	if value := flagVal(args, "--wait"); value != "" {
		parsed, err := time.ParseDuration(value)
		if err != nil || parsed < 0 {
			return fmt.Errorf("--wait must be a duration such as 5m")
		}
		wait = parsed
	}
	timeout, err := commandTimeout(args, 30*time.Minute)
	if err != nil {
		return err
	}
	ctx, cancel, err := a.deadlineContext(timeout)
	if err != nil {
		return err
	}
	defer cancel()
	session, _, remote, err := a.resolveAnyTarget(ctx, positional[0])
	if err != nil {
		return err
	}
	if remote != nil {
		return fmt.Errorf("%s runs on another host; run agenthail move there", positional[0])
	}
	if err := a.controlScope(ctx, session, nil); err != nil {
		return err
	}
	api, err := a.daemonAPI()
	if err != nil {
		return err
	}
	data, status, err := api.call(ctx, http.MethodPost, "/api/v1/session-moves", nil, map[string]any{"sessionId": session.ID, "host": host, "root": root, "stopTerminal": hasFlag(args, "--stop-terminal"), "waitSeconds": int(wait / time.Second)}, nil)
	if err != nil && len(data) == 0 {
		var answer struct {
			Error string `json:"error"`
		}
		if json.Unmarshal([]byte(err.Error()), &answer) == nil && answer.Error != "" {
			return errors.New(answer.Error)
		}
		return err
	}
	if jsonOut {
		answered = true
		_, writeErr := os.Stdout.Write(append(data, '\n'))
		var accepted struct {
			Pending bool `json:"pending"`
		}
		_ = json.Unmarshal(data, &accepted)
		if status != http.StatusOK && !accepted.Pending {
			return errMoveNotDone
		}
		return writeErr
	}
	var answer struct {
		OK      bool   `json:"ok"`
		Pending bool   `json:"pending"`
		Busy    string `json:"busy"`
		Unknown bool   `json:"unknown"`
		Error   string `json:"error"`
		Move    struct {
			ID string `json:"id"`
		} `json:"move"`
		Result struct {
			Move struct {
				ID string `json:"id"`
			} `json:"move"`
			Host struct {
				Name string `json:"name"`
			} `json:"host"`
			Stopped                      string                  `json:"stopped"`
			Alias                        string                  `json:"alias"`
			Root                         string                  `json:"root"`
			MCPServersWithoutCredentials []string                `json:"mcpServersWithoutCredentials"`
			DroppedRelays                []registry.DroppedRelay `json:"droppedRelays"`
		} `json:"result"`
	}
	if err := json.Unmarshal(data, &answer); err != nil {
		return err
	}
	label := session.ID
	if session.Name != "" {
		label = session.Name + " (" + session.ID + ")"
	}
	switch {
	case answer.OK && answer.Pending:
		where := "account " + root
		if host != "" {
			where = host
			if root != "" {
				where += " (account " + root + ")"
			}
		}
		fmt.Printf("%s is busy (%s), so it moves to %s once it is idle; agenthail move list shows the waiting move, agenthail move cancel %s drops it, and agenthail history %s says if it did not happen\n", label, answer.Busy, where, answer.Move.ID, session.ID)
		return nil
	case answer.OK:
		if answer.Result.Stopped != "" {
			fmt.Printf("stopped the %s that held %s\n", answer.Result.Stopped, label)
		}
		switch {
		case host == "":
			fmt.Printf("moved %s to account %s; it now runs under it here\n", label, answer.Result.Root)
		case answer.Result.Root != "":
			fmt.Printf("moved %s to account %s on %s; it now runs there as %s::%s\n", label, answer.Result.Root, answer.Result.Host.Name, answer.Result.Host.Name, session.ID)
		default:
			fmt.Printf("moved %s to %s; it now runs there as %s::%s\n", label, answer.Result.Host.Name, answer.Result.Host.Name, session.ID)
		}
		if servers := answer.Result.MCPServersWithoutCredentials; len(servers) > 0 {
			fmt.Printf("MCP servers carried without their env and headers, to add again on %s: %s\n", answer.Result.Host.Name, strings.Join(servers, ", "))
		}
		for _, dropped := range answer.Result.DroppedRelays {
			fmt.Println(dropped.Reason())
		}
		return nil
	case answer.Unknown:
		return fmt.Errorf("%s; no host writes to %s until it settles; see agenthail move list", answer.Error, label)
	case strings.TrimSpace(answer.Error) != "":
		return errors.New(answer.Error)
	}
	return errMoveNotDone
}

var errMoveNotDone = errors.New("the move did not finish")

func (a *App) cmdMoveCancel(args, positional []string) error {
	if len(positional) != 1 {
		return errors.New(moveUsage)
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
	api, err := a.daemonAPI()
	if err != nil {
		return err
	}
	var cancelled struct {
		Move struct {
			ID           string `json:"id"`
			Conversation string `json:"conversation"`
		} `json:"move"`
	}
	data, _, err := api.call(ctx, http.MethodDelete, "/api/v1/session-moves", url.Values{"id": {positional[0]}}, nil, nil)
	if err != nil {
		return err
	}
	if err := json.Unmarshal(data, &cancelled); err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(map[string]any{"ok": true, "move": cancelled.Move})
	}
	fmt.Printf("cancelled move %s; %s stays where it is\n", cancelled.Move.ID, cancelled.Move.Conversation)
	return nil
}

func (a *App) cmdMoveList(args []string) error {
	timeout, err := commandTimeout(args, a.DefaultTimeout)
	if err != nil {
		return err
	}
	ctx, cancel, err := a.deadlineContext(timeout)
	if err != nil {
		return err
	}
	defer cancel()
	api, err := a.daemonAPI()
	if err != nil {
		return err
	}
	query := url.Values{}
	if hasFlag(args, "--unfinished") {
		query.Set("unfinished", "1")
	}
	var listed struct {
		Moves []struct {
			ID           string    `json:"id"`
			Conversation string    `json:"conversation"`
			PeerHost     string    `json:"peerHost"`
			PeerHostName string    `json:"peerHostName"`
			Root         string    `json:"root"`
			Role         string    `json:"role"`
			State        string    `json:"state"`
			Detail       string    `json:"detail"`
			Deadline     time.Time `json:"deadline"`
			UpdatedAt    time.Time `json:"updatedAt"`
		} `json:"moves"`
	}
	if err := api.getJSON(ctx, "/api/v1/session-moves", query, &listed); err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(listed)
	}
	if len(listed.Moves) == 0 {
		fmt.Println("no moves")
		return nil
	}
	for _, move := range listed.Moves {
		direction := "to"
		if move.Role == "in" {
			direction = "from"
		}
		peer := move.PeerHostName
		if peer == "" {
			peer = move.PeerHost
		}
		if move.Root != "" {
			peer += " (account " + move.Root + ")"
		}
		line := fmt.Sprintf("%s  %s %s %s  %s  %s", move.UpdatedAt.Local().Format("2006-01-02 15:04"), move.Conversation, direction, peer, move.State, move.ID)
		if move.Detail != "" {
			line += "  " + move.Detail
		}
		if !move.Deadline.IsZero() {
			line += ", until " + move.Deadline.Local().Format("2006-01-02 15:04")
		}
		fmt.Println(line)
	}
	return nil
}
