package agenttools

import "fmt"

type Line struct {
	Use  string
	Line string
}

// Access is how a session reaches Agenthail's tools. A session on the
// server Agenthail gave it ends its turns with EndTurn; one whose own config
// starts the relay is driven by the person, and is not asked to.
type Access int

const (
	NoTools Access = iota
	OwnTools
	GivenTools
)

type CardInput struct {
	ReportTo string
	Project  string
	Tools    Access
}

type cardLine struct {
	use  string
	cli  string
	mcp  string
	when func(CardInput) bool
	arg  func(CardInput) string
}

var cardLines = []cardLine{
	{
		use:  "report a result or a blocker",
		cli:  `agenthail send %s "<result>"`,
		mcp:  `agenthail_send {"target":"%s","message":"<result>"}`,
		when: func(in CardInput) bool { return in.ReportTo != "" },
		arg:  func(in CardInput) string { return in.ReportTo },
	},
	{use: "end every turn, then write your reply", mcp: EndTurn + ` {"headline":"<what changed for the person, under 80 characters>"}`, when: func(in CardInput) bool { return in.Tools == GivenTools }},
	{use: "hold until later: end with nothing, or sleep until a time", mcp: EndTurn + ` {"headline":"<where it stands>","until":{"kind":"time","after":"<minutes>"}}`, when: func(in CardInput) bool { return in.Tools == GivenTools }},
	{use: "hold until later: end with nothing, or be woken at a time", cli: `agenthail wakeup me --in <duration> "<why>"`, mcp: `agenthail_wakeup {"target":"me","after":"<minutes>","message":"<why>"}`, when: func(in CardInput) bool { return in.Tools != GivenTools }},
	{use: "put a decision to the person or your lead", cli: `agenthail ask "<title>" --option <label> --option <label>`, mcp: Ask + ` {"title":"<one line>","questions":[{"question":"<question>","options":[{"label":"<label>"}]}]}`},
	{use: "message another session", cli: `agenthail send <@alias|session-id> "<message>"`, mcp: `agenthail_send {"target":"<@alias|session-id>","message":"<message>"}`},
	{use: "find sessions and their aliases", cli: "agenthail list --json", mcp: "agenthail_sessions"},
	{use: "read a session's latest output", cli: "agenthail last <@alias|session-id>", mcp: `agenthail_read {"sessionId":"<@alias|session-id>"}`},
	{
		use:  "tell every session in this project",
		cli:  `agenthail channel send '#%s' "<message>"`,
		mcp:  `agenthail_channel_send {"channel":"#%s","message":"<message>"}`,
		when: func(in CardInput) bool { return in.Project != "" },
		arg:  func(in CardInput) string { return in.Project },
	},
	{use: "find the project's next work item", cli: "agenthail ledger ready", mcp: `agenthail_ledger_read {"view":"ready"}`, when: inProject},
	{use: "claim it, log to it as you go, submit it when done", cli: "agenthail ledger start|log|review <item>", mcp: `agenthail_ledger_write {"op":"work","request":{"action":"claim|log|submit","itemId":"<item>"}}`, when: inProject},
	{use: "file anything broken outside your task at once and tell your lead; out of scope is no reason to drop it", cli: `agenthail ledger add "<what's broken>" --found-in <your item>`, mcp: `agenthail_ledger_write {"op":"work","request":{"action":"add","text":"<what's broken>","fields":{"from":"<your item>"}}}`, when: inProject},
	{use: "start servers, compose and long builds; use $PORT; they stop when your work settles", cli: "agenthail run -- <cmd>", mcp: "agenthail run -- <cmd>"},
	{use: "start a helper session", cli: `agenthail thread create <claude|codex> "<task>" --alias <name>`, mcp: `agenthail_create {"surface":"claude|codex","cwd":"<folder>","message":"<task>","alias":"<name>","task":true}`},
	{use: "wait for a helper's result", mcp: `agenthail_wait {"tasks":["<taskId>"]}`},
	{use: "check who you are now", cli: "agenthail whoami --json", mcp: "agenthail_whoami"},
}

func inProject(in CardInput) bool { return in.Project != "" }

func CardLines(in CardInput) []Line {
	var out []Line
	for _, line := range cardLines {
		if line.when != nil && !line.when(in) {
			continue
		}
		form := line.cli
		if in.Tools != NoTools {
			form = line.mcp
		}
		if form == "" {
			continue
		}
		if line.arg != nil {
			form = fmt.Sprintf(form, line.arg(in))
		}
		out = append(out, Line{Use: line.use, Line: form})
	}
	return out
}

func Name(mcp bool, tool, cli string) string {
	if mcp {
		return tool
	}
	return cli
}
