# Moving a session to another host

`agenthail move <session> --to <host>` hands an idle Claude conversation or
Codex thread to a paired host. The conversation keeps its id and its history. After the move,
the other host's Claude writes to it, and this host has no process, transcript
or alias for it. The row stays listed here as the other host's session, so
every read, send and action on it routes there, like any
[paired host's](hosts.md) session.

Only the source daemon drives a move. The target answers five requests, all
of them idempotent by move id. Both sides keep the move in `session_moves`.

## Protocol

1. **Check** (`POST /api/v1/session-move/check`). The source refuses a
   session that another host owns, that another move holds, or that has a
   delivery in flight. It refuses the coordinator of a project that is not a
   Git repository, which is not the same project on another host. It also
   refuses a relay from the session that is tied to a channel, or that has a
   captured completion it has not forwarded yet, naming the relay. The source
   reads the working directory the move will declare without stopping or
   holding anything (for Claude: the holding process's folder, else the
   session's, else the one its transcript records), and refuses a session
   with none. It then sends the target what it can declare without stopping
   anything: the checkout, the alias,
   the relays, channels and coordinator role, and the chosen account. The
   target runs every refusal of prepare (step 4) that does not need the
   transcript's size or the project's Claude settings, and records nothing.
   A refusal here ends the move before the source stops the process, records
   the move or hides the row, so the session keeps running and stays listed
   on every host, and the refusal names the target's reason. A target on an
   older release, which answers the check `404` with no code, is not asked
   first: the move goes on to the hold and its prepare refuses instead, and
   the restart after a failed move (see the failure model) starts the
   session again here.
2. **Hold.** The Claude adapter takes the
   conversation lock and stops the process that holds it the way
   [adopt](session-operations.md) does: it closes a host session only once
   idle, stops a background job, and stops a terminal process only with
   `--stop-terminal`. The lock is held until the move ends, so no Agenthail
   process here resumes the conversation in the meantime. The hold also marks
   the conversation as moving, so a send that finds the lock taken does not
   wait out the move: it is queued as held and leaves with the queue at the
   flip. A send that gets the lock only after the conversation left is held
   the same way. With the session
   held, the source reads its completions once more and its relays forward
   what they have not; a completion they still cannot forward refuses the
   move when it is declared.
3. **Declare.** The source reads where the conversation's working directory
   sits in its repository: the remote's canonical key, the folder inside the
   repository, and a commit that some remote branch contains. Only a clean
   tree can move. It also records the transcript's size and SHA-256, the
   alias, the title, and the model and permission mode the conversation last
   ran with in this machine's Claude host. It lists the active relays from the
   session: each relay's target, pattern, handoff, whether it fires once, and
   the last goal it forwarded. The target of each relay is named with the host
   that runs it. It reads the project's Claude settings: the entry for the
   working directory in the `.claude.json` of the root the conversation runs
   under. It keeps only folder trust, `allowedTools`, the MCP server keys
   (`mcpServers`, `enabledMcpjsonServers`, `disabledMcpjsonServers`,
   `mcpContextUris`), the CLAUDE.md include approvals, `ignorePatterns` and
   the onboarding flags. Per-machine state such as costs and the last session
   stays. Each MCP server goes without its `env` and `headers`, which may
   hold credentials. The move result names those servers so the person adds
   their credentials again on the target. It lists the channels the session
   belongs to, each named with the host that keeps it: the source for its own
   channels, or the host a channel came from when the session moved here
   before. When the session is a project's coordinator, it declares the role:
   the project, the coordinator's name, agent, model, permission mode and
   instructions, who set it, and since when it has been the coordinator. A
   declaration larger than a host reads for a prepare (140 KiB)
   refuses the move. The move is recorded `preparing`, in a transaction that
   refuses it if the session's relays, channels or coordinator role are no
   longer the ones it listed, or its relays have a completion they have not
   forwarded. Until the move ends, these stay as declared: adding or removing
   a relay, joining or leaving a channel, setting, replacing, handing over or
   clearing the project's coordinator, and forwarding a completion are all
   refused.
4. **Prepare** (`POST /api/v1/session-move/prepare`). The target finds its own
   checkout of the repository through its added projects and the projects of
   its sessions. When the checkout lacks the commit, it fetches. It refuses
   the move if it has no checkout or more than one, if the commit is missing
   after the fetch, if the working directory's project folder name would be
   longer than Claude writes verbatim (200 characters), or if it already
   holds a transcript of the conversation that the incoming one does not
   extend, if a relay's target is not a session it sees on the host the
   source named or that host has removed it, or if a channel is kept on a
   host it has not paired. When
   project settings come with the move, it also refuses if the landing root's
   `.claude.json` is not a JSON object or its `projects` is not an object.
   When the coordinator role comes with the move, it refuses if the working
   directory lands in another project here, if that project already has a
   coordinator here, or if the coordinator's name already coordinates another
   project or names another session here.
   Otherwise it records the move `prepared` and keeps the declaration, and
   answers with what it can carry (`relays`, `channels`, `claude-project`,
   `coordinator`). A
   target that does not name one the move needs (an Agenthail too old to take
   it) fails the move before any file leaves, naming what it cannot take. The
   files that arrive later are held to that declaration.
   They cannot redefine it.
5. **Archive.** Still holding the lock, the source moves the conversation's
   files out of `projects/` and `tasks/` into
   `<root>/agenthail-moved/<id>/<move id>/`: `<id>.jsonl`, the `<id>/`
   folder of subagent transcripts and tool results, and `tasks/<id>/`. Only
   then does it record the move `sent`. A sent move's conversation is
   therefore out of reach even after a crash ends the hold: Claude and
   Agenthail read conversations only from `projects/` and `tasks/`, and
   Agenthail refuses to resume a conversation that has no transcript, as
   Claude does. Nothing in Agenthail reads `agenthail-moved/` outside the
   move that wrote the folder. Once the move is done, the folder is only a
   copy to recover from by hand. Each move has its own folder, so a later
   move of the same conversation never mistakes an earlier move's copy for
   its own.
6. **Transfer** (`POST /api/v1/session-move/transfer`). The source streams the
   archive as a tar over the pairing. The body is never held in memory on
   either side, and a transfer sent again resends everything. The target
   records the move `received` and makes the working directory, which is the
   main checkout when it sits clean at the commit, and otherwise a worktree
   at `<checkout>/.worktrees/move-<first 8 characters of the move id>`. It
   then reads the tar as untrusted input:
   - It accepts only regular files and folders.
   - It refuses absolute paths, `..`, symlinks, hard links, and any name
     outside `<id>.jsonl`, `<id>/` and `tasks/<id>/`.
   - It writes into `<root>/.agenthail-move-<move id>/` inside its primary
     config root.
   - It checks the transcript against the declared size before writing it
     and against the declared digest after.
   - It reads the tar only while it holds the conversation and the move is
     still `received`, so a move that the source has already aborted places
     nothing.

   Before it reads the tar, it merges the project's Claude settings into the
   landing root's `.claude.json`, under its own checkout's folder. Both sides
   key the entry by the folder's physical path, as Claude does (on macOS,
   `/private/tmp/...` for a folder under `/tmp`). It merges the
   way a move between accounts on one machine does: it adds what is missing,
   object members and array items included, and never overwrites a value
   already there. Everything up to recording the move undoes the merge if it
   fails, removing only what it added. A merge repeated by a retried transfer
   adds nothing.

   Only then does it rename the files into
   `<root>/projects/<folder for the working directory>/` and `<root>/tasks/`.
   It resumes the conversation in its Claude host with the declared model,
   permission mode and title. A copy of the conversation already here, which
   the arriving one extends, is kept in `agenthail-moved/<id>/<move id>/previous/`.
   If Claude refuses to start, the target sets the placed files aside in its
   own `agenthail-moved/<id>/<move id>/` and records the move `aborted` before
   it answers, so nothing there finds a copy to run beside the source's and a
   repeated transfer is refused. When relays come with the session, it then
   reads the conversation's completions so far, so its relays forward only
   what comes after the move. Last, in one transaction, it registers the
   session as local, takes over the row the source mirrored there, binds the
   alias if it is free, creates the relays whose target it still sees, wherever
   that target now runs, records which host keeps each
   channel that is not its own, makes the session the project's coordinator
   with its own checkout as the project root and working directory, and
   records the move `resumed`. The coordinator keeps the time it became the
   coordinator, and its history records the move.
7. **Flip.** The source, in one transaction:
   - gives the row to the target, clearing its process, transcript and local
     flags;
   - drops the alias;
   - deletes the relays from the session, which the target now runs, and
     the completions captured for them. Relays to the session stay: they
     deliver to the target through held sends, like any relay to a paired
     host's session;
   - deletes its records of channels other hosts keep for the session. The
     session stays a member of this host's own channels, which now reach it
     on the target through held sends;
   - gives up the coordinator role, recording the move in the project's
     coordinator history;
   - turns each queued message into a send held for the target, under its
     delivery key, and fails a queued message with attachments and any
     queued operation the target cannot take as a send;
   - writes a mirrored row that says the session moved and is waiting for the
     target to report it;
   - records the move `done`.

   Held sends then drain to the target, and the target's catalog replaces the
   placeholder row. If the target reported the session while it was still
   local here, its row was hidden; the flip shows it at once.

   A message queued for the session after the flip becomes a send held for
   the target as well, in the transaction that queues it, whichever path
   queues it: a send, a relay, or a notice. A goal, a compaction or a send
   with attached files cannot be held that way, as the flip fails those
   already queued; an action that resolved the session here before the flip
   and reaches it after is refused with `409` code `moved` and
   `movedToHost`. The same action made again routes to the target, which now
   owns the session.

   A paired host that has not yet heard of the move may still send any action
   to the source; the source does not pass it on, but answers `moved` the
   same way, and the sending host sends it once more, straight to the target.
   The source answers `moved` before it checks the sender, because a sender
   on a third host is not one the source can send as; the target checks it
   when the send arrives there. This covers sends a paired host held as well,
   such as a relay: the held send goes once more, with its key, to the
   target, and is settled by the target's answer. An MCP tool reports `moved`
   as a retryable refusal.

### A third host

A third host takes no host's row for a session another host owns there, so
no host can claim a session by listing it. It records the session under the
target only on the source's own word, given over the source's own
connection:

- the source's catalog stream removes the session with `movedToHost`;
- the source's snapshot lists the sessions it moved out, with where each
  went, for a host that reconnects after a gap;
- the source answers `moved` to a send the third host made to it directly;
- the target serves the source's signed handover (see below), for when the
  source is gone.

Each of the source's words carries `handoverSeq`, the number of host
handovers the conversation has had, and the third host keeps the highest it
has seen. A `moved` answer the third host got from any other host changes
nothing.
Once the third host records the target, its held sends for the session go
there, and it reaches the session with the source gone. It keeps the
target's row it refused while the source still owned the session, and lists
it when the source hands over. It keeps at most 1024 such rows per host,
forgets them when that host's catalog is reloaded, and drops them when the
host is unpaired.

If the third host misses all of these, for example because it was cut off
from the source for the whole move, the source never returns and the target
never got the signed handover, it keeps the session under the source.
`agenthail doctor` names the sessions held for a host that has not answered
for a day, and removing that host (`agenthail hosts remove <host>`) releases
them.

### Signed handover

The source signs the handover with its host key (see
[hosts](hosts.md#identity)) in the transaction that makes its move `done`.
The signed statement is these lines, joined by newlines:

```
agenthail handover v1
<conversation>
<source host id>
<target host id>
<move id>
<handoverSeq>
<key id>
<signed at, Unix milliseconds>
```

`handoverSeq` is one more than the count the source held for the
conversation; the source declares it in the move's manifest, and the target
and the source each record it when the move lands. The source sends the
signed handover to the target with `POST /api/v1/session-move/handover`
right after the flip, and again each time the target reconnects, until the
target answers. The target keeps it only for a move it records `resumed`
from that source with the same `handoverSeq`. It keeps it after the
handovers the source declared in the move's manifest, which are the ones the
source was serving, so each host holds the chain of signed handovers that
brought the session to it (its 16 newest). It serves that chain at `GET
/api/v1/session-handover?sessionId=` (`{"handovers": [...]}`, oldest first),
to a paired host's token, while the session runs there and arrived by its
latest move in.

A third host that refuses the target's row because the source owns the
session asks the target for its chain, at most once a minute per row. It
follows the chain from the owner it holds: each step it takes must leave the
host it holds at that point, carry a higher `handoverSeq` than the count it
holds, and check against that host's key with that id, published while the
key was the signing key and not revoked. It takes the session over only if
the steps end at the host serving the chain, so a third host that missed
several moves catches up in one go, as long as it is paired with every host
on the way.

Once the source has signed, it never owns the session again:

| Source state | Edge | Signs |
| --- | --- | --- |
| `preparing` | to `sent` once the files are archived, or `failed` when the target refuses | no |
| `sent` | to `done` when the target answers `resumed` (status, transfer or a refused abort) | yes, in the same transaction |
| `sent` | to `failed` only after the target records `aborted` | no |
| `done` | none; no state follows | |

| Target state | Edge | Takes a handover |
| --- | --- | --- |
| `prepared` | to `received` on transfer, or `aborted` | no |
| `received` | to `resumed` on the take, or `aborted` | no |
| `resumed` | none; an abort is refused | yes |
| `aborted` | none | no |

The source signs only on `resumed`, which the target cannot leave, and only
in the step to `done`, which the source cannot leave. A signature for a move
the target aborted therefore cannot be made by a working source, and if one
were, the target would refuse it and never serve it.

On the target, every request must come from a paired host's token, which has
the `control` and `host` scopes. The token names the source; the request body
does not. `GET /api/v1/session-move?id=` answers `none` for a move this host
has no record of from that host.

## What the target holds for a move arriving

From its prepare until its take, or until the move is aborted or superseded,
the target holds what the move will take, so that the take cannot fail once
the session has resumed there. It reads what to hold from the moves it has
prepared or received, so the hold ends with the move and needs no expiry.

- **Name.** Naming another session with the arriving session's alias is
  refused, and a generated name passes over it.
- **Coordinator.** Setting a coordinator for the arriving coordinator's
  project, or under its name, is refused.
- **Hosts.** Unpairing a host that keeps a channel the session takes, or that
  runs a session one of its relays sends to, is refused.
- **Project keys.** A change of project key, from this host's repository or a
  paired host's `project.moved`, that moves another key onto the arriving
  coordinator's project or moves that project's key away waits. It is not
  refused, and `doctor` does not list it. When the move is taken, aborted or
  superseded, the daemon applies it, and does again what it does after any
  project move. The daemon also tries waiting moves every minute and when it
  starts.
- **Relays.** A relay's target can move or leave this host's view through
  paired hosts' changes, which this host cannot refuse. A relay whose target
  now runs on another host is taken over as it is. A relay whose target this
  host no longer sees, because the host that ran it removed it, is not taken
  over. The move's answer names it, the `agenthail move` output prints it, the
  session's history records it, and `doctor` lists it. A target that is
  archived, or whose host is unreachable, is still seen.

A refused change says which session is moving here and what it holds; it can
be made again once the move has finished.

## The coordinator during a move

While the coordinator's session is held for a move, a send to the
coordinator here is queued, not delivered and not started anew; it leaves
with the queue at the flip as a send held for the target.

Between the target's take and the source's flip, both hosts list the
coordinator, and a third host sees both. Every host lists one: the row of
the host that runs the conversation as it sees it, and until it knows that,
the source's, which the target's row names as the host it moved from. A
host is never without the coordinator while either row is listed.

After the flip, a send to the coordinator by name that reaches the source,
from a paired host that has not yet heard of the move or from a delivery
here that looked the coordinator up before the flip, is answered `409`
`moved` with `movedToHost`. A paired host sends it once more, straight to
the target.

## Channels after a move

A channel stays on the host that keeps it; only the session moves.

- A post to the channel on that host reaches the moved session on its new
  host through a held send, like a post to any member on a paired host.
- A post from the moved session to a channel it took with it goes to the
  host that keeps the channel. While that host is unreachable, the post is
  held and delivered once it reconnects, under the post's idempotency key.
- A session can be in channels of the same name on several hosts, and a move
  carries each of them. A bare name that names channels on more than one
  host is refused with their qualified names, such as `home::#builders`; a
  name qualified with a host always picks that host's channel.
- The keeping host leaves the poster out of its own post, and accepts a
  post from a paired host's session only while that session is a member.
  When the channel is gone, or the session is no longer a member, the new
  host stops sending its posts there.
- A relay tied to a channel still refuses the move.

## Failure model

The source resumes the conversation locally only once it can prove the
target never will. It proves that by having the target record the move as
`aborted`, after which any late or repeated request for it is refused. Until
then the move stays `sent`. Nothing here delivers to the conversation, since
local queue claims skip it, and nothing resumes it, since its files are
archived before the move is `sent`. Each time the target reconnects, the
source asks it where the move stands. The target answers an abort only while
it holds the conversation: it refuses with `move_running` when Claude already
runs it there, and otherwise sets aside any copy it placed before it records
`aborted`.

A move that fails while the source that started it still drives it, at
prepare, at the archive or because the target refused the transfer, ends
with the files back and the move `failed`. The source then starts again the
process its hold stopped, in its Claude host, so the session runs here as it
did before the move. A terminal process stopped with `--stop-terminal`
comes back in the Claude host too. A move whose outcome is unknown is never
restarted here, since the conversation may already run on the target.

| Where it stopped | What recovery reads | What it does |
|---|---|---|
| Before the move was recorded | nothing | The source starts again the process the hold stopped. If that start fails, the refusal says so and the next send resumes the conversation here as usual. A daemon that stopped here leaves it for that next send. |
| `preparing` (target refused, or the daemon stopped) | the source's own record | Puts back any files it had archived and marks the move `failed`, at once or when the daemon starts. No file had been sent. A target that had recorded it `prepared` drops that record when the next move of the conversation from this host is prepared. |
| `sent`, before the transfer | target: `prepared` | Transfers. |
| `sent`, transfer unanswered | target: `received` | Transfers again. A target that already runs the conversation only checks that what arrived begins what runs there. |
| `sent`, target resumed it but the source stopped before the flip | target: `resumed` | Flips. |
| `sent`, target refused the transfer before starting Claude | answer `409 move_refused`, or `move_aborted` to a repeated transfer | Asks the target to abort, which it answers as `aborted` again if it already recorded that. Then puts the files back and marks the move `failed`. |
| `sent`, target could not set aside a copy it placed | answer `502 move_unknown`, then `500 move_unsettled` to the abort | Leaves the move unresolved and asks again on the next reconnect. |
| Putting the files back fails | the source's record | Leaves the move as it was and tries again on the next reconnect, or the next start for a `preparing` move. |
| `sent`, target has no record | target: `none` | Same as a refusal. |
| `sent`, target unreachable | nothing | Leaves the move unresolved. `agenthail move list --unfinished` shows it. |
| `done` | the source's record | Nothing. |

A target refuses to abort a move whose conversation already runs there
(`move_running`), so a move whose resume outcome was unknown is finished, not
undone.

## What the session's row shows

While a move out is unfinished, the source publishes the session's row with
`move: {state, host, hostName, root?, detail?}`, so every client and paired
host sees it, not only the one that asked for the move:

| `move.state` | The move |
|---|---|
| `holding` | `preparing`: the session is stopped and declared to the target, and no file has left. |
| `copying` | `sent`: the files are archived here and on their way to the target. |
| `settling` | `sent`, and the target's answer could not be had. `detail` says why. It stays until a reconnect settles the move. |

Settling is the column `outcome_unknown_at` on a `sent` move, not a state of
its own, so every reader of `sent` still holds the session: its queue stays
unclaimed and no second move begins. Any change of state clears it. The move
code is the only writer of `session_moves`, and it republishes the row on each
change. The field leaves the row when the move is `done` or `failed`. Every
`session_moves` column the field shows, and the target's id and name in
`hosts`, are presentation inputs, so removing the target host while the move is
unfinished also moves the session view's cache key.

Each host lists the session under its own id for it: the bare id where it
runs, `<host id>::<id>` everywhere else. When a move changes the id a host
lists it by, that host's catalog stream removes the old id with `rekeyedTo`
naming the new one, as an identity rekey does, so clients move open panes and
drafts across: the source removes `<id>` for `<target>::<id>`, the target
removes `<source>::<id>` for `<id>`, and a third host that records the
handover removes `<source>::<id>` for `<target>::<id>`. A move back, or on to
another host, is announced the same way.

## What the target machine needs

- **A checkout of the repository**, added with `agenthail projects add` or
  holding one of its sessions, that can fetch the commit from its git remote.
  It does not need to push.
- **Its Claude host.** The target resumes the conversation in the Claude host
  its daemon runs.
- **A Claude config root to place it in.** Without `--root` that is the
  primary root, the one its daemon's `CLAUDE_CONFIG_DIR` names, `~/.claude`
  when unset, and Claude is launched without naming a root. With
  `--root <name>` it is that root of the target, which must be configured
  there. A root behind an account proxy is accepted. The target
  answers the prepare with the root it will use; a source whose target
  answers without it (an Agenthail too old to choose) fails the move before
  any file leaves, so a move never lands in another root than the one named.
- **Its own Claude sign-in.** The move carries no account. The moved session
  uses whatever login or API configuration the target's root has, like any
  session started there.

The conversation's tasks (`tasks/<id>/`) arrive with it, and a turn on the
target lists them with TaskList, because the Claude host turns on Claude's
task tools for every session it runs. A target without Claude Remote Control
runs the moved session without a claude.ai listing, as it runs all its
sessions.

## Codex threads

A Codex thread moves by the same protocol, with these differences.

- **Hold.** The Codex adapter takes a per-thread lock that every Agenthail
  write to the thread checks while it holds the Codex write lock. The lock
  file, `~/.agenthail/codex-threads/<thread>.lock`, exists only while a move
  holds it; a write removes one that no move holds. A send,
  steer or setting change during the move is refused as unavailable, so
  queued deliveries retry and, after the flip, go to the target. The thread
  must be idle: no running turn, nothing asked of the person, and no
  message in Codex's own queue, since Codex starts a queued message as soon
  as an idle thread resumes. A thread that has spawned subagent threads, a
  subagent thread, and a forked thread whose history continues another
  thread's rollout are refused; the refusal names the subagent threads.
- **Declare.** The current rollout's size and SHA-256 are the transcript;
  the thread's other rollout files, which `thread/revert` leaves, are the
  parts. The thread's name and goal go in the declaration's `state`, since
  Codex keeps them outside the rollout.
- **Archive.** `thread/archive` unloads the thread from the runtime that has
  it loaded, Codex Desktop or the app-server daemon, and moves its rollouts
  to `archived_sessions/`. Codex then refuses to resume it. Archiving ends a
  running turn, so it rechecks that the thread is idle under the Codex write
  lock first. A Codex process outside Agenthail that holds the thread makes
  the archive fail and the move with it. The archived files are listed in
  `$CODEX_HOME/agenthail-moved/<id>/<move id>/archived.json`, and only that
  move's restore runs `thread/unarchive`.
- **Transfer.** The tar holds only the thread's rollout files, flat and
  regular. The target places each in `sessions/<date in its name>/`, keeping
  any shorter copy under `agenthail-moved/<id>/<move id>/previous/`, and
  resumes it in its Codex app-server daemon with `thread/resume` in the
  mapped working directory. It then sets the name and goal again; both are
  safe to repeat when a transfer is retried. A copy the target archived when
  the thread last left it must begin the arriving rollout, and is unarchived
  before it is replaced, so a thread can move back.
- **Abort.** The target sets aside the files it placed, named in
  `placed.json`, into the move's `dropped/` folder, unless its app-server has
  the thread loaded, which answers `move_running`.

A goal's time and tokens used do not carry; the target starts them at zero.
There is no `--root` for Codex threads.

## A move that waits for its session

A move needs its session idle: no turn, no question or permission prompt
open, no background task running (a move restarts the process, which would
end the task) and no background job still starting. The daemon tries the move
at once without waiting. If the session is busy, it records the move in
`session_moves` as `waiting`, with what it waits for in `detail` and the
request (host, root, terminal consent, deadline) in `manifest`, and answers
`202` with `{"ok": true, "pending": true, "busy": "<reason>", "move": {...}}`.
`--wait` sets the deadline; without it the move waits 24 hours.

A waiting move holds nothing: no conversation lock, no move marker, no send
hold, so the session's turns, sends and background tasks carry on. Only
`preparing` and `sent` count as a move in progress anywhere else. Every two
seconds the daemon reads whether the session is still busy, from the Claude
host's listing for a hosted session, since its record stays busy while
background work runs. A move to another host also waits while that host is
not connected. Something that refuses the move for now, such as a delivery
in flight, keeps it waiting too. Once the session is idle the move runs as
any other, with a ten-second hold for a turn that starts in between, and
takes over its own record, which goes `waiting` → `preparing` → … under the
same id. If the session is busy again, the move goes back to waiting.

A session has at most one unfinished move out. A second move of a session
with a waiting move is refused and names it. `agenthail move cancel <id>`
(`DELETE /api/v1/session-moves?id=<id>`) ends a waiting move as `failed`
with `cancelled`. A move still waiting at its deadline, or one that fails
once it runs, ends as `failed` with why, and is logged and recorded in the
session's history. A daemon that starts finds the moves the last one left
waiting and waits for them again.

A session that runs `agenthail move` on itself is busy with the turn that
runs the command, so its move waits and runs once that turn ends.

## Moving to another account on the same host

`agenthail move <session> --root <name>` moves an idle conversation to
another Claude config root of the host it runs on, so it continues under that
root's login. There is no transfer. The source holds and stops it as above,
records the move in `session_moves` with this host as its peer, and the
Claude adapter, still holding the conversation lock:

1. merges the project's entry from the source root's `.claude.json` into the
   target root's: folder trust, allowed tools and local MCP servers. Only
   what the target lacks is added; a value it already holds is never
   changed. The file is rewritten only if it is as it was read, since
   running Claude processes write it too;
2. archives the conversation's files into the source root's
   `agenthail-moved/<id>/<move id>/`, as a host move does;
3. renames each part into the target root, the transcript last, refusing
   when the target already holds any of them;
4. resumes the conversation in the Claude host under the target root.

A step that fails puts the files back where they were and removes exactly
what step 1 added. A resume whose outcome is unknown leaves the conversation
in the target root and the move done. A daemon that stopped mid-move settles
it when it starts: a move whose transcript reached the target finishes there,
and any other goes back to the source root. A root behind an account proxy
is a valid target: the session continues under whichever account the proxy
chooses, which is how a person out of quota on a signed-in root reaches the
pool.

The conversation keeps its id, so everything keyed by it stays as it is: its
alias, the relays from and to it, its channels and, for a project's
coordinator, the role. None of them refuses a move between roots, as they
do a move to another host (a coordinator of a project that is not a Git
repository, a relay tied to a channel or behind on its completions), and the
move declares no carry. Relays read a Claude conversation by its transcript
path, so when the move lands, and when a daemon that stopped mid-move settles
it, the completions captured from the old path and the read cursor move to
the new one (the transcript is renamed, so the cursor still points at the
same place): its relays forward what they had not yet, once, and keep
reading. While it runs, a change to its relays, channels or
the project's coordinator is refused like during any move, and a message to
it waits in the queue.

A move to another host carries no project config; the target's root starts
without the source's trust, allowed tools or local MCP servers.

A move that succeeds releases the session's usage-limit stop, if it is
still waiting, with the resume notice, so the session continues at once
under its new root.

### Switching accounts at a usage limit

A usage limit never moves a session to another config root: a root carries
its own CLAUDE.md, memory, settings, hooks and plugins. It switches the
session's proxy account instead (see [session operations](session-operations.md)
for the account pin itself), and the root stays where it is.

While a limit stop waits on a session whose config root (Claude) or Codex
home routes through an account proxy, the dashboard projection's
`limitResume.switchTo{account, label, reason}` names another account of that
proxy for the session's provider, skipping the account it is on. The proxy
has room when it would route new work for the session now: `proxyacct.Full`
is false for the other accounts and `proxyacct.Pick` names one, both from the
proxy's cached accounts (`proxyUsage.cached`, a minute old at most) and with
the per-model week counted only for a Fable model, as the proxy does. The
offers are computed for every waiting stop at once and kept five seconds, or
until a stop changes. A directly signed-in root has no offer.

The `limit-switch` action (`account` optional, defaulting to the offer) pins
the session to that account through `session-account` and releases the stop
with the resume notice. It refuses a session whose stop is not waiting
(`switch_refused`), one already switching (`switch_busy`), a session with no
offer and no named account, and `auto`. It claims the waiting stop first;
while the claim holds, `limit-resume` on that session is refused, and a stop
whose reset passes is let go only after the switch finishes.

The stop pass also acts on its own, once per stop, for a session the Claude
host runs that is on a named account, its own pin or its project's default. A stop that is still waiting,
with `switchAfterLimit` on (the default, in `dashboard.json`, the
`switch-after-limit` settings action and both apps' settings), whose own
reset is at least 15 minutes away or unknown, switches to the offered
account, logged as `switch <session> to <account>: its usage limit stopped it
and that account has room`. The switch runs in the background under the same
claim as `limit-switch`. The switch pins the session itself to the new
account and leaves the project's default as it was. A session on Automatic is
left to the proxy, which already routes around a limited account. A switch that fails counts as the
stop's attempt, so each stop is switched on its own at most once.

Moving a session to another root stays its own action (`agenthail move
--root`, and the inspector's root move): it changes the session's setup, not
only its account, and drops an account pin the new root cannot route.

The projection's `limitResume.resetsAt` is the reset the stop's own refusal
named; a stop whose refusal named none shows none. Each pass, and each
projection of the stops, reads the roots and the proxies' cached accounts
once.

## Not in this slice

A working tree with uncommitted changes is refused. Moving one, Mac and
iPhone controls for a move to another host, and Codex sessions come later.
