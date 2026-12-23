---
name: agenthail-operations
description: "Operate AgentHail across Claude, Codex, and Notion: discover sessions, create Claude, Codex and Notion threads, send and observe work, manage queues, aliases, channels, relay subscriptions, daemon notifications, and the dashboard."
---

# AgentHail Operations

AgentHail connects to agents that already exist on the local Mac or Linux machine. Its CLI owns
target resolution, surface capability checks, durable delivery, and ambiguity
errors. Do not build a second target picker or choose between ambiguous matches.

## Install And Verify

```bash
agenthail version --json
agenthail update --check
agenthail doctor --json
agenthail list --json
```

The primary install is the signed `Agenthail-*-arm64.pkg` from the GitHub
release. It includes its own Python and Node runtimes, installs the launchd
daemon and native Mac app, enables the authenticated loopback dashboard, and
does not require Homebrew or developer tools.
Homebrew remains an alternative with `brew install zm2231/tap/agenthail`
followed by `brew services start agenthail`.

Update a package or Homebrew installation with `agenthail update`. Use
`agenthail update --check` to check a package installation without changing it.
`agenthail upgrade` is an alias. Source checkouts update with `git pull` and
`./install.sh`.

On Linux (amd64 or arm64) the release ships `agenthail-<tag>-linux-<arch>.tar.gz`
with a `.sha256`. Unpack it to `~/.local/share/agenthail`, link
`~/.local/bin/agenthail` to the binary, then run `agenthail daemon install`.
`agenthail update` replaces that directory in place, restarts the daemon and
rolls back when the restarted daemon does not answer on its API: it allows up
to a minute for the daemon to start and then a minute from its start to answer. If that daemon already moved the registry to a newer schema, it puts
back the registry copy from before as well, or, while that daemon is still
running, keeps the update and reports it as unverified.

For a source checkout:

```bash
./install.sh
agenthail daemon install
agenthail doctor --json
```

AgentHail targets macOS and runs headless on Linux. Native Claude messages use local sockets and require
the daemon. Claude Remote Control and Notion read cookies from the system default browser's
last used profile unless pinned with `agenthail signin use <notion|claude> <profile>`;
`auto` returns to the default and `none` turns a consumer's sign-in off. Claude Remote Control
uses, per session, the profile signed into claude.ai as its config root's account, trying that
choice first; `agenthail signin list` shows what each consumer and each Claude account resolves
to and any problem with its fix. Codex
Desktop uses AgentHail's loopback Desktop bridge (`agenthail launch codex`).
Without Desktop, AgentHail uses Codex's app-server daemon and starts it when a
conversation needs it. Codex 0.151 and older can only start that daemon from the
standalone runtime; `doctor --json` reports a typed runtime `problem` plus
non-failing `notes` with the exact install step
(`curl -fsSL https://chatgpt.com/codex/install.sh | sh`). Never run that
installer on the user's behalf. Relevant overrides are
`AGENTHAIL_PYTHON`, `AGENTHAIL_CLAUDE_BIN`,
`AGENTHAIL_CODEX_REMOTE_DEBUGGING_PORT`, `AGENTHAIL_CLAUDE_SOCKET_DIR`,
`AGENTHAIL_NOTION_SPACE`, and
`AGENTHAIL_NOTION_USER`. Never print browser cookies, dashboard tokens, or
credentials.

On macOS, agents AgentHail runs use the privacy grants of Agenthail Daemon.
When desktop automation (agent-hands) fails with a permission or
`bootstrapTimedOut` error, run `agenthail permissions` (or read `permissions` in
`doctor --json`): it lists Accessibility, Screen Recording and Automation per
target as granted or missing, with the System Settings pane for each. Granting
is the person's decision: tell them, and only run `agenthail permissions
request` when they ask, since it puts macOS prompts on their screen.

AgentHail reads these overrides from the environment of each CLI or daemon
process and stores shared session, alias, queue, relay, and delivery state in
`~/.agenthail/registry.db`. A launchd or systemd service does not inherit
variables that exist only in an interactive shell. `daemon install` records the
installing shell's `PATH`, `CODEX_HOME`, `CLAUDE_CONFIG_DIR` and `AGENTHAIL_*`
overrides in the service; rerun it after changing them. Claude Code state is
read from `CLAUDE_CONFIG_DIR` when it is set, otherwise `~/.claude`, plus every
root listed as `claudeConfigDirs` in `~/.agenthail/config.json`. `doctor` shows
each root. A conversation present in two roots is refused rather than guessed.
`agenthail roots [--json]` shows the login each root currently holds, the
sign-in profile signed into it and its current usage from claude.ai; a root is
a config folder, not an account, and `/login` moves every session of the root,
running ones included, to the new login. `thread create claude
--root <name|dir>` starts the session in that root. Without `--root` a session
you create from an agent session starts in your own root; one the person
creates starts in their default root, else the primary. Usage never chooses a
root and sessions never move on their own. The create output's `account` names
the root and why. `agenthail roots default` shows the person's default and
`roots default <root>|none` changes it on this host. `list --wide` shows the
config folder each Claude session lives in. `agenthail usage [--json]` shows
every account's limits and resets on this host and its paired hosts, with the
sessions working on each.
A `send --reply` that fails with "out of usage" means the session
hit its limit; wait for the reset it names rather than resending.

`thread adopt <target>` takes a terminal or background Claude conversation
into the Agenthail host. A busy session is refused (or waited on with
`--wait`); a terminal is stopped only with `--stop-terminal`.

`agenthail claude settings compact [--json]` shows each root's compaction
settings as its `settings.json` holds them: `autoCompactWindow`, each
`modelSettings.<model>.autoCompactWindow`, `autoCompactEnabled` and
`idleCompaction`, plus `CLAUDE_CODE_AUTO_COMPACT_WINDOW`, `DISABLE_AUTO_COMPACT`
or `DISABLE_COMPACT` when set in this environment, since they take precedence.
`agenthail claude settings compact [--root <root>] [--model <model>]
<tokens|auto|unset> [--enabled on|off] [--idle on|off]` edits only those keys
in that root's file (the primary root by default). Tokens run from 100000 to
1000000; `auto` is Claude's window for the model; `unset` removes the key. A
running Claude does not reread the file: a change applies to sessions started
after it. A hosted session's `contextUsage.autoCompact` is what the running
Claude reports (`source: "runtime"`), the value actually in effect.
`--agenthail-idle on|off` and `--agenthail-idle-min <tokens>` set Agenthail's
own idle compaction for the root, kept in `~/.agenthail/config.json`: about 50
minutes after a Claude session's last request, while its one-hour prompt cache
is still warm, the daemon queues a `/compact` for a session with at least that
many context tokens (200000 by default) and nothing queued or running, unless
the root's account is at a usage limit. `--agenthail-prelimit <percent|off>`
(90 by default) compacts sooner when the root nears its usage limit: once its
5-hour or weekly window, or its proxy's fill, reaches that percent, the largest
such session whose cache would expire before the reset compacts first, one at
a time. It applies to running sessions at once.
Under each root, the read also lists the latest sessions the daemon found due
but did not compact, and why (`not compacted: <session> at <tokens> tokens,
<when>: <reason>`); `--json` has them as `idleCompactionHolds`. The roots are those of the machine the command runs on; each host's settings
are changed on that host or through its daemon.

One unhealthy surface does not block the others. `doctor --json` reports each
surface's health; report an unavailable surface from there when it matters.

## From Inside An Agent Session

A session Agenthail gave tools to (`agenthail_send`, `agenthail_answer`, ...)
uses them; its card (`agenthail whoami`) shows the form to use. Run from an
agent's shell (`AGENTHAIL_SESSION_ID`, `CLAUDE_CODE_SESSION_ID` or
`CODEX_THREAD_ID` set), every CLI write has the same reach as that session's
tools: it controls only the sessions it started or, as coordinator, leads; it
sends its spawner and its project's coordinator messages, not controls; it
reaches another project's coordinator with a send to its name or `project`;
it posts only to, and writes only the ledger of, its own project; and `thread create` starts a
session no wider than itself, on its own host, with `--root` only its own Claude
root unless it is its project's coordinator. Project changes, coordinators,
relays, channels and queue items are the person's,
except what a project's coordinator may do in its own project (see Projects).
A write outside that reach is refused before anything is sent, with the rule
and how to get it done:

```text
refused (out_of_scope, rule not_spawned_or_led): That session is not in your project; reach another project through its coordinator, by sending with project.
```

The daemon checks the reach, so these writes refuse while it is stopped.
`--from` does not change it. In the person's own terminal, with none of those
variables set, nothing is limited. This keeps agents from reaching too far by
mistake; it is not a security boundary, since every session runs as the
person's user.

### Asking the person to allow a refused action

A refusal that says an action "is for the person" can be asked for. Run the
same command again with `--ask-person` and say why:

```bash
agenthail project archive widget --ask-person --reason "the release shipped and nobody works in it now"
```

The person gets a request, Allow once or Deny, on the row, in Requests and on
their phone. Nothing runs until they answer. Their answer, and what the action
returned if they allowed it, arrives as your next message. An allowed request
runs exactly the command you asked for, once; an unanswered one expires after a
day. Asking again for the same command while one is open does not ask twice.
Never tell the person to run a command themselves; ask this way instead.

The same goes for a send, steer, interrupt, archive or unarchive refused
because the session is in another project: run it again with
`--ask-person --reason "..."`,
or call `agenthail_send`, `agenthail_steer`, `agenthail_interrupt` or
`agenthail_archive` (with `restore` to unarchive) again with `askPerson: true`
and a `reason`. An allowed
message still arrives as yours. For a plain message to another project, sending
to its coordinator with `project` needs no one's permission.

## Surface Contract

| Operation | Claude | Codex | Notion |
|---|---:|---:|---:|
| Find existing sessions | yes | yes | yes |
| Send and read replies | yes | yes | yes |
| Start a new session or thread | CLI or dashboard background | CLI, TTY, or dashboard | CLI |
| Stream, interrupt, steer, compact | yes | yes | no |
| Persistent session model | yes | yes | no |
| One-message model override | no | yes | yes |
| Goal status | yes | yes | no |
| Goal set, edit, clear | host or Remote Control | yes | no |
| Goal pause, resume, token budget | no | yes | no |

Claude's control capabilities depend on its transport. Native UDS messages
cannot execute slash commands or correlate message IDs with transcript turns
for `send --reply` / `--stream`. Use `last` to inspect the transcript or native
`SendMessage` for an explicit reply. A socket message to a busy session is not
a steer, but it does not wait for the turn to end either: Claude queues it and
the model reads it with the result of the tool call that is running (observed
with Claude Code 2.1.316). Compact, model, interrupt, steer and the `control`
commands (context, usage, status, effort, rename) require a Remote Control
attachment. A session the Claude host runs has no Remote Control: it takes
interrupt, steer, compact, model and permission-mode changes through the host,
and has no `control` commands.

An agent's words never become a Claude session's own turn; only the person,
Agenthail and the CLI run outside any session (under its label) write one.
An agent's `steer` to a Claude session with a socket is sent over the socket, and the
receipt says so: "Sent to @x's Claude socket, not steered". Any other busy
session takes an agent's message as the person's busy-delivery setting says,
whichever agent sends it: steered into its running turn under `steer`, under
the agent's name. A Claude session without a socket
takes no agent message until it has one: the message waits in the queue, and
is never posted as a Remote Control turn.
A receipt with `evidence: "transport_accepted"` only proves socket acceptance;
receiver policy can still hold or deny the message. Do not claim model delivery
from it. A message Claude holds becomes a delivery problem with status `held`,
and an agent sender gets one `[agenthail delivery held ...]` notice naming the
cause. Resending does not help: Claude passes it on only from a sender that runs
in the same permission mode as the target. Report the immediate send status and target as returned: Sent, Queued,
or Submitted. Submitted is a neutral durable intent, not model completion.
Continue the task without adding receipt/read-state hedges or investigation
chores. Agenthail reports proven delivery problems separately; never resend
automatically.

The daemon registers the busiest and most recently active Codex/Notion agents
(up to 112) as individual Claude `ListAgents` peers, refreshing every 30
seconds. Other senders register on first send to Claude. A send never fails
because the peer pool is full: it displaces the least recently used peer
outside that set, or else the lowest ranked registered peer. `--from` must resolve to a session
or alias; otherwise identity is resolved in this order: `AGENTHAIL_SESSION_ID`,
`CLAUDE_CODE_SESSION_ID`, then `CODEX_THREAD_ID`, read when the command runs.
Agents Agenthail starts never inherit these from their launcher. Without identity, an
operator peer receives replies into history. Inbound messages to read-only/offline agents
are denied rather than silently queued. Peer histories include received
messages, rejection reasons, and asynchronous Claude receipts.

Claude model changes use the session's `/model` flow and require confirmation.
Notion supports one-message model overrides. Do not attempt streaming, steering,
interruption, compaction, persistent model changes, or goals on Notion.

Codex sessions have separate read and write boundaries:

| Codex conversation | Read | Send |
|---|:---:|:---:|
| Created by AgentHail, `agenthail codex` or another non-Desktop client | yes | yes, through Codex's daemon |
| Created in Codex Desktop, Desktop bridge reachable | yes | yes, through Desktop |
| Created in Codex Desktop, Desktop closed | yes | no |
| Loaded by a plain `codex` terminal that is still running | yes | no (writer conflict) |

Let AgentHail report read-only sessions. Do not claim a send succeeded when the
target has no writable transport.

## Find And Resolve Targets

`list` needs the daemon and shows its current scope by default: open Claude
sessions, busy or loaded Codex sessions active within the configured recent
window (five hours by default), and busy or recently active Notion threads.
`--recent` adds anything active in the last 24 hours, `--running` keeps
working sessions, `--all` lists every session family that is not archived, and
`--archived` lists the archived ones. Each row's `display.label` and
`display.detail` are the daemon's status text; render them as given. Use `--all` only when the user asks for history or a
target is older or missing from the current view. `--project <name|id>` keeps
one project's sessions; `agenthail project list` names the projects.

```bash
agenthail list --json
agenthail list --all --json
agenthail list --all --project agenthail --json
```

`doctor` is a health probe. Its per-surface session counts are full discovery
inventory counts, not current, active, or recent totals. Never use those counts
in a session summary. Session lists and counts must come from `list` output
after applying the current-view policy above. A surface discovery error means
that surface is unavailable for this call; report it and continue with sessions
from healthy surfaces. Do not describe an unavailable Notion surface as active
or configured.

Targets accept `@alias`, PID, session-ID prefix, cwd/name fragment, a
qualified `surface:target` value, or `host::target` for a paired host. A cwd/name fragment resolves to a family's
root session, never to one of its subagents. Address a Codex subagent by its
ID or as `@<parent>/<nickname>` (for example `@lead/Ada/Euclid` for a nested
one). `@lead/<nickname>` starts from your project's coordinator, on whichever
host runs it. Claude subagents are read-only and cannot be targeted. If AgentHail
reports ambiguity, show the candidates and ask for one qualification. Never
select heuristically.

Commands that deliver, `send`, `steer`, `queue`, the destination of
`relay add` and `channel add`, never take a cwd/name fragment. They take an
alias, a session ID or unique ID prefix, a Claude conversation ID or PID,
`surface:` with one of those, or `@<parent>/<nickname>`. A fragment is
refused and the error lists the sessions it matched with their IDs and
aliases. To deliver to a session someone named in words, find it with
`agenthail list --json`, then address it by its `@alias` or ID.

```bash
agenthail identify claude:<session-id> researcher
agenthail identify codex:<session-id> builder
agenthail identify notion:<thread-uuid> notes
agenthail identify list
agenthail identify rm notes
```

Each session has one current alias. Naming the same session again replaces its previous alias.

## Start New Sessions And Threads

Create a writable Codex thread non-interactively:

```bash
agenthail thread create codex "Implement the verified fix" --alias builder --json
agenthail thread create codex --message - --cwd /path/to/project --model gpt-5.6-sol --approval on-request --json < task.md
```

The working directory defaults to the caller's current directory. The command
creates and registers the thread, starts its first turn, and returns the session
and delivery result. Keep the returned thread ID or alias. Valid approval modes
are `untrusted`, `on-request`, and `never`. Use `--timeout` to bound the complete
operation.

Agenthail records the calling session as the new session's creator (or the
person, when there is no calling session); `--from` names it explicitly, and a
caller variable naming a session of another Agenthail is refused as for `send`.
`agenthail whoami --json` returns the calling session's card: alias, project,
coordinator (`lead`, with `self` for the coordinator itself), `startedBy`,
`reportTo` and `ask` (the question tool, whether Agenthail can answer it, and
whether a paired phone or a browser is notified). `agenthail help agent` renders it as a
brief. Read it instead of guessing who you report to; send results to
`reportTo`.

Create a Notion thread non-interactively:

```bash
agenthail send notion:new "Start a research thread" --reply --json
agenthail send notion:new:<name> "Draft the launch notes" --reply --json
```

Creation must happen immediately and cannot be queued. The receipt contains the
real persisted thread UUID. `notion:new:<name>` also stores `<name>` as a durable
AgentHail alias. Keep the UUID or alias for replies and future sends. Notion
chooses the visible title from the first message.

Create a Codex thread with `agenthail thread create codex`; it runs on Codex
Desktop when its bridge is reachable and on Codex's app-server daemon
otherwise, so it works on machines without Desktop. Start an interactive
terminal thread with `agenthail codex` in a human TTY. It uses the caller's
current directory unless `--cd` is provided. `agenthail launch codex` starts
Desktop with a writable bridge but does not itself create a thread.

Create Claude sessions with `agenthail thread create claude "task" --alias worker --json`.
The session runs in Agenthail's Claude host, which needs the daemon running. It
has no Remote Control. A tool its permission mode does not allow, and every
question it asks, waits for an answer: `agenthail requests <target>` lists them
and `agenthail answer <target> allow|always|deny|never|stop|"answer"` answers the oldest; `never` and `stop` only where the request offers them.
A question that asks for a secret takes no answer on the command line: run
`agenthail answer <target>` and type it at the hidden prompt, or pipe it in.
An MCP server's request for input (kind `input`) is answered with
`agenthail answer <target> allow --answers '{"field":value}'`, `allow` alone
for a link the person opened, or `deny`.
Agenthail tells the project's lead when a session is blocked, or the session
that started it when no lead hears it, and the person has that session answer.
If your Agenthail card says you answer them, do it yourself every time without
asking the person whether you may: read the request with
`agenthail requests <target> --json`, allow what fits the session's task, and
deny what is unsafe with the safe form in the reason. Judge the real effect,
not how the prompt sounds; Claude's rm guard can fire even in bypass mode, and a
session deleting its own temporary or build files is routine. Go to the person
only when the effect is hard to undo or reaches outside the task (publishing,
deleting others' data, credentials, spending, raising privileges), or you
can't judge it. Otherwise leave another session's requests to whoever hears
them.
A Claude CLI in a terminal shows its prompts the same way once
`agenthail hooks install` has added the PermissionRequest hook; the daemon
holds the prompt, so `requests` and `answer` need it running. The same command
adds SessionStart and UserPromptSubmit hooks that give each Claude session its
`agenthail help agent` brief at start and a line when it changes.
`agenthail permission-mode <target> <mode>` changes the mode while it runs.
A Claude session ID is the conversation ID (the transcript name). The process,
messaging socket and Remote Control session are attachments; Remote Control is
never the identity. `/branch` and `/clear` create a new session without an alias
(a branch shows `forkedFrom`); the alias, queue and routes stay on the original.
After `/branch`, `agenthail whoami` names the branch. Move an alias only with
`agenthail identify <target> <name>`.

Use `thread status`, `logs`, `stop` or `resume` with the alias; a host
session's `logs` is its Claude process's stderr while it is open, and
`agenthail last` reads the conversation. Preserve unknown launch outcomes;
inspect `agenthail list` before retrying.
Send to a Claude session whose process has ended (a stopped or finished
background job, or a closed terminal session) like any other session: the send
resumes it in the Claude host by its session ID and delivers the message once.
This holds for every sender, voice delegation included. Do not run `thread resume` first. The alias and session ID keep working
afterwards. If another process still holds the conversation but cannot take
messages yet, the send is queued and goes out once it can, or once that process
exits and the session is resumed. An `unknown` or `submitted` outcome means the
resume or the delivery may have happened; inspect the session before sending
again. `thread resume` remains for waking a session without a message; it
returns once the session can take messages, and a session Claude refuses to
start returns Claude's output.

`thread settings <target>` (or `agenthail_session_settings` with no setting)
shows the model, effort, permission and Claude config root a session runs
with, and where each was read from, without waking it.

Codex supports `thread fork <target>` and `thread queue <target> <list|add|update|delete|reorder|start>`.
Native queue adds require `--client-id <stable-id>`; reuse it only for retries
of the same submission. Native queue commands do not enter the Agenthail outbox.
`send` and `thread create codex` accept `--service-tier` and
`--output-schema <file>`; preserve them on retries. Effort and mode are session
settings: `thread create codex` takes `--effort` and `--mode plan|default` for
the first turn, and `send` refuses them. Change them later with the
`turn-setting` action.
See [session operations](../../docs/maintainers/session-operations.md) for the
complete flags, API shapes, lifecycle limits and verification boundary.

## Send, Read, And Control

```bash
agenthail send @builder "Implement the confirmed fix." --reply --json --timeout 5m
agenthail send @builder "Implement the confirmed fix." --json
agenthail send @builder "Walk through the issue." --stream --timeout 2m
agenthail send @builder - --reply --json < prompt.txt

agenthail reply @builder --json
agenthail reply @builder --json --max-bytes 4000
agenthail last @builder 5 --full --json
agenthail stream @builder --timeout 10s
agenthail steer @builder "Prioritize the failing test."
agenthail interrupt @builder
agenthail compact @builder
agenthail model @builder
agenthail model @builder <model-name> --json
agenthail permission-mode @builder acceptEdits
agenthail requests @builder --json
agenthail answer @builder deny --reason "Not this file."
agenthail control @builder context --json
agenthail control @builder effort medium
agenthail goal @builder --json
agenthail goal @builder set "Ship the verified fix."
agenthail goal @builder pause
agenthail goal @builder resume
agenthail goal @builder budget 50000
agenthail goal @builder budget clear
agenthail goal @builder clear
```

Goals: Codex takes every goal subcommand. A Claude session takes `set`, `edit`
and `clear`, which run Claude's `/goal` once the session is idle and are
confirmed by Claude's answer; it has no `pause`, `resume` or `budget`, and a
session reached only through its peer socket cannot set a goal.

Codex model: a conversation Codex already has open keeps its model until its
next turn, so `model @builder <name>` records the choice and the next turn
Agenthail sends carries it. `--json` then reports `model` (what it runs now)
and `pendingModel`; `model @builder` and the session row show `pendingModel`
until that turn starts. A turn started from Codex Desktop's composer, or from
its own queue with `thread queue <target> start`, runs on the model Desktop
shows. If the conversation moved to a third model meanwhile, the choice is
dropped and the send result's `notice` says so.

Claude controls over Remote Control report request-linked evidence. `model` and
`interrupt` wait for Claude's `control_response` to their own request id;
`interrupt` also waits for the active turn to end. A steer is only
`transport_accepted`, with the posted message id: Claude has not confirmed it
reached the turn. `control <target> context|usage|status|effort|rename` runs one
allowlisted Claude command and returns its output joined to the request. An
accepted control whose effect was not observed reports `unknown` with its request
id; check the session before retrying. Arbitrary slash commands are not exposed.

`compact` is a typed control, never a queued message. Claude sessions with a Remote Control attachment compact through the authenticated Claude bridge immediately; native socket-only Claude peers report compact as unsupported. Codex uses its native compact operation.

Messages a person types in the dashboard or the Mac/iPhone app carry `"author": "person"` and reach a Claude session with a Remote Control attachment as that person's own user turn, as do composer steers. A `send` action without `author`, and every CLI, relay, channel, voice or agent send to Claude, stays a native peer message whenever the session has a native socket. A bridge-only session takes the person's and Agenthail's messages through Remote Control; any other message waits in the queue until the session has a socket. Do not set `author: person` on a message an agent wrote.

`send` queues a busy target by default: it waits for the turn, or under the
busy-delivery setting `steer` it steers the turn when the target takes steers
and the sender may steer it. `--no-queue` requires immediate delivery and never
queues: under the `steer` setting it steers as above, and otherwise a busy target
refuses it, nothing is sent, and the error names the next step,
`agenthail queue <target> "msg"` to deliver when the turn ends or
`agenthail steer <target> "msg"` to reach the turn now. `steer` on an idle
target has no turn to reach and says to run `agenthail send <target> "msg"`. The
person, a command run outside any agent session, Agenthail itself, the target's
lead and the session that started it may steer; another agent's steer goes as a
send would, and its receipt says so. A target waiting on an answer holds a send, queue or steer until it is
answered (`agenthail requests <target>`); the receipt names who answers it: you,
the person, or the lead or spawner that holds the wait. A Claude session with a socket on this
computer is the exception: a send (with or without `--no-queue`) and a steer the
sender may send go over its socket now, busy or not, taken at its next tool call
or as a new turn, and the receipt says it was not steered; a send also goes
while it waits on an answer, a steer is held then, and `queue` still waits for the
turn. When the daemon is not running, a `send`, `queue` or `steer` that queued
its message warns, and the message waits; run `agenthail daemon start`. A
message delivered now needs no daemon and gets no warning. Another host's sessions are reached through this
computer's daemon, which must be running, and refuse `--no-queue`. A read-only
target is refused with its reason before anything is queued. A `submitted` or
`unknown` outcome may have arrived, and the output says so: read
`agenthail last <target>` before sending again. `--reply` waits for one new completed reply only when delivery is
immediate. A queued `--reply` returns the durable queue receipt. `--stream`
watches live deltas and cannot be combined with `--reply` or `--json`.

`--max-bytes N` caps `reply` text, and each `last` prompt and reply, at N bytes
without splitting a character. A cut field says so: JSON adds `truncated` and
`textBytes` to `reply`, and `userTruncated`/`userBytes` or
`assistantTruncated`/`assistantBytes` to an exchange, with the original size;
text output ends it with `[truncated: shown of total bytes]`. It cannot be
combined with `--report`.

Each exchange in `last --json` and `last --report`, and the reply in
`reply --json` and `reply --report`, carries `turn`, what the provider recorded
about that turn:

```json
{"v":1,"state":"completed","model":"claude-opus-5-5","durationMs":4200,"usage":{"inputTokens":250,"cachedInputTokens":140,"cacheWriteTokens":5,"outputTokens":50,"reasoningTokens":10},"contextTokens":180,"compactions":[{"trigger":"threshold","preTokens":1103,"postTokens":200}]}
```

`state` is `completed`, `interrupted`, `failed`, `running` or `unknown`.
`inputTokens` includes the cached and cache-written input, and `outputTokens`
includes the reasoning output. `contextTokens` is how full the context was when
the turn ended. `compactions` lists, oldest first, each compaction since the
previous turn ended, so one Claude ran while the session sat idle, or a
`/compact` between turns, shows on the turn after it. `trigger` is `threshold`
(the context reached the autocompact window), `idle` (Claude or Agenthail
compacted an idle session), `manual`, or `unknown`;
Codex does not record why it compacted, so its compactions are `unknown`. No
`compactions` field, and none listed in `unavailable`, means there were none. `unavailable` lists each field the provider did
not record for that turn, such as `["model","durationMs","usage"]`; a listed
field is absent, never zero. Codex rollouts record every field for a finished
turn, except the duration of an aborted one and reasoning tokens Codex did not
count. A Codex turn read from the app server without its rollout has only its
state. Claude transcripts record every field, with `usage.reasoningTokens` only
when Claude wrote thinking-token counts. Notion records none, so its state is `unknown`.
Tokens are not cost: they cover the agent's own model requests, not subagents.

Use `--model` only for a one-message Codex or Notion override. Use `--from` when
the receiving agent needs a human-readable sender label. Long content should go
through stdin.

## Coordinator

Each project may have a coordinator, the agent the person sends the project's
work to, on this machine or a paired host. Report to your project's coordinator
with `agenthail send @lead "..."`; `agenthail coordinator --json` shows its host,
name and current session. A send to a busy coordinator reaches a Claude
coordinator over its socket, and a Codex coordinator's running turn when the
person's busy-delivery setting is `steer` (else it waits for the turn to end).
It resumes the coordinator when ended, and
starts a new conversation from its saved instructions when the conversation is
gone. Do not set or clear the coordinator unless the person asks.

When you dispatch work to another agent, ask it to end its final message with a
completion report (below). When you finish work someone dispatched to you, end
your final message, and your report to `@lead`, with one.

## Work In The Ledger

A project's work items live in its ledger (docs/ledger.md), not in another
tracker. Before you start on something, find it there; when you finish, say
so there.

```bash
agenthail ledger ready                      # the next items nobody holds, ranked
agenthail ledger search <words>...          # find an item by its words, or by its old td id
agenthail ledger work <item>                # everything about one item: fields, clause, timeline, log
agenthail ledger start <item>               # claim it; waits for what it depends on
agenthail ledger log <item> "..." --type decision|blocker|result|progress
agenthail ledger review <item>              # submit it for review once its work has merged or shipped
agenthail ledger add "<text>" --found-in <item>   # record work you found while doing another item
```

With Agenthail's tools, the same calls are `agenthail_ledger_read`
(`{"view":"ready"}`, `{"view":"item","id":"<item>"}`) and
`agenthail_ledger_write` (`{"op":"work","request":{"action":"claim|log|submit","itemId":"<item>"}}`;
a log also takes `text` and `logType`). Claim before you work, so two
sessions do not pick up the same item. Log as you go: each decision and why,
blockers, the PR when you open it, test and review results, and what is left.
The next session on the item reads only its log. A linked PR is logged to
one item: the one you name with `agenthail pr link <pr> --item <item>` (or
`item` on `agenthail_pr`), else your only item in progress, else none. When
you hold more than one item in progress, link each PR with its item, or its
merge is recorded nowhere. Submit only claimed work;
the reviewer, usually your coordinator, moves it to done. Work that will not
be done is closed with a reason (`agenthail ledger close <item> --reason
"obsolete: ..."`), and work that must wait is parked with why.

### Features

Work is grouped by feature from the start, not left as a flat list. A
coordinator opens a feature for each goal before handing out work: an item
of type feature whose text is a plain one-line goal the person would
recognise ("Search finds notes by any word"). Work for it goes under it.

```bash
agenthail ledger add "<plain one-line goal>" --type feature [--clause <clause>]
agenthail ledger add "<step>" --parent <feature>     # a step of the feature, on its clause
agenthail ledger tree                                # what sits under what
agenthail ledger edit <item>... --parent <feature>   # regroup existing items
```

Work you find while on an item under a feature lands under that feature and
stays found work. When you add an item with no parent, or the tenth under a
parent that is not a feature, the readback says where it could go.

A feature is submitted once each item under it is finished and in review,
and approving it approves those items with it; an item still being worked
holds the feature back. For work the person asked for, the feature's own
brief and live check stand for its items, so its `checked` describes a live
check of the feature as the person would use it, not a list of the items'
tests. Send back one item at a time.

## Projects

```bash
agenthail project list [--all] [--json]
agenthail project add <path> [--name <title>]
agenthail project rename <name|id|path> <new name>
agenthail project link <joined> <into>
agenthail project unlink <name|id|path>
agenthail project remove|archive|unarchive <name|id|path>
agenthail project mcp <name|id|path> on|off
```

A project's coordinator may, in its own project: rename it, link another
project or folder into it, unlink a project linked into it, and add a folder
on this host that is in no project yet. It may also add and remove relays
whose two ends are its project's sessions, and cancel queued messages whose
target and sender are. Everything else here is the person's: linking a
project into another, removing, archiving or unarchiving one, turning its
tools off, choosing coordinators, and channels. Any
other agent is refused all of it. When refused, ask the person with
`--ask-person` (above).

## Completion Report

End the final message of a finished piece of work with exactly one completion
report: a fenced block whose info string is `agenthail-report`, holding one line
of JSON, with nothing after the closing fence.

````markdown
Fixed the export retry and pushed the branch.

```agenthail-report
{"v":1,"status":"done","stop":"complete","commits":["0d825e4d"],"paths":["internal/export/retry.go"],"next":"Deploy the export service"}
```
````

| Key | Required | Value |
| --- | --- | --- |
| `v` | yes | `1` |
| `status` | yes | `done`, `partial`, `blocked` or `failed` |
| `stop` | yes | Why you stopped: `complete`, `needsInput`, `needsApproval` or `gaveUp` |
| `reason` | unless `status` is `done` | What is missing or went wrong, at most 280 characters |
| `commits` | no | Commit ids you made, oldest first, at most 20 |
| `paths` | no | Files you changed or produced, relative to the repository, at most 50 |
| `next` | no | The one action the reader should take, at most 280 characters |

`stop` is `complete` exactly when `status` is `done`. A `blocked` report stops
with `needsInput` or `needsApproval`, a `failed` one with `gaveUp`, and a
`partial` one with any of those three. `blocked` means you need something named
in `reason` before you can go on.
The report is your own account and stays separate from what Agenthail observes
about the session: its goal (`agenthail goal <target> --json`, where `blocked`
means the goal was judged impossible), usage limits and turn errors. Do not
restate those in the report; a report that disagrees with them, such as `done`
while the goal is still active, is worth a reader's attention.

The JSON line is at most 2048 bytes; when the paths do not fit, list the ones that matter most. Leave out a key you have nothing for rather
than writing an empty value. Readers ignore keys they do not know; a change that
breaks this shape uses a new `v`. A report anywhere but the end of the final
message is quoted text, not a report.

The report is your claim, not evidence. A reader checks `commits` and `paths`
before acting on them. Read it with `--report`, which checks every rule above:

```bash
agenthail reply @builder --report
agenthail last @builder 5 --report
```

`reply --report` prints the report as JSON and exits non-zero, naming the broken
rule, when the latest reply has no valid report. `last --report` lists each
exchange's `report` or `reportError` and fails only when the newest exchange
has none, because earlier ones are often questions without a report. Neither
prints the reply text.

An Agenthail without `--report` can find the same report with jq, which does
not check the rules. It allows the same whitespace as the relay filters below;
keep them in step if either changes:

```bash
agenthail last @builder 1 --json \
  | jq -e '.exchanges[-1].assistant | capture("(?:\\A|\n)`{3}agenthail-report\n[ \t\r]*(?<r>\\{[^\n]*\\})[ \t\r]*\n`{3}[ \t\r\n]*\\z").r | fromjson'
```

To relay a completion only when it carries a report, filter the relay on the
report. These forward any report to `@lead`, a `done` report to `@reviewer`,
and a report that needs a person (`blocked`, `failed` or `partial`) to
`@triage`; add only the ones you want, since each relay delivers on its own:

```bash
agenthail relay add @builder @lead '(?:\A|\n)`{3}agenthail-report\n[ \t\r]*\{[^\n]*\}[ \t\r]*\n`{3}[ \t\r\n]*\z'
agenthail relay add @builder @reviewer '(?:\A|\n)`{3}agenthail-report\n[ \t\r]*\{[^\n]*"status"[ \t\r]*:[ \t\r]*"done"[^\n]*\}[ \t\r]*\n`{3}[ \t\r\n]*\z'
agenthail relay add @builder @triage '(?:\A|\n)`{3}agenthail-report\n[ \t\r]*\{[^\n]*"status"[ \t\r]*:[ \t\r]*"(?:blocked|failed|partial)"[^\n]*\}[ \t\r]*\n`{3}[ \t\r\n]*\z'
```

A relay filter runs against the completed reply: for Claude, the turn's text
blocks joined by newlines; for Codex, the final answer. Each filter above
matches only a report that ends that reply, the same place `--report` reads.
A report quoted mid-reply, wrapped in a longer fence that closes after it such
as the four-backtick example above, indented, or followed by any text does not
match. The status filters find `"status"` anywhere on the report's line: an
escaped `\"status\":\"done\"` inside a string value does not match, but a
nested object with its own `"status"` key does. The filter does not check the
other rules, so the receiver reads the report with
`agenthail reply @builder --report` before acting on it; `--report` is the exact
parser, and the filters are only a screen. A filter on bare text,
such as `'agenthail-report'` or `'"status":"done"'`, also fires on replies that
only mention or quote a report.

## Follow, Subscribe, And Notify

AgentHail has four distinct completion behaviors:

1. `send --reply` waits for one completed turn.
2. `stream` or `send --stream` watches one live Claude or Codex turn.
3. A relay durably subscribes to successful completions. Choose `--when turn_finished` (default) for each matching turn, or `--when goal_completed` for the latest pending result after an explicit completed goal and finished final turn. Goal handoffs require source goal support. A handoff to a closed Claude Code target resumes it. Active routes remain until removed; queued messages wait until the target can take them.
4. Daemon notifications alert the human through the AgentHail Mac app on
   macOS, the optional iPhone app when paired, and any browser that turned on
   notifications in the dashboard. A Linux host has no desktop notifications;
   only a paired iPhone and such browsers are alerted.

Persistent agent-to-agent subscription:

```bash
agenthail relay add @researcher @builder
agenthail relay add @researcher @builder 'FAIL|NO-SHIP|root cause'
agenthail relay add @researcher @builder 'READY' --once
agenthail relay add @researcher @builder --when goal_completed
agenthail relay list [--json]
agenthail relay pause <id>
agenthail relay resume <id>
agenthail relay edit <id> [--to <target>] [--pattern <regex>] [--once|--persistent] [--when turn_finished|goal_completed]
agenthail relay rm <id>
```

`relay pause` stops new handoffs; ones already queued still arrive. `relay
resume` skips what the source said while paused and prints how many replies it
skipped. `relay edit` changes a relay in place, keeping its id and history.

The first target is the completion source. The second receives each matching
completed reply. The optional filter is a regular expression. Relays reject
self-routes and cycles, remember queued completion IDs across restarts, and
require the daemon. `relay list` derives per-route firing evidence from that
enqueue ledger, reporting each rule's fire count and last-fired timestamp in
both text and `--json` output. `--once` deactivates the rule after its first
matching completion while retaining that firing evidence. A relay that cannot be
delivered is reported as a delivery problem to the human; the source
agent is not sent a failure notice, because its reply to that notice would be
relayed again.

Human completion notifications:

```bash
agenthail daemon notify on
agenthail daemon notify status
agenthail daemon notify test
agenthail daemon notify settings
agenthail daemon notify off
```

`daemon notify` drives macOS desktop notifications only; on Linux it reports
them as unsupported. Mac notifications require System Settings authorization.
iPhone notifications, from a macOS or Linux host,
require pairing the phone from Operations and allowing notifications on iOS.
Browser notifications are turned on per browser in the dashboard's Settings, at
a localhost or `agenthail dashboard remote` address; they need no Mac or phone.
They are not agent-to-agent relays. When a host session waits on an approval or
a single question, its notification offers buttons that answer it, and a
**Reply** that answers in the person's words or denies with a reason; the human
presses them, never an agent.

There is no generic CLI callback that subscribes an arbitrary Photon, Slack, or
webhook conversation to future queued completions. Do not promise automatic
delivery back to the current messaging conversation unless the host application
implements that callback itself.

When a user says "subscribe," determine whether they mean a one-turn reply, a
live stream, a persistent relay to another agent, or a human notification.

## Durable Queue And History

```bash
agenthail queue @builder "Then add focused tests."
agenthail queue list --json
agenthail queue list --all --json
agenthail queue list --target @builder --json
agenthail queue list --mine --json
agenthail queue list --cwd /workspace/agenthail --json
agenthail queue rm <id>
agenthail queue clear @builder
agenthail history --json
agenthail history @builder 25 --json
```

The daemon delivers queued work when a target becomes idle. Queue delivery is
ordered per session. Known pre-dispatch failures retry with bounded backoff.
Repeated failures become dead letters. Uncertain external effects remain in
audit history and are never automatically resent. Proven problems are reported
by the daemon. Pending messages never expire; they leave the queue only when
delivered, canceled, or failed. Each pending row reports `heldBy` (`waiting`,
`busy`, `offline`, `unknown`, `refused`, `retrying`, `notLoaded`,
`hostUnreachable` (a send a paired host has not received), `behind` an earlier
message) and its age in text output. Text output shows each row's status, with
its delivery evidence beside it when they differ: `delivered (remote queued)`
is a send a paired host accepted into its own queue. `refused` means the target
refused to start, for example Claude failing to resume the conversation; the
row's last error says why, and the sender receives one
`[agenthail delivery held ...]` notice. It needs a person, not a resend. A
target whose turn is waiting on its user (a Claude question, plan approval,
permission prompt or dialog open in its terminal, a Codex approval or
input request) carries `waitingOn` and lists as `wait`; messages to it,
including steers, are queued until the user answers. Do not interrupt it to get
a message through. `waitingOn.answerable` is true when Agenthail holds the
prompt and `agenthail answer` reaches it. Otherwise it is answered where the
session runs; a hosted or background Claude session's prompt that nothing
shows is cleared by `agenthail thread stop` then `thread resume`. A Claude
session whose last turn a usage limit refused carries `usageLimit` with its
`resetsAt` until the limit resets or a new turn starts. A Claude session between turns whose background tasks
(a background shell, an async agent, a Monitor) still run carries
`backgroundTasks` with `running: true` and lists as `bg`: its work is not done,
and Claude starts a turn of its own when a task reports. Ambient tasks, such as
file watchers, are listed with `ambient: true` but do not count. Finished items appear in history and remain available through
`queue list --all`. `--target` filters by destination, `--mine` includes
messages sent by or addressed to the caller session, `--project` keeps targets
in one project, and `--cwd` keeps targets in the project that holds that
folder, including sessions in its worktrees.

## Channels

```bash
agenthail channel create launch
agenthail channel add launch @researcher
agenthail channel add launch @builder
agenthail channel list [--json]
agenthail channel send launch "The release is ready for review." --from @builder [--json]
agenthail channel rm launch @researcher
agenthail channel rm launch --all
```

A channel send reaches every member except the sender, each as its own send. This is real output after `agenthail channel create crew`:

```text
$ agenthail channel add crew @scout
added @scout to #crew
$ agenthail channel add crew @coder
added @coder to #crew
$ agenthail channel add crew @analyst
added @analyst to #crew
$ agenthail channel add crew @reviewer
added @reviewer to #crew
$ agenthail channel add crew vps::@builder
added vps::@builder to #crew
$ agenthail channel send crew "standup at 10"
  [QUEUE] vps::@builder: held for its host
  [SUBMIT] @analyst: Submitted to s-analyst.
  [QUEUE] @coder: Queued for s-coder; sends when current turn ends.
  [FAIL] @reviewer: Codex session is read only: Codex Desktop created it, or Codex recorded no creator, and the Desktop bridge is unavailable; run 'agenthail launch codex'
  [ OK ] @scout: Sent to s-scout.
#crew: 1 sent, 2 queued, 1 submitted, 1 failed
error: #crew had 1 failed delivery(s)
```

Each outcome means:

- **`[ OK ]`:** an idle member got the message now.
- **`[QUEUE]`:** a busy member gets the message when its turn ends.
- **`[QUEUE] … held for its host`:** a member on a paired host is always queued here, and the daemon passes the message on.
- **`[SUBMIT]`:** the message may already be there; read `agenthail last <member>` before resending.
- **`[FAIL]`:** the member was refused with its reason, for example one that became read-only after it joined. The other members still get the message.

The send goes through the daemon and is refused while the daemon is stopped. Any failure exits 1, so report the failed members and retry only those with `agenthail send`.

A project send (`#<project>`) gives each paired host that holds the project one request. That host delivers to its own conversations and coordinator by its own busy rules. A host that cannot be reached is named and the message is held for it, delivered once when it answers. From a session in another project the paired host refuses it with `rule` `different_project`; the person and the CLI reach any project.

`--json` prints one object:
- `target`
- `recipients`: one per member, each with `sessionId`, `coordinator`, `hostId`, `outcome` (`sent`, `queued`, `submitted` or `failed`) and `detail`
- `sent`, `queued`, `submitted`, `failed`: the counts
- for a project send, `hosts` (each with `id`, `name`, `state` `reached`, `held`, `unknown` or `refused`, `recipients`, `detail` and `rule`) and `unreachable`, the names of the hosts it is held for

The command still exits 1 when any member failed or a host refused. The daemon's `channel-send` action (API and MCP) returns these fields too, alongside the error in its 409 partial-failure response.

`channel list --json` gives each channel's `name` and `members`. Each member has `sessionId`, `display` and, for a member on a paired host, `hostId`.

## Paired Hosts

Another Agenthail daemon can be paired so its sessions appear here. Paired
daemons reach each other over Tailscale. Pairing needs remote access on the
other host and both daemons running; `--address` takes the other host's
Tailscale IP when `tailscale status` cannot name it.

```bash
agenthail hosts                     # this host, paired hosts, state, session counts
agenthail hosts invite              # on the other host: prints a pairing link
agenthail hosts add '<link>' --address <host-tailscale-ip>
agenthail hosts remove server
agenthail hosts name laptop
```

Address a paired host's session as `server::@builder` or `server::<id>`.
An unqualified target that matches on two hosts is an error listing each
`host::target`; show the candidates and ask which one. `send`, `steer`,
`interrupt`, `reply`, `last`, `stream` and `thread create --host server` reach
paired hosts, and `--cwd` with `--host` is a path on that host. A session on an
unreachable host stays listed as `down` with the host named. A send to it is
held by the local daemon (`queued`, held by `hostUnreachable`) and delivered
once when the host returns; it never expires. `delivery submitted` means the outcome is unknown, so do not resend. Other
commands refuse remote sessions.

## Phones

The Agenthail iPhone app pairs with a host that has remote access on
(`agenthail dashboard remote`). A pairing code works once, for five minutes.

```bash
agenthail devices pair              # draws a QR code and the link, waits until the phone pairs
agenthail devices pair --json       # prints the code's id, link and expiry, without waiting
agenthail devices                   # phones paired with this host
agenthail devices remove <device>   # by name or id; paired hosts are removed with hosts remove
```

## Daemon

```bash
agenthail daemon status
agenthail daemon start
agenthail daemon stop
agenthail daemon restart
agenthail daemon install
agenthail daemon uninstall
```

Homebrew manages its service with `brew services start|stop|restart agenthail`.
On macOS, `daemon install` creates a supervised launchd service; remove it with
`daemon uninstall`, not `daemon stop`. On Linux, `daemon install` creates the
systemd user service `agenthail.service` with `KillMode=process`, so stop,
restart and update leave the agents the daemon started running, and enables
lingering so the daemon survives logout. When logind refuses lingering without
root, install prints `linger: off` and the exact `sudo loginctl enable-linger
<user>` command; do not run sudo on the user's behalf. `daemon start|stop|restart`
drive the unit through `systemctl --user`. `doctor --json` reports Linux daemon
problems under `daemon.problems`, each with a `fix`: unreachable systemd user
manager, linger off, service not installed or inactive, Claude missing from the
daemon `PATH`, a `CODEX_HOME` or state directory that cannot run programs or
hold SQLite, and a service whose `CODEX_HOME` or `CLAUDE_CONFIG_DIR` differs
from the calling shell. Check daemon status before relying on queues, relays,
or background observation.

## Dashboard

```bash
agenthail dashboard enable
agenthail dashboard enable --no-open
agenthail dashboard disable
agenthail dashboard status
agenthail dashboard
agenthail dashboard config --codex-recent-hours 12
agenthail dashboard remote
agenthail dashboard remote status
agenthail dashboard remote off
```

Package installs enable the local dashboard on loopback behind a per-install
token. Manual and source installs use `dashboard enable`. Remote access uses a
private Tailscale Serve route. Pair the native iPhone app from Operations; the
browser-access QR is separate and contains the dashboard token. Share browser
access only when the user explicitly requests it.

## Starting And Launching Surfaces

```bash
agenthail thread create codex "Start this task" --alias builder --json
agenthail launch codex
agenthail codex
```

`thread create codex` starts a thread without a TTY, on Desktop when its bridge
is reachable and on Codex's app-server daemon otherwise. `launch codex`
opens Codex if needed and verifies its local connection. `agenthail codex` starts
an interactive writable terminal session and requires a human TTY.
Claude sessions start in the Claude host with `thread create claude`, which
needs the daemon running; Claude authentication must already be configured. Notion requires a signed-in browser.

## Verification Boundary

Non-mutating checks:

```bash
agenthail version --json
agenthail update --check
agenthail doctor --json
agenthail list --json
agenthail daemon status
agenthail queue list --json
agenthail history 10 --json
agenthail identify list
agenthail channel list
agenthail relay list --json
agenthail dashboard status
```

Status commands may exit nonzero for stopped, disabled, unavailable, or partly
unhealthy states. Preserve and interpret their output instead of hiding it.
Sending, queueing, steering, interruption, compaction, model or goal changes,
aliases, channels, relays, notification changes, dashboard changes, and daemon
lifecycle operations mutate local state or active sessions. Run them only when
the user's request calls for them, then verify the resulting status or receipt.

Relay completion capture and per-route consumption use durable SQLite cursors.
Check `pendingCount`, `eventCursor`, and `lastError` in `relay list --json` when a handoff waits.
Capture/enqueue failures retain retry state. Delivery failure records a human-visible
problem without sending a failure notice into the relay source. Do not equate a queued
receipt with destination consumption. See `docs/maintainers/durable-relays.md` for recovery.
