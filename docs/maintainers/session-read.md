# Session pages and metadata

`GET /api/v1/session?id=<session>&timeline=1&limit=10` returns the recent
session journal page. `limit` counts exchanges, between 1 and 50 (default 10);
any other value returns `400` with `error.code` set to `invalid_limit`.
An exchange is one turn, as the provider's turn markers record it: items
carry the turn's `turnId`, and a `done` item closes the turn. Its prompt is
the item that opened the turn, with that item's timestamp: a message from the
person, or one the provider injected, which the exchange labels with `origin`
(`peer` with its `sender`, `task-notification`, `auto-continuation`, and for
Claude `command`, `interrupt` or `system`). A prompt from the same sender
later in the same turn, such as the question after Codex's app context, is
appended to it; a message injected into a running turn by someone else stays
in the turn's timeline and does not open an exchange. Items recorded without
a turn group by role: a person's message opens an exchange, and a reply
before any prompt forms an exchange without one. The exchange's reply is the
turn's last assistant message. `timeline.items` holds every item of those
turns, so the page starts at the oldest included prompt. A page reads at most
the session's retained journal and returns the whole exchanges that fit 1 MB
of journal rows; a single turn longer than that starts mid-turn and is marked
truncated. Exchange text shares a 512 KB budget across every exchange of the
page, so no exchange is dropped. `exchangeCount` counts the page's
exchanges. With `timeline=1` the page carries `timeline.items` and leaves out
`exchanges`, which clients build from those items; it sends `exchanges` (and
its `transcriptOriginalBytes`, `transcriptReturnedBytes`,
`transcriptOriginalExchanges` and `transcriptReturnedExchanges`) only when
the timeline is unavailable, for a client that shows the conversation without
it. `timelineBefore` requests turns strictly before the returned
`timeline.nextBefore` cursor. Items retain
their identity, role, title, status and retained body reference. If retention
has pruned history needed by `timelineBefore`, or the journal has no older-history
boundary, the endpoint returns `409` with
`error.code` set to `history_gap` and the retained `earliestPosition`/`latestPosition`.

`timeline.nextBefore` is opaque; clients pass it back unchanged and treat `0`
as the end of history. A seed into an empty journal records the provider's
older-history boundary. When a journal page reaches the oldest journal entry and
the provider reported older history, `nextBefore` addresses that provider
history; when the provider reported none, it is `0`. A journal whose oldest
entries predate any recorded boundary keeps `nextBefore` on its oldest entry,
and requesting it returns the `409` `history_gap` response because older
activity is not retained.
Requesting it reads whole provider pages, newest first, through the session's
shared source, serialized with its seed and refresh reads, until they hold
`limit` exchanges or the next page would pass 400 items; that page is left for
the returned provider cursor. The items come back with `readSource` set to the
provider source. The
session open never preloads the whole transcript. A failed older read reports
`timeline.unavailableReason` instead of returning an empty page.

`archived` is true once the person has archived the session. It reads the
archive record itself, so it holds for a session no catalog pass lists, such
as one whose start never opened it.

`journalSeq` is the session watermark captured in the same SQLite read
transaction as the page. Open `/api/v1/session-stream?id=<session>&after=<journalSeq>`
to receive subsequent changes rather than replaying the entire retained journal.
An older-page request does not change the active stream cursor.

Every newest-page read starts the shared session source and waits at most two
seconds for its first pass, which catches the journal up with what the
transcript gained while no source ran, rebuilds a journal written by an earlier
item derivation, and seeds a cold one. What the source catches up after the
wait gets later seqs and reaches the client on the session stream it opens
after the page's `journalSeq`. A source that is already running has passed
once, so its page is read at once.

The catalog holds a source for every session whose process is live: a Claude
session whose process its adapter finds open, and a managed Codex thread in a
turn. Each discovery pass holds the newly live ones and releases those it no
longer finds live; a partial pass only adds. A Codex Desktop thread has no
process to check and is read when asked for. Each source watches its transcript
through the process's shared file watcher, which follows at most 256 files;
past that, sources poll their transcripts on the stream's timer instead. A seeded journal backed by a transcript (Claude, and Codex with a
local transcript) catches up by reading the transcript newest-first until it
meets the journal, so turns written while no source ran appear after it.
A Claude journal also keeps a transcript checkpoint in
`session_journal_state.transcript_checkpoint`: the byte offset and file
identity up to which it holds the transcript's items. The seed, each catch-up,
and each live stream window record it after the items they appended. Once a
journal write of a source has failed, that source clears the checkpoint at
each of these points instead, so the next source pages back to the journal and
appends what was lost. A source that starts
with a checkpoint reads forward from that offset once, deriving items the same
way a page does. It pages newest-first instead when there is no checkpoint, the
file identity changed, or more than 32 MiB was written since the checkpoint.
A Claude journal written by an earlier version of the item derivation is
rebuilt from the transcript once, at a source start: in one transaction, its
retained rows are replaced by the items the transcript records from the
oldest retained offset, after the newest sequence, and rows the transcript
does not hold stay after the item they followed. The journal records the
derivation, so it is not rebuilt again. A stream client resuming from the
newest cursor receives the rebuilt rows as upserts of the same items; an
older cursor gets the `409` `stream_gap` response and reloads the page.

A Codex revert continues the thread in a new rollout whose
`session_meta.history_base` names the rollout it continues and where that
file's retained history ends. Discovery records the new rollout as the
session's transcript. Reads follow `history_base` back through each rollout,
verifying the thread id and offsets, and page the retained bytes as one
history, so provider cursors cross rollouts; a compressed `.jsonl.zst`
ancestor is read through a decompressed copy in the user cache directory. A
source, running or starting, accepts the new rollout when its lineage reaches
the rollout the journal last trusted: it journals the retained items it had
not seen and removes the reverted ones it had. A catch-up that reads the
thread back to its start clears the older-history boundary recorded against
the earlier rollout. When the lineage cannot be traced, the source rebuilds
the journal in one transaction from a fresh read of the new rollout, with a
`notice` item saying it was reloaded, removes the rows that read does not
hold, and starts older history at that read's cursor.

Concurrent reads share one source and one pass, and a source that is already
running returns at once. The page never calls a provider's metadata methods. Provider read failures are reported separately
from an empty transcript. Sources preserve the provider's truncation flag and
bound inline bodies; retained body fetches remain session-scoped. Full body
references count toward the journal byte budget. If a full body cannot fit,
the bounded inline preview remains with `truncated: true`,
`truncationReason: "full_body_not_retained"`, and no body reference is
emitted.

The initial-page source has a five-second handoff lease so opening its stream
reuses the same reader instead of fetching and journaling the history twice.

`GET /api/v1/session-metadata?id=<session>` returns independent optional
`context`, `goal`, `model`, and `models` fields, plus an `errors` map when a
category is unavailable. The request has its own three-second deadline.
Metadata failure does not erase session content. Native and browser clients
load this after showing the page and ignore results belonging to a previous
selection. Codex model reads use read-only thread metadata, never resume.

For Claude sessions, metadata also contains optional `claudeRuns` and
`claudeSubagents` arrays. The daemon filters background-job records and
validated local subagent links to the requested session, and pages the
subagents as [Subagents](subagents.md) describes (`claudeSubagentsTotal`,
`subagents=all`). Browser conversation
details and native session details display these observations without
inferring wake times or adding cancellation controls. They are metadata
observations, not session-stream lifecycle events.

The browser and native app consume the shared journal. There is no separate
per-viewer provider stream in the dashboard.

## Journal storage

Tool and event rows are most of the journal, and sessions idle for a week are most of those. Once a day, starting ten minutes after the daemon starts, it compresses `toolResult`, `toolCall` and `event` payloads with zstd, one session at a time, for sessions whose newest row is over 7 days old. `payload_codec` marks each row: 0 plain, 1 zstd. A row zstd doesn't shrink stays plain. Message and text rows always stay plain, because the prompt columns and indexes read them as JSON. Bodies in `session_journal_bodies` are not compressed.

This changes storage only. `scanSessionJournalEntry` decompresses every row it returns, and it is the only way a payload leaves the registry. A sweep changes no `seq`, `position`, `observed_at` or `bytes`, so stream cursors, idleness and retention read as they did: retention still counts the plain size.

`session_journal_state.swept_seq` records how far a sweep has looked, so a session is a candidate only when `swept_seq < next_seq`. Rows compress outside the write transaction, and each update matches on `seq` and `payload_codec=0`, so a row an upsert moved meanwhile is left as written. Writes always store plain rows. An upsert with unchanged content writes nothing, so reopening a session keeps its compressed rows; a rebuild writes everything plain. Any write moves the session's newest row to now, so it waits another 7 days and is compressed once.

Each sweep logs its rows and bytes in `daemon.log` as `journal sweep: …`. A sweep of 59,901 rows, 153 to 62 MB, took 58 s on a 445 MB registry, most of it the pause between sessions.

## Catalog reads

Snapshot assembly reads saved catalog identity and batches aliases and queue
counts. It does not call provider discovery or launch a process for each row.
Background discovery reads configuration once and gathers Claude process
presence in one process-list call. Queue counts include every pending and
in-flight message.

Snapshots accept `scope=running|current|recent|all|archived` (defined in
`projects.md`), `projectId`, and `q`.
Optional `limit` (1–200) returns `nextCursor`; pass it as `cursor` with the same
filters. A changed catalog or snapshot returns `409 catalog_changed` rather
than silently skipping or repeating rows. Cache entries are invalidated by
catalog changes and state-relevant events, not transcript output.

## Sent prompts

`GET /api/v1/prompts` (scope `read`) lists what a person typed into this host's
sessions, newest first, for composer history and prompt search. It takes
`sessionId` (omit it for every session), `q` (a literal substring, at most 200
characters), `limit` (1 to 200, default 50) and `before` (the `nextBefore` of
the previous page). The response is `{"prompts":[{sessionId, itemId, turnId,
ts, text}], "nextBefore"}`; an empty `nextBefore` is the end. `?host=` and
`host::id` session ids are routed like other per-session reads, and each daemon
answers only for its own sessions, so a client searching every computer asks
each host and merges by `ts`.

A prompt is a user message the journal recorded from a person: messages from
peers, task notifications, injected context and continuation summaries are
left out, and so are subagents, delegated sessions and sessions mirrored from
another host. Each user row carries who wrote it. A row recorded as the
person's (`origin` `person`) is listed from any session, including one an agent
started. Claude records the person's typing itself. For Codex, the journal
looks up the `client_id` Codex keeps on each message in the senders Agenthail
records for every message it sends: the person's sends read as `person`, an
agent's or Agenthail's as `peer`. A message no Agenthail send recorded was typed
into Codex itself and reads as `person`, but only from when the host began
recording senders, or, for a session moved here from another host, from when
it arrived by both hosts' clocks (the move carries the source's): the senders
of messages sent before then may be unknown here, so such a message keeps no
origin unless its id names an agent. A row with no origin is
listed only from a session no agent started, and
its text must look typed. A request scans at most 2000 journal
rows; when it stops short of `limit` it returns the cursor it reached, so a
rare `q` match may take several pages.

The prompts come only from the journal, and the journal records a session
only once something reads it: a session page read, a session stream, a
voice call, or a watch or relay that holds it. A session nothing has read
since the journal was added, such as a closed terminal Claude session or an
older Codex thread, has no sent prompts until then.

## Session files

`GET /api/v1/session-files?id=<session>` (scope `read`) lists file and
directory names under the session's working directory for `@` completion in
the composers. It takes `q` (matched with fzf's scorer, case-insensitive) and
`limit` (1 to 200, default 50); with no `q` the shallowest paths come first.
The response is `{"files":[{path, dir}], "truncated"}` with paths relative to
the working directory. `?host=` and `host::id` session ids are routed like
other per-session reads, so the files of a session on a paired host are listed
on that host.

In a git checkout the list is what `git ls-files --cached --others
--exclude-standard` prints, so the checkout's ignore rules apply, plus the
directories those paths imply. Elsewhere it is a walk that skips hidden
directories and `node_modules` and never follows a symbolic link. Either way
the listing stops at 50,000 entries or after 30 seconds and then sets
`truncated`; a stalled git is killed at 30 seconds, while a walk blocked in a
file system call stops only once that call returns. A request waits at most 2
seconds for the listing; if it is still running, the request answers with the
entries found so far and sets `truncated`, and the listing carries on so a
later request gets all of it. A listing is reused for 10 seconds unless the
checkout's git index changes, concurrent requests for one checkout share a
single listing, and only the 8 most recently used checkouts are kept. Only names are returned, never file contents. A session with no
working directory, or one that is not on this computer, answers `404` with
`no_cwd`.

## Session commands

`GET /api/v1/session-commands?id=<id>` (scope `read`, routed like other
per-session reads) lists what a person can run from the session's composer:
`{"commands":[{name, description, argumentHint, insert}], "unavailable"}`.
`insert` is what the composer types, `/name` or `$name`. `unavailable`, when
set, is one line saying why the route a person's message takes runs no
commands, and `commands` is then empty.

Only a person's message runs a command. An agent's or the CLI's message to a
Claude session takes the session's native peer socket, which refuses a message
that starts with a slash.

- **Claude, run by the host.** The commands Claude reported when the session
  started, replaced by each `commands_changed` it sends, without the ones it
  marks terminal-only.
- **Claude, reached over Remote Control or resumed in the host.** What Claude
  offers a session started in the session's folder and config root. The host
  lists a folder by starting Claude there without a prompt, with hooks and MCP
  servers off: no conversation is written and no model is called. The process
  takes a session id starting `00000000-0000-4000-8000-`, and discovery skips
  its session record. Listings run one at a time, are killed after 15 seconds,
  and are cached per folder and config root for 5 minutes; an older listing is
  answered at once while a new one runs. Because MCP servers stay off, MCP
  prompt commands are not listed for these sessions.
- **Claude, reached only over its peer socket.** No commands;
  `unavailable` says they run only with Remote Control.
- **Codex.** The enabled skills for the thread's folder, from `skills/list`,
  each inserted as `$name`. Codex runs no message that starts with a slash, on
  either route.

The session stream carries changes as a `commands` row (`itemId`
`state:commands`, `op` `replace`) with the same `commands` and `unavailable`
fields, omitted when empty. Each row replaces the session's previous one in
the journal, and it is not a timeline item.
