package cli

import (
	"fmt"
	"strings"
)

const usageHead = `agenthail - hail an agent

Usage:
  agenthail <command> [target] [args] [options]

Session commands:
  codex [args]                  Start a writable Codex terminal session
  codex --repair-managed-runtime Restart a stale managed Codex runtime
  thread create <codex|claude|ACP agent> "msg" [--message "msg"] [--cwd <folder>] [--host <host>]
      [--alias <name>] [--name <name>] [--model <name>] [--effort <level>] [--mode plan|default]
      [--approval <untrusted|on-request|never>] [--permission-mode <mode>] [--service-tier <tier>]
      [--output-schema <file>] [--root <name|dir>] [--agent <name>] [--worktree [--branch <name>]
      [--base <ref>]] [--from <session>] [--task] [--item <work item>] [--timeout <duration>] [--json]
                                 Create a conversation; 'agenthail thread --help' says what the flags do
  thread fork <target> [--model <name>] [--last-turn <turn id>] [--alias <name>] [--from <session>]
      [--timeout <duration>] [--json]
                                 Fork a Codex conversation, through --last-turn when given
  thread <status|stop|resume|logs> <target> [--timeout <duration>] [--json]
                                 Manage a Claude session (logs: claude-bg jobs)
  thread settings <target> [--json]
                                 Show the model, effort, permission, config root and account a session runs with
  thread account <target> <account id|auto|project> [--json]
                                 Send a session through one account of its proxy, keeping its config root
  thread <archive|unarchive> <target> [--json]
                                 Stop and hide a session until it is active again
  thread <pin|unpin> <target> [--json]
                                 Keep a session listed, or stop keeping it
  thread snooze <target> (--until <time|duration> | --until-finished) [--json]
                                 Keep a session out of what needs you until then, or until its turn ends
  thread wake <target> [--json]  End a snooze
  thread adopt <target> [--wait <duration>] [--stop-terminal] [--timeout <duration>] [--json]
                                 Open a terminal Claude session in Agenthail
  thread clean <target> [--remove-ignored <path>]... [--json]
                                 Remove a session's worktree and branch when nothing in them would be lost
  thread queue <target> <list|add|update|delete|reorder|start> [message] [--id <id>] [--ids <id,id>]
      [--client-id <stable-id>] [--cursor <cursor>] [--timeout <duration>] [--json]
                                 Manage Codex native input; an add needs --client-id, reused only to retry
  pr <link|unlink|watch|unwatch> <url|number> [--repo <owner/name>] [--item <work item> [--project <name|id>]]
      [--session <target>] [--json]
                                 Link a pull request to your session, or to --session, and to a work item;
                                 gh pr create links its own
  list [--all|--archived|--recent|--running] [--project <name|id>|--cwd <path>] [--wide] [--json]
                                 List daemon catalog conversations; --recent adds the last 24h;
                                 --cwd lists the project that holds that folder
  project [list] [--all] [--json]
                                 List projects; --all adds archived ones
  project add <path> [--name <title>] [--host <host>] [--join <name|id|path>] [--json]
                                 Add a project folder, on this host or a paired one; --join adds it to a project
  project unjoin <name|id|path> [--host <host>] [--json]
                                 Take a joined folder back out of its project
  project remove <name|id|path> [--json] | project rename <name|id|path> <new name> [--json]
                                 Remove or rename a project folder
  project <archive|unarchive> <name|id|path> [--json]
                                 Hide a project and its sessions until they are active again, or show it
  project link <joined> <into> [--json] | project unlink <name|id|path> [--json]
                                 Link a project into another, or take it back out
  project mcp <name|id|path> on|off [--json]
                                 Give a project's sessions the Agenthail tools, or not
  project rules <name|id|path> [--file <md>|- | --clear] [--json]
                                 Show, set or clear the rules every session in a project is given
  project <worktree-base|worktree-prefix> <name|id|path> <value>|--clear [--json]
                                 Where a project's worktree sessions start, and their branch prefix
  project account <name|id|path> <claude|codex> <account id>|--clear [--proxy <name>] [--json]
                                 The proxy account a project's sessions start on and follow
  runs [--json]                  Read verified Claude job and subagent records
  whoami [--json]                Who the calling session is, who it reports to, how it reaches the person
  help agent                    What the calling session can do through Agenthail
  roots [--json]                 List each Claude config directory and the login it currently holds
  roots default [<root>|none] [--json]
                                 Show or set the config directory for Claude sessions you start
  usage [--json]                 Show every account's usage limits, resets and running sessions on each host
  proxies [--json]               List account proxies, their health and the accounts behind them
  proxies add <name> <url> [--key-file <path> | --key-env <name> | --keychain-service <s> --keychain-account <a> | --key-command -- <argv...>]
  proxies key <name> --key-file <path> | --key-env <name> | --keychain-service <s> --keychain-account <a> | --key-command -- <argv...>
  proxies rm <name>              Configure a proxy and where its management key is kept (never the key)
  proxies prefer <proxy> <account> on|off | proxies prefer <proxy> <account> --only [--now] [--yes] [--json]
                                 Change which accounts a proxy prefers; --only prefers one alone, --now also
                                 releases the sessions on the others; shows the plan first (--json prints it)
  claude settings compact [--root <path|name>] [--model <model>] [<tokens|auto|unset>] [--enabled on|off]
      [--idle on|off] [--agenthail-idle on|off] [--agenthail-idle-min <tokens>] [--agenthail-prelimit <percent|off>] [--json]
                                 Show or set when Claude compacts under each config root, and when Agenthail
                                 compacts an idle session before its prompt cache expires
  search codex <query> [--json]  Search older Codex conversation history on demand
  send <target> "msg"|- [--no-queue] [--reply|--stream] [--json] [--timeout <duration>] [--from <session>]
      [--model <name>] [--effort <level>] [--mode plan|default] [--service-tier <tier>] [--output-schema <file>]
                                 Send now when idle; queue when busy (use --no-queue to refuse delay);
                                 --reply waits for the reply, --stream follows the turn; the rest set the turn's options
  stream <target> [--timeout <duration>]
                                 Tail live activity
  reply <target> [--before cursor] [--json] [--max-bytes N | --report] [--timeout 30s]  Fetch last assistant reply, capped or as its completion report
  last <target> [count] [--before cursor] [--full] [--json] [--max-bytes N | --report] [--timeout 30s]  Show a bounded exchange page (or tail)
  goal <target> [set|edit|pause|resume|budget|clear] [value] [--json]
                                 Read goal usage or control its objective, status and budget
  compact <target>              Compress context (typed control; unsupported for socket-only Claude peers)
  model <target> [name] [--json] [--timeout 30s]
                                 Get or set model; Claude waits for its own control response
  permission-mode <target> [mode] [--json] [--timeout 30s]
                                 Get or set the permission mode of a session the Claude host runs
  requests <target> [--json] [--timeout 30s]
                                 List the tool approvals and questions a session waits on you for
  answer <target> [allow|always|deny|never|stop|"answer"] [--request id] [--reason text] [--answers json]
      [--json] [--timeout 30s]
                                 Answer the oldest open request, or the one --request names
  answer <worker> snooze --request turn:<id> [--minutes N | --until <kind>:<target>]
                                 Hold a worker's wait's reminders; with neither, for an hour
  signal <condition> <message> [--project name] [--json] [--timeout 30s]
                                 Wake every session of the project whose turn waits on the condition
  run [--name <name>] [--until settled|turn] [--wait] [--output <dir>]... [--json] -- <program> [args...]
                                 Start a server or build for your session in this folder, with a free port
                                 in PORT and AGENTHAIL_PORT_<NAME>; it stops when your work settles, or
                                 with --until turn when this turn completes; --wait follows it to its exit code
  run compose [-f <file>]... up [<up flags>]
                                 Bring a compose project up under its own name, its published ports moved
                                 to free ones; down --volumes runs when your work settles (Compose 2.24+);
                                 --name and --until go before compose
  run stop <name> [--json] | run list [--json]
                                 Stop one of your launches, or list them with their ports and logs
  wakeup <me|target> (--at <time with zone offset> | --in <duration>) [message] [--json] [--timeout 30s]
                                 Wake yourself or a session you may message at a time, even if it exited
  wakeup list [--json] [--timeout 30s]
                                 Your pending wakeups, and those set for you
  wakeup cancel <id> [--json] [--timeout 30s]
                                 Cancel a pending wakeup you set or that is for you
  ask <title> --option <label>[: does]... [--question text] [--multi] [--recommend n] [--link title=url]
      [--item <work item>] [--default <n> --default-after <minutes>] [--json]
                                 Raise an ask for this session; it goes to your lead, else the person;
                                 --default is taken if nobody answers within --default-after
  ask list [--json] | ask show <id> [--json] | ask answer <id> <answer | option id...> | ask escalate <id> | ask withdraw <id>
                                 Read, answer, pass on or withdraw asks
  brief [<project>] [--from <session>] [--json]
                                 Ask a project's coordinator to catch you up on what happened since you last wrote
  interrupt <target> [--json] [--timeout 30s]
                                 Stop current turn; Claude waits for the turn to end
  steer <target> "message" [--json] [--timeout 30s]
                                 Inject guidance into a running turn; use send when idle
  control <target> <context|usage|status|effort|rename> [value] [--json] [--timeout 30s]
                                 Run a Claude Remote Control command and show its output
  queue <target> "msg"|-        Hold until target is ready; start daemon to deliver queued work
  queue list [--json] [--all] [--target <target>] [--mine] [--project <name|id>|--cwd <path>]
                                 Inspect queued work scoped to a session or project
  queue rm <id>                 Cancel a pending queued message
  queue clear <target>          Cancel all pending messages for a target
  history [target] [count] [--json]
                                 Show delivery history (default 50)
  roles [list] [--json]         The roles agents act under: worker, lead, operator, remote and yours
  roles show <role> [--json]    What a role may do on its own, do and tell you, or must ask you; its tools and limits
  roles explain <@alias|session-id|identity> [--json]
                                 The role a session or agent identity acts under, why, and what it decides
  roles set <role> <action> allow|notify|ask|default
                                 Change one action for a role
  roles reach <role> descendants|project|all
                                 Which sessions a role acts on beyond its own
  roles limit <role> depth|running <n>
                                 How deep its sessions nest and how many it runs; 0 is the default
  roles tools <role> default | all | +<tool> -<tool> ...
                                 Which agenthail tools a role sees; default leaves out the ones whose
                                 only action it leaves to you
  roles ledgers <role> all | own | default | +<project> -<project> ...
                                 Which projects' ledgers a role reads and writes besides its own; default
                                 is every project for reach all and none for the others
  roles create <name> [<from-role>] | roles delete <role> | roles reset <role>
                                 Make a role from another (worker by default), remove it, or return a built-in one to how it ships
  roles assign <role> --session <@alias|id> | --identity <name> | --alias <name>
                                 Give one agent a role in place of the one it holds by what it is
  roles unassign --session <@alias|id> | --identity <name> | --alias <name>
                                 Take an assigned role back; roles change only from your own terminal

Delivery (send, queue, steer):
  idle target                   send delivers now; queue holds it for the daemon; steer has no turn to reach and says
                                to run 'agenthail send <target> "msg"'
  busy target                   queue delivers when the turn ends; steer reaches the running turn; send waits for the
                                turn, or steers it under a busy-delivery setting of "steer" (dashboard settings) when
                                the target takes steers
  busy target, --no-queue       never queued: steered under the "steer" setting as above, otherwise refused with
                                nothing sent, naming 'agenthail queue <target> "msg"' and 'agenthail steer <target> "msg"'
  target waiting on an answer   send, queue and steer hold the message until it is answered, by you or by the lead
                                or spawner that holds the wait ('agenthail requests <target>')
  Claude with a socket          on this computer, the rows above apply except: an agent's send (with or without
                                --no-queue) and steer go over its socket now, busy or not, taken at its next tool call or
                                as a new turn, and the receipt says it was not steered; a send also goes while it waits
                                on an answer, a steer is held then, and queue still waits for the turn
  sent from an agent            follows the rows above like the person's, whoever the target is, and arrives under the
                                agent's name: over a Claude session's socket, or with its name for Codex, never as the
                                person's own turn
  daemon not running            a message send, queue or steer queued waits, and that command warns; run
                                'agenthail daemon start' (a message delivered now needs no daemon and gets no warning)
  another host's session        reached through this computer's daemon, so start it first; --no-queue is refused
                                because the daemon holds the send until that host answers
  read-only target              refused with its reason before anything is queued; nothing to retry
  submitted or unknown outcome  the message may have arrived, and the output says so; read 'agenthail last <target>'
                                before sending again

Identity:
  identify <target> <name>      Name a session (henceforth @name resolves to it)
  identify rm <name>             Remove an alias
  identify list                 Show all names
  identity add <name> [--json]  Give an agent outside Agenthail a durable @name to send as and receive at;
                                send as it with AGENTHAIL_SESSION_ID=<name> or --from <name>
  identity rm <name> [--json]   Remove the identity and its inbox
  identity [list] [--json]      Show identities with their unread counts, remote access, role and ledgers
  identity remote <name> [--access-client-id <id> | --access-email <email>] [--json]
                                Let the identity call this daemon's /mcp from another machine; prints its token once
  identity remote <name> --rotate | --off
                                Issue a new token (the old one stops working), or turn remote access off
  identity access [--json] | identity access set --team <team> --aud <tag> [--json] | identity access clear [--json]
                                The Cloudflare Access application remote identities come through; without one,
                                a remote identity's token alone gets in
  identity set <name> --send-mode now|queue|default [--json]
                                How the identity's sends with no mode reach a busy session: now steers its
                                running turn, queue waits until it is idle, default (the default) follows the
                                busy-delivery setting
  inbox [<name>] [--all] [--peek] [--limit <n>] [--wait <duration>] [--json]
                                Print an identity's unread messages oldest first and mark them read;
                                --wait blocks until one arrives (exit 1 on timeout), --peek leaves them unread
  inbox [<name>] --prune <age>  Delete read messages older than an age such as 30d

Coordinator (one per project; a message to it always lands):
  coordinator [--cwd <path>] [--json]  Show the coordinator of this folder's project
  coordinator list [--json]     Show every project's coordinator
  coordinator set <target> [--name <name>] [--instructions <file>] [--permission-mode <mode>] [--replace] [--json]
                                 Make an existing session its project's coordinator; --replace takes over from one it has
  coordinator new <claude|codex> [--cwd <path>] [--host <host>] [--name <name>] [--model <model>] [--instructions <file>]
      [--permission-mode <mode>] [--replace] [--json]
                                 Define this folder's project coordinator (default @<project>-lead); the first message starts it
  coordinator clear [--cwd <path> | --name <name>] [--json]
                                 Stop treating any session as this project's coordinator
  @lead addresses the coordinator of the sender's project. A send to a coordinator
  steers it when busy, resumes it when ended, and starts a new conversation from
  its saved instructions when its conversation is gone.

Channels:
  channel create <name>         Create a channel
  channel add <name> <target>   Add a session to a channel
  channel rm <name> <target> | channel rm <name> --all
                                Remove a session from a channel, or delete the channel
  channel list [--json]         List channels + members (shows @alias names)
  channel rename <name> <new>   Rename a channel
  channel send <name> "msg" [--from <name>] [--json]
                                Send to every member but the sender; each line says sent, queued (busy, or
                                held for a paired host), submitted (may have arrived) or failed with its reason
                                (e.g. read-only); exits 1 if any member failed
  channel send '#<project>' "msg"  Message a project's active conversations
                                on every host and its coordinator

Automatic handoffs:
  relay add <from> <to> [regex] [--once] [--when turn_finished|goal_completed]
  relay list [--json]           Show routing rules and derived firing evidence
  relay edit <id> [--to <target>] [--pattern <regex>] [--once|--persistent] [--when turn_finished|goal_completed]
  relay pause <id>              Stop relaying new replies; hops already queued still arrive
  relay resume <id>             Relay again, skipping what the source said while paused
  relay rm <id>                 Remove a rule

Hosts:
  hosts [list] [--json]          List this host and paired hosts with their health
  hosts invite                  Print a pairing link for another host's daemon
  hosts add <link> [--address <host-tailscale-ip>] [--name <name>]
                                 Pair a host so its sessions appear here
  hosts remove <host>            Unpair a host and drop its sessions from this host
  hosts name [name]              Show or set this host's name
  hosts rotate-key [--revoke]    Make a new key for signing session handovers; --revoke disowns what the old one signed
  move <target> --to <host> [--root <account>] [--wait <duration>] [--stop-terminal] [--timeout <duration>] [--json]
                                 Move an idle Claude session to a paired host
  move <target> --root <account> [--wait <duration>] [--stop-terminal] [--timeout <duration>] [--json]
                                 Move an idle Claude session to another account here
  move list [--unfinished] [--timeout <duration>] [--json]
                                 Show moves to and from this host

Phones:
  devices [list] [--json]        List the phones paired with this host
  devices pair [--name <label>] [--json]
                                 Show a code that pairs the iPhone app with this host
  devices remove <device>        Disconnect a phone from this host

Agents on this computer:
  agents [list] [--json]        Show whether Agenthail works with each agent installed here
  agents use <agent> auto|on|off
                                auto: used when installed (default); on: missing is a failure; off: left alone

Browser sign-in (Notion and Claude Remote Control only):
  signin [list] [--json]        Show consumers, sign-in profiles and this computer's browser profiles
  signin add <browser> <profile> [--label <label>]
                                Add a browser profile to read sign-in cookies from
  signin use <notion|claude> <profile|none>
                                Choose the profile a consumer reads cookies from
  signin rm <profile>           Remove a sign-in profile

Background service:
  daemon start                  Start Agenthail in the background
  daemon stop                   Stop Agenthail in the background
  daemon restart                Restart Agenthail in the background
  daemon status                 Check whether Agenthail is running
  daemon notify on|off|status|test|settings
                                Native macOS completion notifications
  daemon install                Keep Agenthail running after login and restarts
  daemon uninstall              Stop Agenthail from starting automatically
  debug heap <dir>              Write the daemon's memory statistics and heap, allocation and goroutine profiles to <dir>
  debug cpu <dir> [seconds]     Sample the daemon's CPU for [seconds] (default 30, at most 300) and write the profile to <dir>
  mcp stdio                     Serve the Agenthail tools to the Claude session that runs it, as that session
  mcp install                   Give every Claude session on this machine the Agenthail tools, in each Claude config root
  mcp uninstall                 Remove it and set claudeConfigDirs "mcp": false, and codexMCP false where Codex is set up, so the daemon leaves it out; mcp install undoes that
  mcp status

Claude hooks (answer terminal Claude prompts from Agenthail; tell each session who it is):
  hooks install                 Add Agenthail's hooks to every Claude config root
  hooks install --remote-control on|off
                                On an install with Claude Remote Control, also start it in each new Claude session,
                                so what you write in Agenthail is your own turn there
  hooks uninstall               Remove them
  hooks status                  Show where they are installed
  hooks install codex           Tell Codex sessions who they are (AGENTS.md and trusted hooks)
  hooks uninstall codex         Remove them
  hooks status codex            Show whether they are installed

`

const usageTail = `
Dashboard (optional):
  dashboard enable [--no-open]  Enable the local dashboard and open it, unless --no-open
  dashboard disable             Disable the dashboard listener
  dashboard status              Show dashboard state and address
  dashboard config --codex-recent-hours <hours>
                                Set the Codex current-session window
  dashboard remote [on] [--no-open] [--tailscale <path>] [--json]
                                Enable private phone access with Tailscale and
                                print a one-time phone sign-in link + QR
  dashboard remote status [--tailscale <path>] [--json]
                                Show remote access state and phone address
  dashboard remote off [--tailscale <path>] [--json]
                                Remove Agenthail's Tailscale Serve route
  dashboard [open]              Open the dashboard with a one-time sign-in link
  dashboard token rotate        Replace the token the CLI and Mac app use

Interface preferences (ui.conf, versioned; every change is a commit):
  ui get [--resolved] [--device <class>] [--name <device>] [--json]
                                Print ui.conf, or every value one device uses
  ui set 'key = value' ... [--message <text>]
                                Change keys; images are copied in and versioned
  ui unset <key>[@device] ... [--message <text>]
                                Go back to the default
  ui write <file|-> [--message <text>]
                                Replace the whole file after checking it
  ui check <file|->             Report problems with line numbers
  ui log [--limit <n>] [--json] | ui diff [<rev>] | ui undo [<rev>]
                                History, what a change did, and revert
  ui show-defaults [--docs]     Every key with its default and documentation
  ui path | ui help             Where ui.conf is, and the ui commands

Other:
  launch <surface>              Launch a surface app with debug settings
  doctor [--json]               Health check (nonzero when any surface is unhealthy)
  registry restore [<copy>]     Go back to the copy from before an upgrade; lists the copies without one
  triggers [status] [--json]    Completion triggers from triggers.json and their last runs
  triggers runs [--trigger <name>] [--session <id>] [--limit <n>] [--json]
                                Recent trigger runs, newest first
  triggers test <name> [--json] Run a trigger once with a test completion
  triggers retry <run-id> [--json]
                                Run a finished run again
  triggers reload [--json]      Read triggers.json again
  plugins [list] [--json]       Plugins that change parts of Agenthail, everywhere or in one project
  plugins allow|disallow <plugin> --project <project> [--json]
                                Let the code of a project's plugin run, or stop it
  plugins on|off <plugin> [--project <project>] [--json]
                                Turn a plugin or an extension's changes on or off, there or everywhere
  extensions [list] [--json]    Extensions in ~/.agenthail/extensions, their state and pages
  extensions build "<what it should do>" [--agent claude|codex] [--json]
                                Start a session that builds or changes extensions
  extensions call <id> <action> [--input <json>] [--json]
                                Run an action against the folder as it is now
  extensions run <id> <job> [--json]
                                Run a job once now
  extensions install <id> [--json]
                                Copy an extension Agenthail ships into the extensions folder; it waits for your approval
  extensions approve <id> [--json]
                                Grant an extension the capabilities its extension.json declares
  extensions ledgers <id> +<project> -<project> ... [--json]
                                Choose the projects whose ledger an extension with the ledger capability reaches
  extensions reload [--json]    Load every extension again from disk
  extensions history [<id>] [--json]
                                List changes to the extensions folder, or to one extension, newest first
  extensions undo <rev> [--json]
                                Undo one change; undoing an extension's creation also drops its tables
  extensions key <id> <mount> --key-file <path> | --key-env <name> | --keychain-service <s> --keychain-account <a> | --key-command -- <argv...> | --clear [--json]
                                Name where a mount's key is kept; Agenthail reads it per request and never stores it
  permissions [--json]          The daemon's macOS privacy grants and where to change them
  permissions request           Have macOS ask for the grants the daemon lacks
  person name [<name>|--reset] [--json]
                                The name sessions see on your messages
  update [--check] [--json]     Install the latest Agenthail release
  upgrade [--check] [--json]    Alias for update
  version [--json]              Build and revision information

Targets: @name, PID, session id prefix, cwd/name fragment, surface:target, or host::target.
        A target that matches on more than one host is an error; qualify it as host::target.
        send, steer, interrupt, reply, last, stream and thread create --host reach paired hosts.
Sender: --from resolves a session or agent identity; otherwise identity comes from AGENTHAIL_SESSION_ID,
        CLAUDE_CODE_SESSION_ID, then CODEX_THREAD_ID. With none of them set, even in an agent's shell,
        the sender is the person, with the person's reach.
        Native Claude peers require the daemon and register automatically before sending.
`

func (a *App) usage() {
	fmt.Print(usageHead + ledgerHelp + usageTail)
}

func (a *App) commandHelp(command string, args []string) {
	usage := commandUsage(command)
	if usage == "" {
		a.usage()
		return
	}
	fmt.Print(usage)
	if node, path, known := resolveCommand(command, args); known && !node.verbatim {
		fmt.Printf("Flags for %s: %s\n", strings.Join(path, " "), node.accepted())
	}
}

func commandUsage(command string) string {
	var out strings.Builder
	taking := false
	for _, line := range strings.Split(usageHead+usageTail, "\n") {
		entry, isEntry := strings.CutPrefix(line, "  ")
		if isEntry && entry != "" && entry[0] != ' ' {
			name, _, _ := strings.Cut(entry, " ")
			taking = name == command
		} else if !strings.HasPrefix(line, "    ") {
			taking = false
		}
		if taking {
			out.WriteString(line + "\n")
		}
	}
	return out.String()
}
