package cli

import (
	"context"
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/ledger"
)

const ledgerWorkUsage = `usage: agenthail ledger work [list] [--state <s,...>] [--type <t,...>] [--priority <P0,...>] [--label <l>]... [--assignee <session>|--mine]
                             [--clause <id>] [--found] [--sort id|priority|created|updated] [--limit <n>] [--all]
       agenthail ledger work search <words>... [the same filters]
       agenthail ledger work <item_id>
       agenthail ledger work <critical-path|ready|next>
       agenthail ledger work tree [<item_id>] [--all]
       agenthail ledger work add "<text>" [--clause <clause_id> | --found-in <item|clause>] [--parent <item_id>] [--type task|bug|feature|ui-change|research|model-run] [--priority P0-P3]
                                          [--description "..."] [--acceptance "..."] [--label <label>]...
       (work create and work new are short for work add)
       agenthail ledger work edit <item_id>... [--text "..."] [--type ...] [--priority ...] [--description "..."] [--acceptance "..."] [--label ...] [--unlabel ...]
                                          [--parent <item_id> | --no-parent]   (or work update)
       agenthail ledger work link <item_id> <clause_id> [--reason "..."]   (--reason moves an item off the clause it hangs off)
       agenthail ledger work comment <item_id> "<text>"
       agenthail ledger work log <item_id> "<text>" [--type progress|blocker|decision|hypothesis|tried|result|verify]
       agenthail ledger work verify <item_id> "<what you are checking>"   (a verify log: building is over, the work is being checked)
       agenthail ledger work <claim|block|unblock|release|reopen|restore> <item_id> [--reason "..."]
       agenthail ledger work scope <item_id> [--section "<name>=<text>"]... [--assumption "<claim> => <check>"]... [--kill "<claim> => <check>"]... [--drop <A1>]... [--as-lead]
                                          (what a feature, ui-change, bug, research or model-run item needs before it is submitted or a decision rests on it;
                                           its show lists what is still missing)
       agenthail ledger work procedure --type <type> [--section <name>]... --as-lead   (sections every item of that type in this project also needs; none clears them)
       agenthail ledger work submit <item_id> [--changed "..." --see "..." --checked "..."]
       agenthail ledger work brief <item_id> --changed "<what changed for the person>" --see "<how they see it>" --checked "<what was checked live, and how>" [--as-lead]
       agenthail ledger work close <item_id> --reason "done: <what finished it>|duplicate|wontfix|obsolete ..."
       agenthail ledger work delete <item_id> [--reason "..."]
       agenthail ledger work approve <item_id>... [--utterance <the person's words> | --as-lead] [--submit <n> | --submit <item_id>=<n>...]
                                          (one utterance approves the items named with it; the lead approves asked work for the person with --as-lead;
                                           --submit names the submit you read, the item's submit count, and is refused once the item has moved on)
       agenthail ledger work reject <item_id> --reason "..." [--utterance <the person's words> | --as-lead] [--submit <n>]
       agenthail ledger work review-pass <item_id> --reason "<what the person decides>"   (the project's lead hands the person only what it can't do)
       agenthail ledger work takeover <item_id> --then release|submit|done --reason "..." [--utterance <the person's words> [--force]]
       agenthail ledger work dep <item_id> --on <item_id> [--remove]
       agenthail ledger work handoff <item_id> [--done "..."] [--remaining "..."] [--decisions "..."] [--uncertain "..."]
       agenthail ledger work park <item_id>... (--usage claude[:<root>]|codex | --later "<why>" | --person "<question>" [--ask <id>]
                                               | --idea --utterance <ref> [--goal "..."] [--plan "..."] [--first-test "..."])
                                               [--why "..."] [--until <YYYY-MM-DD|7d|2w>] [--for-session <id>] [--done "..."] [--remaining "..."]
       agenthail ledger work unpark <item_id>...`

var workActionAliases = map[string]ledger.WorkAction{"create": ledger.WorkAdd, "new": ledger.WorkAdd, "update": ledger.WorkEdit,
	"start": ledger.WorkClaim, "review": ledger.WorkSubmit}

func (a *App) ledgerWork(store *ledger.Store, args []string) error {
	w, err := parseLedgerWrite(args)
	if err != nil {
		return err
	}
	if len(w.positional) >= 2 && w.positional[1] == "list" {
		w.positional = slices.Delete(w.positional, 1, 2)
	}
	if len(w.positional) == 3 && w.positional[1] == "show" {
		return a.ledgerWorkShow(store, w, w.positional[2])
	}
	if len(w.positional) < 2 {
		return a.ledgerWorkList(store, w, nil)
	}
	if w.positional[1] == "search" {
		if len(w.positional) < 3 {
			return fmt.Errorf("usage: agenthail ledger search <words>... [filters]\n%s", ledgerWorkUsage)
		}
		return a.ledgerWorkList(store, w, w.positional[2:])
	}
	if w.positional[1] == "tree" {
		return a.ledgerWorkTree(store, w)
	}
	switch view := w.positional[1]; view {
	case "critical-path", "ready", "next":
		if len(w.positional) != 2 {
			return fmt.Errorf("%s takes no arguments\n%s", view, ledgerWorkUsage)
		}
		if view == "critical-path" {
			return a.ledgerCriticalPath(store, w)
		}
		return a.ledgerWorkReady(store, w, view == "next")
	}
	action := ledger.WorkAction(w.positional[1])
	if alias, ok := workActionAliases[w.positional[1]]; ok {
		action = alias
	}
	verify := w.positional[1] == ledger.LogVerify
	if verify {
		action = ledger.WorkLog
	}
	if len(w.positional) == 2 && !workActions[action] {
		return a.ledgerWorkShow(store, w, w.positional[1])
	}
	req := ledger.WorkRequest{Action: action, Reason: w.value("--reason"), DependsOn: w.value("--on"), UtteranceID: w.value("--utterance"), LogType: w.value("--type"),
		Handoff: ledger.Handoff{Done: w.values["--done"], Remaining: w.values["--remaining"], Decisions: w.values["--decisions"], Uncertain: w.values["--uncertain"]}}
	if verify {
		req.LogType = ledger.LogVerify
	}
	req.AsLead = w.bools["--as-lead"]
	if changed, see, checked := w.value("--changed"), w.value("--see"), w.value("--checked"); changed != "" || see != "" || checked != "" {
		if action != ledger.WorkSubmit && action != ledger.WorkBrief {
			return fmt.Errorf("--changed, --see and --checked write a brief, with submit or brief\n%s", ledgerWorkUsage)
		}
		req.Brief = &ledger.Brief{Changed: changed, See: see, Checked: checked}
	}
	if action == ledger.WorkScope {
		if req.Scope, err = scopeWrite(w); err != nil {
			return err
		}
	}
	if action == ledger.WorkTakeover {
		req.Takeover = &ledger.Takeover{Then: w.value("--then"), Force: w.bools["--force"]}
	}
	if action == ledger.WorkDep && w.bools["--remove"] {
		req.Action = ledger.WorkUndep
	}
	if action == ledger.WorkPark || action == ledger.WorkUnpark {
		return a.ledgerPark(w, req)
	}
	note := action == ledger.WorkComment || action == ledger.WorkLog
	switch {
	case action == ledger.WorkAdd && len(w.positional) >= 3:
		if len(w.values["--clause"]) > 1 {
			return fmt.Errorf("a work item hangs off one clause at most\n%s", ledgerWorkUsage)
		}
		req.ClauseID, req.Text, req.LogType = w.value("--clause"), strings.Join(w.positional[2:], " "), ""
		req.Fields = ledger.WorkFields{Type: ledger.WorkType(w.value("--type")), Priority: w.value("--priority"), Description: w.value("--description"),
			Acceptance: w.value("--acceptance"), Labels: w.values["--label"], From: w.value("--found-in"), Parent: w.value("--parent")}
		req.ConfirmNew = w.bools["--confirm-new"]
	case action == ledger.WorkEdit && len(w.positional) >= 3:
		req.ItemID, req.LogType = w.positional[2], ""
		if req.Change, err = workChange(w); err != nil {
			return err
		}
		if len(w.positional) > 3 {
			req.ItemID, req.ItemIDs = "", w.positional[2:]
		}
	case action == ledger.WorkLink && len(w.positional) == 4:
		req.ItemID, req.ClauseID = w.positional[2], w.positional[3]
	case note && len(w.positional) >= 4:
		req.ItemID, req.Text = w.positional[2], strings.Join(w.positional[3:], " ")
	case action == ledger.WorkApprove && len(w.positional) > 3:
		req.ItemIDs = w.positional[2:]
	case action == ledger.WorkProcedure && len(w.positional) == 2:
		req.Fields.Type, req.Procedure, req.LogType = ledger.WorkType(w.value("--type")), w.values["--section"], ""
	case action != ledger.WorkAdd && action != ledger.WorkEdit && action != ledger.WorkLink && action != ledger.WorkProcedure && !note && len(w.positional) == 3:
		req.ItemID = w.positional[2]
	default:
		return fmt.Errorf("%s", ledgerWorkUsage)
	}
	if req.Submits, err = workSubmits(w.values["--submit"], req.ItemID); err != nil {
		return err
	}
	ctx := context.Background()
	if req.ProjectKey, req.SessionID, err = a.ledgerWriteContext(ctx, w); err != nil {
		return err
	}
	var result ledger.WorkResult
	if err := a.ledgerPost(ctx, req.ProjectKey, "/api/v1/ledger/work", req, &result); err != nil {
		return err
	}
	var checkpoint string
	if req.Action.AttachCheckpoint() {
		checkpoint = a.ledgerCheckpoint(ctx, req.SessionID)
	}
	if w.bools["--json"] {
		return emit(struct {
			ledger.WorkResult
			LedgerCheckpoint string `json:"ledgerCheckpoint,omitempty"`
		}{result, checkpoint})
	}
	fmt.Println(result.Readback)
	if result.Guidance != "" {
		fmt.Println(result.Guidance)
	}
	if len(result.Similar) > 0 {
		fmt.Print("Similar items already filed:\n" + ledger.FormatSimilar(result.Similar))
	}
	if checkpoint != "" {
		fmt.Println("\n" + checkpoint)
	}
	return nil
}

// workSubmits reads --submit <n> for the one item named, or --submit <item_id>=<n> for each item of a batch or under a feature.
func workSubmits(flags []string, item string) (map[string]int, error) {
	if len(flags) == 0 {
		return nil, nil
	}
	submits := map[string]int{}
	for _, flag := range flags {
		id, number, named := strings.Cut(flag, "=")
		if !named {
			id, number = item, flag
		}
		n, err := strconv.Atoi(strings.TrimSpace(number))
		if err != nil || n < 1 || strings.TrimSpace(id) == "" {
			return nil, fmt.Errorf("--submit takes the submit you read: <n> for one item, <item_id>=<n> for each of several\n%s", ledgerWorkUsage)
		}
		submits[strings.TrimSpace(id)] = n
	}
	return submits, nil
}

func workChange(w ledgerWriteArgs) (ledger.WorkChange, error) {
	set := func(flag string) *string {
		if v, ok := w.values[flag]; ok && len(v) > 0 {
			return &v[0]
		}
		return nil
	}
	change := ledger.WorkChange{Text: set("--text"), Priority: set("--priority"), Description: set("--description"), Acceptance: set("--acceptance"),
		AddLabels: w.values["--label"], RemoveLabels: w.values["--unlabel"]}
	if t := set("--type"); t != nil {
		typ := ledger.WorkType(*t)
		change.Type = &typ
	}
	change.Parent = set("--parent")
	if w.bools["--no-parent"] {
		if change.Parent != nil {
			return change, fmt.Errorf("give --parent or --no-parent, not both")
		}
		none := ""
		change.Parent = &none
	}
	return change, nil
}

func (a *App) workBoard(store *ledger.Store, w ledgerWriteArgs) (*ledger.Board, error) {
	key, err := a.ledgerKey(w.value("--project"))
	if err != nil {
		return nil, err
	}
	return store.Board(key)
}

func (a *App) ledgerWorkList(store *ledger.Store, w ledgerWriteArgs, terms []string) error {
	board, err := a.workBoard(store, w)
	if err != nil {
		return err
	}
	q, err := a.workQuery(w, terms)
	if err != nil {
		return err
	}
	items, err := board.QueryWork(q)
	if err != nil {
		return err
	}
	if w.bools["--json"] {
		return emit(items)
	}
	if len(items) == 0 {
		fmt.Println("no work items")
		return nil
	}
	for _, item := range items {
		fmt.Println(workLine(item))
	}
	return nil
}

func (a *App) workQuery(w ledgerWriteArgs, terms []string) (ledger.WorkQuery, error) {
	q := ledger.WorkQuery{Terms: terms, All: w.bools["--all"] || len(terms) > 0, Labels: w.values["--label"], Assignee: w.value("--assignee"),
		Clause: w.value("--clause"), Found: w.bools["--found"], Parent: w.value("--parent"), Sort: w.value("--sort")}
	for _, s := range commaList(w.value("--state")) {
		q.States = append(q.States, ledger.WorkState(s))
	}
	for _, t := range commaList(w.value("--type")) {
		q.Types = append(q.Types, ledger.WorkType(t))
	}
	q.Priorities = commaList(w.value("--priority"))
	if limit := w.value("--limit"); limit != "" {
		n, err := strconv.Atoi(limit)
		if err != nil {
			return q, fmt.Errorf("--limit is a number of items, got %q", limit)
		}
		q.Limit = n
	}
	if w.bools["--mine"] {
		mine, err := a.callerID(context.Background(), w.value("--from"))
		if err != nil {
			return q, err
		}
		q.Assignee = mine
	}
	return q, nil
}

func commaList(v string) []string {
	var out []string
	for _, part := range strings.Split(v, ",") {
		if part = strings.TrimSpace(part); part != "" {
			out = append(out, part)
		}
	}
	return out
}

func (a *App) ledgerCriticalPath(store *ledger.Store, w ledgerWriteArgs) error {
	board, err := a.workBoard(store, w)
	if err != nil {
		return err
	}
	path := board.CriticalPath()
	if w.bools["--json"] {
		return emit(path)
	}
	if len(path) == 0 {
		fmt.Println("no unfinished work items")
		return nil
	}
	for i, item := range path {
		fmt.Printf("%d. %s\n", i+1, workLine(item))
	}
	return nil
}

var workActions = map[ledger.WorkAction]bool{
	ledger.WorkAdd: true, ledger.WorkClaim: true, ledger.WorkBlock: true, ledger.WorkUnblock: true, ledger.WorkSubmit: true,
	ledger.WorkApprove: true, ledger.WorkReject: true, ledger.WorkReopen: true, ledger.WorkHandoff: true, ledger.WorkRelease: true, ledger.WorkDep: true,
	ledger.WorkComment: true, ledger.WorkLog: true, ledger.WorkEdit: true, ledger.WorkLink: true, ledger.WorkClose: true,
	ledger.WorkDelete: true, ledger.WorkRestore: true, ledger.WorkPark: true, ledger.WorkUnpark: true, ledger.WorkTakeover: true, ledger.WorkReviewPass: true, ledger.WorkBrief: true,
	ledger.WorkScope: true, ledger.WorkProcedure: true,
}

func workLine(item ledger.WorkItem) string {
	on := "on " + item.ClauseID
	if item.ClauseID == "" {
		on = "found"
		if item.From != "" {
			on += " in " + item.From
		}
	}
	line := fmt.Sprintf("%s [%s] %s %s %s: %s", item.ID, item.State, item.Priority, item.Type, on, item.Text)
	if item.Phase != "" {
		line += " phase=" + string(item.Phase)
	}
	if len(item.Labels) > 0 {
		line += " #" + strings.Join(item.Labels, " #")
	}
	if item.Assignee != "" {
		line += " assignee=" + item.Assignee
	}
	if item.State == ledger.WorkBlocked && item.Reason != "" {
		line += " blocked on: " + item.Reason
	}
	if item.Park != nil {
		line += " " + parkLine(*item.Park)
	}
	if item.Parent != "" {
		line += " child of " + item.Parent
	}
	if len(item.Children) > 0 {
		line += fmt.Sprintf(" (%d children)", len(item.Children))
	}
	if len(item.DependsOn) > 0 {
		line += " waits on " + strings.Join(item.DependsOn, ", ")
	}
	if item.Reviewer != "" {
		line += " reviewed by " + item.Reviewer
	}
	if h := item.Handoff; h != nil {
		line += fmt.Sprintf(" handoff from %s: done %q, remaining %q, decisions %q, uncertain %q", h.By, h.Done, h.Remaining, h.Decisions, h.Uncertain)
	}
	if comments, logs := workNoteCounts(item); comments+logs > 0 {
		line += fmt.Sprintf(" (%d comments, %d log entries)", comments, logs)
	}
	return line
}

func workNoteCounts(item ledger.WorkItem) (comments, logs int) {
	for _, e := range item.Timeline {
		switch e.Kind {
		case "comment":
			comments++
		case "log":
			logs++
		}
	}
	return comments, logs
}

func scopeWrite(w ledgerWriteArgs) (*ledger.ScopeWrite, error) {
	scope := &ledger.ScopeWrite{Sections: map[string]string{}, Drop: w.values["--drop"]}
	for _, s := range w.values["--section"] {
		name, text, ok := strings.Cut(s, "=")
		if !ok {
			return nil, fmt.Errorf("--section is name=text, such as --section \"prior-art=the shared selector already does this\"")
		}
		scope.Sections[strings.TrimSpace(name)] = text
	}
	for _, flag := range []string{"--assumption", "--kill"} {
		kill := flag == "--kill"
		for _, s := range w.values[flag] {
			claim, check, ok := strings.Cut(s, "=>")
			if !ok {
				return nil, fmt.Errorf("%s is \"<claim> => <the cheapest check that settles it>\"", flag)
			}
			scope.Assumptions = append(scope.Assumptions, ledger.Assumption{Claim: claim, Check: check, Kill: kill})
		}
	}
	return scope, nil
}
