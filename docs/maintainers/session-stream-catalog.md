# Session stream and catalog design

## Scope

This design replaces provider reads made by session-detail and live-stream
viewers with an Agenthail-owned, per-session journal. It also separates the
saved session catalog from live provider discovery. Task orchestration, external
control-plane protocols and automatic replay of uncertain actions are outside this
change.

## Contracts

`GET /api/v1/snapshot` reads only the registry. It accepts `scope`, `projectId`
and `q` filters plus a stable page cursor. Instead of `projectId` it takes
`cwd`, an absolute folder, and lists the project a session working there would
join; a folder no added project holds is `404 not_found`. `agenthail list
--cwd` sends it, and returns saved rows plus
`hostEpoch` and `catalogSeq`, captured in the same registry read transaction.
Each row retains the existing session summary fields and adds
`project` (`id`, `localId`, `displayName`, `rootPath`, `kind`, `added`, and
`key` and `repository` when it has a key), `checkout`
(`id`, `path`, `branch` or `detachedHead`, `isMain`, and `dirty`), and
`freshness` (`generation`, `observedAt`, and `stale`). A Claude branch adds
`forkedFrom`, the session it was branched from. A session another agent
started adds `startedBy`, that agent's host-qualified session id. A session
the person started, a project's coordinator itself and a session the daemon
runs have none.

A request with no query parameters is answered from the daemon's cached
snapshot while that snapshot is current, and carries an `ETag` naming it. A
client that sends the tag back in `If-None-Match` gets `304 Not Modified`
with no body while the cache still holds that snapshot. Filtered, paged and
`fresh=1` requests on the unscoped path carry no tag. Explicit-scope views have their own ETag binding revision and page size.

JSON answers of 1 KB or more and every event stream under `/api/`, and on the
daemon's own page ports, are gzipped for a client that sends
`Accept-Encoding: gzip`. Each stream flush also flushes the compressor, so an
event never waits for the next one. A compressed answer carries the weak form
of its ETag (`W/"..."`), and `If-None-Match` accepts either form. A client on
the same computer, one on loopback with no `X-Forwarded-For`, gets plain bytes.
Downloads, `/mcp` and proxied app pages are never compressed here.

Explicit `scope` requests use the [canonical session presentation contract](session-presentation-design.md), whose rows carry `freshness` as `generation` and `stale` without `observedAt`: five scopes, family pages, filtered family/session counts, project collapse IDs, and display text plus locale-formatable UTC instants. Use the returned revision with member hydration; a changed revision returns `catalog_changed` (409). CLI `list` drains these pages and fails without partial stdout if a revision changes. Unscoped snapshots and existing `parentId` child pages remain on the previous contract until dashboard/native migration; federation must keep its complete reconciliation set.

The owning host resolves `project` from the session's working directory: the
deepest added project holding the folder, read in a worktree as the same
folder of the main checkout, else the repository's implicit project at its
main checkout, else none (see `projects.md`). A directory that no longer
exists resolves from its nearest existing ancestor, so a session keeps its
project after its worktree is removed. A Git failure other than "not a
repository" keeps the session's last known project and records
`unavailableReason`; it never moves the session to another project. A
mirrored row keeps a project `id` that is a key and qualifies its `localId`,
and an `id` without a key, with its host like the session id. A
surface discoverer performs provider `List` calls in the background and emits
full-row `session.upserted`, `session.removed`, `session.unavailable`, and
`surface.health` catalog deltas. A status pass publishes a session's busy or
idle transition from its local status files within about a second, between
discovery passes (see `catalog-bounded-freshness.md`). A proven delivery problem is an ask of origin
`delivery`, raised in the same transaction as the delivery failure and shown as
the row's `ask` (see `asks.md#delivery-problems`). Every queue mutation that changes a
session's pending or in-flight count (enqueue, drain, cancel, retry, dead
letter) commits a `session.queue` event with `sessionId` and the
new `queueCount` in the same transaction, so `catalogSeq` moves with the paging
membership that reads the live queue and stale page cursors are rejected.
Clients update the known row's `queueCount` and presence (`current` and
`currentReason`) from it and ignore it for unknown sessions; the following
background projection pass also emits a full-row `session.upserted`. The registry
validates the queue count inside the projection transaction before persisting
that full-row event; if the producer's count is stale, the daemon rebuilds the
row from the transaction's count before retrying. A failed discovery records
freshness/health without changing presence rows. A successful omission must
meet the configured removal threshold before producing `session.removed`.

The Mac and iPhone apps read the catalog stream off the main thread into a
buffer for that connection, and apply everything it holds as one snapshot
change per run-loop turn, so a burst of events costs one redraw rather than one
each. A buffer past 2,000 events, a `stream_gap`, or a new catalog epoch drops
the buffer and reloads a fresh snapshot; the stream resumes after it. A
snapshot older than the events already applied keeps the app's sessions,
surfaces and delivery problems.

## Runtime launchers

Each catalog session may include `runtime`:

```json
{"launcher":"cmux","location":{"workspace":"...","surface":"..."},"focusable":true}
```

The launcher is one of `cmux`, `tmux`, `claude-bg`, `codex-app-server`,
`claude-sdk`, or `external`. cmux locations use `workspace` and `surface`;
tmux locations use `session` and `pane`. A location is focusable only after
the authoritative launcher `Locate` path correlates the discovered Agenthail
session. Persisted locations are revalidated before focus, so stale panes or
reused process IDs are never focused. `claude-sdk` sessions run in the Claude
host and have no focusable location.

`GET /api/v1/session-options` also returns `launchers` with `{id,label,agents,
available,detail}`. Explicit `session-create` launcher requests return the
terminal result `{ok,launcher,location,sessionId?}` only after discovery
correlation. An omitted launcher preserves the existing creation path.

`GET /api/v1/session?id=<id>` returns a bounded page from the session journal.
When `id` is not a session ID, an exact, case-sensitive handle (with or
without `@`) is accepted, matching CLI target resolution; the response always carries the resolved session ID.
`GET /api/v1/session-stream?id=<id>&after=<sessionSeq>` is an SSE view over the
same journal. `Last-Event-ID` is accepted as the same per-session cursor.
Replay emits entries strictly after the cursor. When retention cannot satisfy a
cursor, the endpoint returns the typed `stream_gap` response so a client can
reload a bounded page. The journal records the highest sequence a trim or
rebuild removed; a cursor below it gets the gap, since a trim removes the
oldest places and an upserted row keeps its place under a newer sequence. Session sequence numbers are never catalog sequence
numbers. A mutation of an existing provider key receives a new session
sequence, so a reconnect after its prior version replays the latest value.

Each session event has `itemId`, optional `providerKey`, mutation `version`,
operation (`upsert`, `remove`, or `phase`), `kind`, optional `turnId`
and `ts`, bounded `body`, `truncated`, optional `truncationReason`, and optional `bodyRef`. A body
reference is opaque, bound to the authenticated session, range-limited and
expires with journal retention; it never names a host path.

`GET /api/v1/session-stream-body?id=<session>&ref=<bodyRef>&start=<byte>[&end=<byte>][&version=<n>]`
returns `{sessionId, bodyRef, version, start, end, total, body, truncated}`:
the bytes from `start` up to `end`, cut back to whole UTF-8 characters. A range
is at most 256 KiB, which is also what a read without `end` returns; a larger
one is `400 invalid_range`. An Agenthail from before that cap allows 16 KiB, so
a reader that leaves out `end` and continues from the returned `end` while
`truncated` is true reads any body from either.

`version` belongs to the body, not to the item: a client sends the version its
first body read returned, never the `version` of the stream event or item that
carried the reference. For a body kept beside its row it is the session
sequence of the body's last whole write, read in the same transaction as the
range. For a shortened tool result (below) it is taken from the text, so a
change to only the row's other fields keeps it. A rewrite of the body
gives it a new version, even when the new body has the same length and the
same first bytes; appending to its tail keeps the version, because the bytes
already read do not change. A ranged reader passes the version of its first
read as `version` on the next ones; once the body has been rewritten, the read
is refused with `409 body_rewritten`, carrying the current `version` and
`total` beside the error, and the reader starts again from `start=0`. A
malformed `version` is `400 invalid_version`, an unknown or expired reference
`404 body_unavailable`, and a bad range `400 invalid_range`. The endpoint is
routed to the session's host, so the same holds for a session on a paired host.
A paired host running an Agenthail from before body versions ignores `version`
and answers without one; a reader then reads that body unpinned, as before.

### Shortened tool results

`resultLimit=<bytes>` on `/api/v1/session` and `/api/v1/session-stream` sends at
most that many bytes of each `toolResult`, cut back to whole UTF-8 characters,
with `truncated` true and a `bodyRef` that reads the full text. Every other kind
is sent as without it, and so is a result that fits. The page holds the same
items and cursors either way, and its own `truncated` does not count these
cuts. A stream event is shortened in both `data` and `item`, and a tool result
that grows is sent as a whole `item` event each time, never as an `append`.
Without the parameter nothing changes. A value that is not a whole number of at
least 1 is `400 invalid_result_limit`.

The reference is opaque; put it in the query URL-encoded. It names the item, so
it reads the text the item holds now: after a rewrite the new text under a new
`version`, and once the item is removed, trimmed from the journal or missing
from a rebuilt one, `404 body_unavailable`. A result on an older page read from
provider history is read from that history again; `503 body_unreadable` means
the history could not be read just now. A result whose full text was never kept
has no reference and is sent as stored, whatever its length.

The host that owns the session applies the limit. One running an Agenthail from
before it ignores the parameter and sends results as without it.

### Context figure

A session's context usage is one journal row, `state:context`, sent as an item
of kind `context` whose `context` holds the same figure
`/api/v1/session-metadata` returns: both come from the surface's
`ContextUsage`. The source reads it again with the session's current record
before it writes the row, and writes nothing when the figure equals the stored
one. A new `updatedAt` alone is not a change, so an idle session, a reconnect
or a restart sends nothing. A long turn updates the row in place, about once
per model request.

Claude's stream reads the figure when it opens, which catches a change made
while nothing followed the session, and after each pass that found new transcript
records, a compaction's boundary included, and when the host listing already in
memory shows a new window or autocompact report, which Claude gives only after
a turn's last record. The read runs beside the stream's loop, because asking a
host that does not answer can take five seconds. It covers the main
conversation only: records marked `isSidechain` belong to a subagent and are
skipped.

A source failure
(provider stream or seed error, or a rejected journal write) is a typed
`source-error` reset with a bounded `reason`, not a removal. A rejected write
does not advance that item's provider cursor or body state, so a replay of the
same provider cursor is persisted. A provider absence or partial read never deletes
historical journal content.

Claude records prompts it injected on the user's behalf as user-role records
with an `origin.kind`. Only `human` prompts, and legacy records with no origin
that are not a task notification envelope, are user messages. The others carry
`origin` on the session event and timeline item:

- `task-notification`: `kind` `event`, `role` `system`, `body` the summary,
  `status` the task status, `callId` the tool use that started the task. The
  item ID is `task-notification:<task-id>:<status>:<digest>`, where the
  digest tells apart notifications of one task with the same status.
- `peer`: `kind` `message`, `role` `peer`, `sender` the sending agent's name,
  `body` the message without its envelope. The item ID is `peer:<msg_id>`.
- `auto-continuation` and any other origin: `kind` `event`, `role` `system`.

A notification or peer message queued into a running turn is also recorded as
a `queued_command` attachment. Both copies share the item ID above, so the
journal and timeline pages show it once. A person's prompt absorbed into a
running turn is recorded only as the attachment, with no user record after it,
so it renders from the attachment as a `user` message at the attachment's
time. Turn and exchange boundaries are unchanged, so delivery reconciliation
still sees every injected prompt as the turn's input.

Body range reads use byte offsets with UTF-8 boundaries: `start` must begin at
a code-point boundary, while `end` is reduced to the preceding boundary when
needed. The response's `end` is the actual returned byte offset, so clients can
concatenate successive ranges without splitting a code point.

Catalog event envelopes are `{stream:"catalog",seq,type,data}` and session event
envelopes are `{stream:"session",sessionId,seq,type,data}`. Their cursors are
separate. A catalog stream, a paired host's included, follows the catalog
journal from its own cursor: catalog writers wake it once their transaction
commits, and it reads the committed events after its cursor in pages, so a
reader slow to take a burst catches up instead of being disconnected. App and
dashboard streams wait 200 ms after a wake before they read, so commits that come
close together arrive as one batch, and send only the last `session.upserted` of
each session in a batch, under its own `seq`; every other event is sent, in
order. A paired host's stream sends every event, because the host announces each
finished turn from its upsert, and reads at once unless it read in the last
200 ms, so a change waits only once on its way to a client of the other host.
`seq` always increases but can skip numbers, so clients compare it with their
cursor and never expect the next number.

The journal keeps its newest 4,096 events whole. Past those it keeps one
`session.upserted` per session, the last, and every event of any other type, and
drops both once they are 72 hours old, at most 64 per append. The queue's
triggers write events without trimming; the next append trims past them.
`catalog_state.events_expired_seq` is the last sequence dropped by age: a cursor
below it receives `stream_gap`, and the stream ends for a reader that falls
behind it. `catalog_state.events_collapsed_seq` is the last sequence checked for
replaced upserts: a watcher in the daemon that is behind it treats what it missed
as a change, since the upsert that said so may be gone. The following shapes are
canonical:

```json
{"stream":"catalog","seq":41,"type":"session.upserted","data":{"session":{"id":"s1","surface":"codex","name":"Build","status":"busy","lastActive":"2026-10-03T12:00:00Z","project":{"id":"project-1","displayName":"agenthail","rootPath":"/repo","kind":"git"},"checkout":{"id":"checkout-1","path":"/repo/.worktrees/api","branch":"feat/api","isMain":false,"dirty":true},"freshness":{"generation":7,"observedAt":"2026-10-03T12:00:00Z","stale":false}}}}
{"stream":"session","sessionId":"s1","seq":9,"type":"item","data":{"itemId":"m1","providerKey":"m1","version":6,"op":"upsert","kind":"text","turnId":"u1","ts":"2026-10-03T12:00:02Z","body":"answer","truncated":false}}
```

## Session source lifecycle

A `SessionSource` is the only component allowed to read provider session
content for its session. It normalizes provider output, appends journal events
in sequence order, and wakes its followers. Codex Desktop
content is read from its local JSONL transcript as one incremental source: the
seed ends at the last complete newline, and the live tail starts at that exact
byte offset. Seed and tail use the same record parser and stable item keys,
including durable offset-based attachment references; an incomplete final line
is left for the tail. Codex managed app-server sessions use their separate
native transport path. The Desktop content stream does not use renderer event
records or a renderer cursor as a second content source. Claude transcript
records use immutable record identity, not a mutable text hash. Provider keys remain absent where a
source cannot prove identity or correlate an effect. The source is held while
any viewer subscribes, a relay/route watches the session, a managed turn is
active, delivery reconciliation is pending, or a voice call is active.
It may become cold only when all holders are gone; a cold read reacquires it.

A follower, a session stream or a voice call's target stream, keeps its own
cursor and reads the journal rows after it each time the source wakes it.
Wakes coalesce, so a follower that is slow to read a burst finds the rows in
the journal when it next reads; a row upserted while it waits arrives once, in
its latest state. The journal has count and byte retention limits. A follower
whose cursor falls behind what the journal retains ends: a session stream
closes, and a voice call's stream reports a source error. Restart preserves the
journal; a reconnect either replays without duplicates or receives
`stream_gap`.

## iOS behavior

The catalog event stream uses the catalog cursor. An open-session view uses its
own session stream cursor, reconnects after foregrounding, and reloads its
bounded journal page after a typed gap. It does not poll session content while
idle. Older activity remains a bounded, cursor-paged journal read. If retention
has pruned the requested cursor, the page returns typed `history_gap` with the
retained sequence bounds so the client can reload from the retained window.

## Error and authorization behavior

Missing sessions return `404`; unavailable session content returns a typed
availability error without synthesizing history. Every stream validates the
initial device scope and rechecks it before writing events or keepalives; a
revoked device stream closes. Each stream writes a `: connected` comment as soon as it opens, before any replay, because clients such as URLSession return a streaming response only once body bytes arrive. The implementation records uncertain provider
effects for reconciliation but never blindly retries external actions.

## Ended Claude sessions

Claude's listing holds only running processes, so an omission means the process
ended, not that the conversation is gone. A session that drops out of the
listing goes offline on its first miss and stays in the catalog. It is removed
only when its transcript is gone. A missing config root does not count, so an
unmounted volume keeps its sessions. Codex's complete sweep lists every thread
Codex holds, so an omission there still removes the row.

- Each pass stats only rows reaching the miss threshold. Rows already kept are
  checked once an hour.
- A local lead with a resumable conversation always has a row, and that row is
  current with the reason `lead`.
- The hourly check also restores sessions with no row whose transcript is still
  there, however old, 25 per pass at most, newest first. An old one retires
  straight to history.
- Before restoring, the hourly check records the conversations in every config
  root that no session row names, so All lists every Claude conversation the way
  it lists every Codex thread. A transcript's first `entrypoint` record says what
  started it. A transcript is recorded unless that record is missing, is a
  sidechain, or names a scripted run (`sdk-cli`, `sdk-ts`, `sdk-py`, any `sdk-*`).
  A conversation Agenthail started is already a session row, so this rule never
  decides it. Each new row is ended, takes its working directory from that
  record, and is never written over a row that exists. An id with transcripts in
  more than one place is skipped, as discovery skips it. A transcript's
  entrypoint is read once; one without an entrypoint yet is read again only when
  it changes.
- A scripted run Agenthail didn't start (`sessions.entrypoint` is `sdk-cli` or
  `sdk-py`, with no `session_origins` row) is kept as a session but never listed
  or found by search, a name or working-directory target, or an id-fragment
  suggestion. One SQL predicate decides this for the catalog, the restore,
  search and target matching. A live process takes its entrypoint from its session
  record and is registered but not published. The hourly check records the
  entrypoint of every row that lacks one from its transcript, within the restore
  budget, and queues the hidden rows that still have a catalog row; each pass
  removes up to 500 of them in one transaction. A session row Agenthail started,
  and any `sdk-ts` session row, stays listed: Agenthail's own Claude host runs Claude
  through the TypeScript Agent SDK, so its conversations report `sdk-ts`, and not every one
  has an origin row. A scripted `sdk-ts` run stays listed but is never judged, so it never
  waits on anyone (see turn-judge.md). This applies to rows that exist:
  a transcript no row names is still recorded only when it isn't `sdk-*`, since
  every run Agenthail starts already has a row. A hidden run is still reached by
  its full id or a unique id prefix.

A session has ended when its runtime no longer holds it: a Claude process
that exited, or a Codex thread no runtime has loaded (`sessions.ended`). A send
resumes an ended session, so ending changes no delivery. An ended row more than
a day old with nothing making it current gets `catalog_sessions.retired`, once
the pass that owns its surface still lists or keeps it; a paired host's row
retires on any pass. A subagent retires only once its parent has, so no
unretired row loses part of its rollup, and a retired row coming back brings its
whole family back. Retired rows are history, so
the current listing, the stream, the unpaged snapshot and the `current`, `recent`
and `running` scopes read past it through a partial index, and their cost does
not grow with history. Only `all`, `archived`, a search and a paired host's first
sync read retired rows. The session view still counts them for the All tab,
recounting only when a retired row or the archive changes. Presence reads a
retired row that has a queued message, a lead's name, attention, a usage-limit
stop or a failed send, and reads them all when the archive changes. A row leaves
history when its session is held again, its parent changes, the row becomes
current, or the session shows newer activity; any other change keeps it retired.
That holds for a paired host's row too: the host sending an ended row again
keeps it retired here. A host retires only rows it holds ended and not current,
so a row it lists in `retiredIds` on a sync is ended and retired here as well,
which corrects a copy mirrored before the host ended it. Views that render a
paired host's row from its stored projection (the `all` page and the session
view) take `ended` from the session row, as they take its status, so the
correction shows without the host sending the row again; `sessions.ended` is a
watched presentation input, so the view's cache key moves with it.

A discovery pass rewrites only the rows its surface lists, and presence only a
row's presence, so a change to a row neither reaches (a worktree settled or
removed, a pull request, a pin, a snooze, a name or alias, a starter, a move or
a read mark on an archived, unlisted or retired session) would show in the
snapshot but never on the stream. Each presentation input keyed by a session
therefore also queues that session in `catalog_row_changes`, from the same
trigger that moves the presentation version; `sessions` queues only for its
name, pin and snooze columns. At the end of every discovery pass, which each of
those actions already asks for, the daemon restates only the queued rows
(`restateChangedRows`): under the session's lock it rebuilds the row from its
stored projection with its current metadata, name, alias and catalog view, and
writes it with the projection compare-and-set, which appends `session.upserted`
when the row changed. The stream sends that as the row while it is current, and
as `session.removed` with reason `unlisted` once it is retired. The dashboard
and the apps update a held row in place on an upsert, rereading their listings
only when its placement changed, and reread their listings, the project's
Worktrees included, on any removal of a row they hold. An entry is cleared by its sequence number, so a row
queued again during the restate stays queued, and a row another writer changed
meanwhile is restated on the next pass. A pass with nothing queued costs one
read. Archive changes reach retired rows through presence, and a project's
identity through re-identification, which reads every row.

Every reader of a whole session selects one column list (`sessionColumnsSQL`),
and the catalog's rows, its pages, the active sessions, a host's mirror snapshot
and the mirrored rows read back here all add their catalog columns to it, so a
column such as `ended` reaches all of them or none. The session upsert and the
check for whether a pass would change a stored session are both generated from
one table of columns and their update rules (`sessionWriteColumns`): a pass
writes a row only when its projection would change or the upsert would change a
column of its session, so a managed Codex thread whose discovered source
differs from the one it keeps is not rewritten on every pass, and a change only
to `ended` or a subagent column is not skipped.

## Behavioral checks

- Three viewers of one session cause one upstream reader.
- A busy journal cannot evict a quiet session's replay tail.
- Restart yields replay or a typed gap, never silent loss or duplicate replay.
- Snapshot performs zero provider calls, including during discovery.
- A failed discovery leaves prior catalog rows present and marks freshness.
- An idle open phone session performs no periodic content reads.
- Revoked authorization closes catalog and session streams.
