package agenttools

type Tool struct {
	Name        string
	Description string
	// Every byte of an always-loaded tool is in every turn's context.
	AlwaysLoad bool
	// Subagents marks a tool a Claude subagent may call inside its session:
	// it reads, or works on this host, without acting as the session toward
	// another session or the person. A subagent's call carries its session's
	// credential, so any other tool would act in that session's name.
	Subagents bool
	// ExtensionOnly tools are never listed to, nor callable by, a session.
	ExtensionOnly bool
}

const (
	EndTurn = "agenthail_end_turn"
	Ask     = "agenthail_ask"
)

var Tools = []Tool{
	{Name: "agenthail_whoami", Subagents: true, Description: "Your session, alias, project, host, coordinator role, capabilities, ceiling and credential expiry."},
	{Name: "agenthail_sessions", Subagents: true, Description: "Sessions you may read: your own, the ones you spawned, and your project's. Paged; pass nextCursor back as cursor. A session that appears while you page shows up when you list again from the start."},
	{Name: "agenthail_capabilities", Subagents: true, Description: "What you may do: capabilities, ceiling, which sessions you can read, which surfaces you may start, and the output limits."},
	{Name: "agenthail_requests", Subagents: true, Description: "The sessions you can read that are waiting on a prompt or question and the asks routed to you, or one session's open requests with its asks routed to you, in one call (prompts clipped to fit; pass requestId for one request's longer prompt). If truncated is true, total says how many there are."},
	{Name: "agenthail_ledger_read", Subagents: true, Description: "An intent ledger, your project's or one your role reaches: the board, or one list (goals, asks, decisions, questions, work, ready, backlog, triage), paged."},
	{Name: "agenthail_read", Subagents: true, Description: "A session's latest items, older pages through before, newer items through since, or a clipped item's full text through bodyRef. Results are capped at 16 KiB. An agent identity calling with no sessionId gets its unread inbox, oldest first; passing back its ack marks those read."},
	{Name: "agenthail_projects", Subagents: true, Description: "The projects on this host and its paired hosts, with their coordinators. A project marked conflict has coordinators on two hosts and cannot be reached until one is chosen."},
	{Name: "agenthail_channel_send", Description: "Post a message to a channel or project, delivered to its members as from you."},
	{Name: "agenthail_coordinator", Description: "Set or clear a project's coordinator."},
	{Name: "agenthail_brief", Description: "Ask a project's lead to catch the person up on everything since the person last wrote to it or its project."},
	{Name: "agenthail_archive", Description: "Archive, or restore, a session you spawned or, as coordinator, lead. Archiving stops its run."},
	{Name: "agenthail_history", Subagents: true, Description: "Delivery history, or the queue of instructions waiting to be delivered, newest first and paged."},
	{Name: "agenthail_ledger_write", Description: "Record in an intent ledger, your project's or one your role reaches: attach, clause, question or work, with the fields the CLI's ledger commands take. Recorded as your session."},
	{Name: "agenthail_create", AlwaysLoad: true, Description: "Start a Claude or Codex session with a first message, here or on a paired computer. It is bounded by your own ceiling: no higher permission mode and no folder outside yours. The person sets how deep sessions nest and how many you run at once."},
	{Name: EndTurn, AlwaysLoad: true, Description: "Call this when the turn's work is done, then write your reply to the person as your final message, with no tool calls after it. headline is what the person reads in their list and notifications without having followed your work: what changed for them in plain words, then at most what it waits on, in 80 characters; a longer one is cut. Not 'PR #1180 passed review r3, gate running' but 'The duplicate session fix is ready; waiting on tests'. No ids, PR or round numbers, commit hashes, or review, gate and push steps. Name the work the way the person asked for it. A status update or a question already asked is not waitingOn; a decision goes in agenthail_ask. Waiting on an event, not someone (a PR merging, a release, a task, another session's turn)? Give until, not waitingOn. To hold, end with nothing, or until {kind: time}; never until your lead's or spawner's turn: their messages already wake you."},
	{Name: Ask, AlwaysLoad: true, Description: "Put a decision to the person, or to your lead or spawner when an agent started you: they see it in Needs you and answer from any device, and the answer arrives as your next message. Raise it before you end your turn; don't also ask in your reply."},
	{Name: "agenthail_report", Description: "If your spawner started you as a task, tell it you are done or failed, and the result it should read. The first report settles the task; you can keep working."},
	{Name: "agenthail_result", AlwaysLoad: true, Subagents: true, Description: "A task's state and result, by taskId or child target, for its parent or anyone who can read the child. Long text is clipped to fit."},
	{Name: "agenthail_wait", AlwaysLoad: true, Subagents: true, Description: "Wait until a task settles, its child asks for something, or its goal stops, and say which. Default 600 seconds, at most 3600; a Claude session Agenthail doesn't host waits at most 45, so call again with the cursor. If it times out, the tasks you started are still running, and you get one notice when each settles, so you can end your turn instead of waiting again. An agent identity calling with tasks [] waits for a message in its inbox; cursor takes a read's ack to mark those read."},
	{Name: "agenthail_send", AlwaysLoad: true, Description: "Send a message to a session (target) or to a project's coordinator (project). It arrives as yours, never as the person's. It may go to any session in your project, up to your spawner, or by project to any project's coordinator."},
	{Name: "agenthail_view", Description: "Show the person a page in this conversation: a chart, diagram, table or mockup as HTML, drawn where this call sits; they can pin it as a tab. No page background or outer card; color with the CSS variables --ah-text, --ah-muted, --ah-accent, --ah-card, --ah-line and --ah-chart-1 to --ah-chart-6. For live data the page calls agenthail.read(tool, args) with your read tools, or agenthail.source(extension, name) for a source an extension shares with views. It keeps its own state with agenthail.setState(json) and agenthail.state, and agenthail.followUp(text) puts a prompt in the person's composer. Showing a name again replaces it."},
	{Name: "agenthail_pr", AlwaysLoad: true, Description: "Link, unlink, watch or unwatch a session's pull request. gh pr create links its own. Holding several items in progress, link with item so the PR is logged to its own."},
	{Name: "agenthail_run", Description: "Start a dev server, compose project or long build in your folder, or stop or list yours. It gets a free port in PORT and AGENTHAIL_PORT_<NAME>, logs to a file, and stops when your work settles (until settled) or this turn completes (until turn). In a shell, agenthail run -- <cmd> does the same and --wait follows a build to its exit code."},
	{Name: "agenthail_wakeup", Description: "Wake a session at a time: yourself (target me) or one you may message, with an optional message. It is kept by Agenthail, survives restarts and wakes a session whose process exited, so use it instead of a sleep or a background timer. list shows your pending wakeups; cancel takes one's id."},
	{Name: "agenthail_steer", Description: "Steer the running turn of a session you spawned or, as coordinator, lead."},
	{Name: "agenthail_interrupt", Description: "Interrupt the running turn of a session you spawned or, as coordinator, lead."},
	{Name: "agenthail_goal", Description: "Set, edit, clear, pause or resume the goal of a Codex session you spawned or, as coordinator, lead, or change its token budget."},
	{Name: "agenthail_answer", Description: "Answer an open request routed to you, by its id: allow or deny a permission prompt, question or MCP input; give an agent's ask answers or a message; or decision escalate to pass it up. Recorded as answered by you."},
	{Name: "agenthail_session_settings", Description: "Read a session's effective settings, or change the model, permission mode or effort of a session you spawned or, as coordinator, lead, or compact its context. A permission mode cannot exceed the session's ceiling."},
	{Name: "agenthail_alias", Description: "Name a session you spawned or, as coordinator, lead, so it can be reached as @name."},
	{Name: "agenthail_limit_release", Description: "Let every session a usage limit stopped on a root behind the named Claude account proxy continue now, as when an account there has room again. Needs control.all."},
	{Name: "agenthail_claude_pool", ExtensionOnly: true, Description: "Read the Claude pool, or turn it on or off for every paired host's Claude sessions from their next start. Needs control.all."},
	{Name: "agenthail_queue", Description: "Retry or cancel a queued instruction, or clear a session's pending ones."},
	{Name: "agenthail_relay", Description: "Add, remove or list relays that pass one session's replies to another."},
	{Name: "agenthail_channel", Description: "Create, delete, rename or list channels, and add or remove their members."},
	{Name: "agenthail_simulator", Subagents: true, Description: "Drive an iOS simulator on a Mac: acquire the iPhone or iPad, install a .app from your outDir, launch or uninstall it, describe the screen, tap, type, press keys, swipe, screenshot, push, set a location, read logs, then release it. Only for iOS app work. acquire says how."},
	{Name: "agenthail_browser", Subagents: true, Description: "A headless browser on your host with your own cookies: open a tab, snapshot its accessibility tree with element refs, read its text and links, scroll, dismiss overlays, screenshot it, and act, wait, answer dialogs, resize, list or close. Use it only when the request asks for browser work or names a page, never to check your own edit unasked. servers lists this user's listening ports, yours first, and the session that started each; localhost reaches them. open says how to drive it."},
}

func Lookup(name string) (Tool, bool) {
	for _, tool := range Tools {
		if tool.Name == name {
			return tool, true
		}
	}
	return Tool{}, false
}

func ForSubagents(name string) bool {
	for _, tool := range Tools {
		if tool.Name == name {
			return tool.Subagents
		}
	}
	return false
}
