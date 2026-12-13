# Projects, scopes and archive

The daemon that owns a session decides its project, its scope flags and
whether it is archived. Every surface (API, CLI, web, Mac, iOS) reads those
values from the catalog and never derives them from a path.

## Projects are folders you add

A project is a folder added on a host with `project-add` (`agenthail project
add <path> [--name <title>]`). Each host keeps its own list in its registry.
The folder can be anywhere, including a folder inside a Git repository, such as
`apps/web` in a monorepo.

- `project-add` takes `path`, an optional `title`, and `host` to add the
  folder on a paired host. A folder the host does not have is refused with
  `400` and code `folder_not_found`.
- A folder belongs to at most one project on a host. Adding it again changes
  nothing and answers with its project and `created: false`; a different
  title is not applied (rename it instead).
- A folder in a linked worktree is added at the same place in the main
  checkout. The project then holds that folder in every worktree, and adding
  it from another worktree is the same folder. Two exceptions, described in
  [worktree-projects.md](worktree-projects.md): the root of a linked worktree
  of a repository with a main checkout is added as it is, as a project of its
  own on this host, and a folder inside such a worktree project is added at
  its own path.
- The title defaults to the folder's name.
- `project-remove` (`agenthail project remove <name|id|folder>`) removes an
  added project. Its sessions move to the next project that holds them; no
  session is stopped or changed.
- `project-rename` (`agenthail project rename <name|id|folder> <new name>`)
  takes `projectId` and `title` (1 to 120 characters) and sets the title of
  every added checkout the id names, forwarded to paired hosts like archive,
  so one project has one name on every host. A project with no added checkout
  anywhere has no name of its own and is refused with `409`
  `project_not_added`; a host with only an implicit checkout of it is skipped.
- Project actions refuse with a typed error (`{"error":{"code","message"}}`):
  `invalid_request`, `folder_not_found`, `project_not_found`,
  `project_not_added`, `project_ambiguous`, `project_linked`,
  `project_not_linked`, `project_history`, `project_keyed`,
  `project_joined`, `project_not_joined`, `host_not_found`,
  `host_unreachable`, `host_incompatible`.

## Which project a session belongs to

The host that owns a session resolves its `project` from its working
directory (see `session-stream-catalog.md` for the row fields):

0. A folder inside an added worktree project belongs to the deepest added
   project inside that worktree project that holds it, without translation
   (see [worktree-projects.md](worktree-projects.md)). Worktree projects take
   no part in the steps below.
1. In a Git repository, the folder is translated to the same place in the main
   checkout: the checkout's path relative to its own root, joined to the main
   checkout root. The worktree and branch stay on the row as `checkout`.
2. The session belongs to the deepest added project that holds the folder or
   its translation. A session in a worktree of `merchantry` working in
   `apps/web` lands in the `apps/web` project even though that project was
   added in the main checkout.
3. Otherwise, a session in a Git repository belongs to the repository's
   implicit project at its main checkout root (`added` false), named after the
   repository. Every repository groups its sessions with nothing added, and an
   added project inside it takes its sessions from it.
4. Otherwise the session has no project. Home, scratch and temporary folders
   outside Git stay out of projects.

A directory that no longer exists resolves from its nearest existing ancestor,
so a session keeps its project after its worktree is removed. A Git failure
other than "not a repository" keeps the last known project.

## Identity across hosts

A project inside a repository with a remote has a `key` that names it on every
host:

- `repo:<canonical remote>` at the repository root, and
  `repo:<canonical remote>::<folder>` for a folder inside it, such as
  `repo:github.com/example/merchantry::apps/web`.
- The canonical remote is the URL lowercased to `host/path`, without its
  scheme, user, port, `.git` suffix and trailing `/`. The https, ssh and scp
  spellings of one repository match.
- The remote is `origin`, else the first remote by name. A local remote (a
  path, `.`, or a `file:` URL) names a place on one machine and is skipped.
  t3code, the model this follows, prefers `upstream` over `origin`. We do not:
  `upstream` is added by hand, usually on one machine only, so preferring it
  would split one project between a checkout that has it and a plain clone
  that does not. It would also put a fork in the same project as every other
  clone of its upstream, which is wrong for a project's coordinator.

A project without a repository key gets a shared key, `shared:<uuid>`, when a
folder on another host joins it (see [Joining a folder on another
computer](#joining-a-folder-on-another-computer)). The uuid is random and made
once, by the host that holds the project, so the key never changes: renaming
the project changes its title on every checkout and leaves the key as it is.
Every place that treats a repository key as the same project on every host
(mirrored rows, coordinators and lead moves, links, settings, rename and
archive forwarding, the ledger key) treats a shared key the same way, through
one check, `hosts.ProjectKey`.

The project's `id` is its `key` when it has one, so the same folder of the same
repository is one project on every paired host. `repository` carries
`canonicalKey`, `remoteName`, `remoteUrl` and `name`. A project without a key
(a repository without a remote, or a folder outside Git) belongs to its host:
its `id` is its `localId`, and a mirrored row qualifies it as `host::localId`.
`localId` is the host's own id for the project: `p-<uuid>` for an added project
and `implicit:<main checkout root>` for an implicit one. Coordinators and
project channels are keyed by the project `id`. `#<name>` addresses a project
by its `id` or display name. A display name several projects share is
refused, and so is a name that is both a stored channel and a project. A
channel cannot be created or renamed to a project's name. See
[hosts](hosts.md#relays-and-channels-across-hosts).

A changed remote moves a project to its new key on the next catalog pass,
with everything kept under the old key: its ledger, its lead and lead
history, its links and its archive state. Each host remembers the key it
last saw for each repository folder (`repository_keys`), and the move is one
registry transaction. The host records the move (`project_moves`), so a
checkout that still names the old remote resolves to the new key, and naming
the old remote again moves the project back. Moves between repository keys
reach paired hosts like links do, in the snapshot's `projectMoves` and the
`project.moved` catalog event. A replica of a shared ledger that saw the move
first hands it to the ledger's owner (`/api/v1/ledger/sync/moves`) before it
confirms the new key there.

A move is refused when both keys already keep a ledger, or both have a lead,
because two histories cannot be merged. Nothing moves; `agenthail doctor`
and the ledger board of either key name the history that stayed behind, and
the refusal clears when the folder names its old remote again.

An added project whose folder gains its first remote takes the key in the
same transaction that carries what it kept under its `p-<uuid>` id: its lead
and lead history, its settings, its links and its tile. Its ledger stays
under `project:p-<uuid>`, which its `ledgerKey` keeps naming. When the key
already has a lead on this host, the project keeps its own id and nothing
moves; the refusal is recorded like a refused move and the project's
snapshot row carries it as `moveRefused` (`{from, to, reason, at}`), which
the dashboard and `agenthail project list` show. A host publishes the
refusals of projects only it names in the snapshot's `projectMoveRefusals`
and, whenever one is recorded or cleared, the whole list in a
`project.move_refusals` catalog event; a paired host sets them on its
`host::p-<uuid>` row. The next catalog pass after
one of the two leads is cleared takes the key. A folder whose remote is
removed keeps the last key it had, so its project and what it holds stay
put.

A repository's main checkout that no added project holds follows the same
rules. The first time a host sees a key for that folder, what its
`implicit:<root>` project held (its lead and lead history, settings, links
and tile; its archive state stays with the folder) moves to the key, or the
refusal is recorded and the lead's project stays listed with `moveRefused`
until the clash clears. Each catalog pass reads the remote of every local
lead's folder, re-running git only when its config or history files change,
so a lead with no sessions follows too. `repository_keys` keeps the
repository's root commits next to the key, and a folder without a remote
keeps the last key only while its root commits match: an empty repository,
or another repository initialised or cloned at that path, is a project of
its own. On upgrade, a lead still held under `implicit:<root>` for a folder
with a recorded key moves to that key; one refused because the repository
has its own lead forgets the folder's key, so the folder is read again as a
first key once the clash clears.

## Joining a folder on another computer

A folder that has no repository key, such as a linked worktree project or a
clone whose only remote is a path on its machine, belongs to its host. Joining
puts it into an existing project, so folders on several hosts are one project
with one key, one lead, who may run on any of them, and one ledger.

- `project-add` with `join` (`agenthail project add <path> [--host <host>]
  --join <name|id|path>`) joins the folder `path`, on `host` or this host, to
  the project `join` names: an id the project list gives it, a paired host's
  `host::<id>`, or its key. The action runs on the host it is asked on, which
  is not routed by `host`; it calls the two hosts involved in turn.
  1. The host holding the project answers `project-share`: if the project has
     no key yet, it records the shared key on its added checkout, marked
     `joined`, and moves what the project kept under its own id, its lead
     and their history, settings, links, tile and ledger, to the key in one
     registry transaction (`JoinProjectKey`), announcing a moved lead as a
     `coordinator.changed` event. It answers the key, the project's title
     and the host keeping its ledger: itself, or the owner it already
     replicates.
  2. The folder's host answers `project-join` with that key: it makes its
     ledger of the key a replica of that host's (the two-phase owner
     assignment of `agenthail ledger owner`), then records the folder as an
     added checkout with the key and the project's title, marked `joined`,
     so the repository refresh never replaces the key. A folder it already
     added without a key gains the key in place.
  Both `project-share` and `project-join` are accepted only from a paired
  host. A host from before joins refuses them as unknown, which answers
  `409 host_incompatible`.
- The answer is the joined checkout's project with `created`, as for
  `project-add`. Joining a folder that is already a checkout of the project
  answers `created: false`.
- Sessions in the folder belong to the project from the next catalog pass;
  nothing is stopped. Their `@lead` reaches the project's lead on whichever
  host runs it, and a lead of a shared key can move with its session to
  another host, as a repository project's lead can.
- A paired host that is not one of the two learns the key from the rows and
  snapshot it already mirrors when it next reads them; nothing is stored for
  it.
- The join needs both hosts. When the folder's host cannot be reached the join
  is refused (`502 host_unreachable`) and that host is unchanged; the project
  may already have its shared key, which changes nothing the person sees. A
  joined host that later goes offline keeps the key, and its checkout shows it
  unavailable, as for a repository's checkout.

A join is refused, with nothing changed on the folder's host, when:

- the folder is in a repository with a remote (`409 project_keyed`): it is
  already one project on every host by its repository, and `project link`
  joins two of those;
- the folder is already joined to another project (`409 project_joined`):
  unjoin it first;
- the folder's own project, the added one or the implicit project it
  supersedes, has its own lead, ledger or ledger grants (`409
  project_history`), as for a link: join the other way round, adding the
  other folder to this one's project, since two histories cannot be merged;
- the project's own ledger is a replica of another host's, or both sides keep
  a ledger (`409 project_history`);
- the folder's host has not paired with the host keeping the ledger (`409
  host_not_found`), or that host refuses the replica.

`project-unjoin` (`agenthail project unjoin <name|id|path> [--host <host>]`)
takes `projectId`, a joined checkout's id (host-qualified for a paired host's)
or the key when this host has one joined folder of it. The checkout drops the
key and is a project of its own again under its own id, with no lead and no
ledger; its sessions follow on the next catalog pass. The project keeps its
key, lead and ledger on its other checkouts; a lead is held by the project's
key, so a lead whose session works in the unjoined folder stays the project's
lead. Folders not joined are refused with `409
project_not_joined`. Unjoining is the person's: an agent asks.

`project-remove` of a joined checkout removes that host's folder only. Its
lead is not handed to the project its folder falls back to; the key, lead and
ledger stay with the project's other checkouts.

## Project settings

A project setting is a named value every host holding the project agrees on.
The settings are:

- `mcp` (`on`, the default, or `off`), which keeps the Agenthail tools from the
  project's sessions that Agenthail did not start (see [mcp.md](mcp.md)).
- `worktree-base` (`agenthail project worktree-base <project> <ref>|--clear`),
  the ref a session started in its own worktree without a `base` starts from,
  such as `origin/main`; empty, the default, starts from the spawning folder's
  `HEAD`. See [work-record.md](work-record.md).
- `worktree-prefix` (`agenthail project worktree-prefix <project> <prefix>|--clear`),
  which starts the branch of such a session given no branch name in place of
  `ah/`.
- `rules` (`agenthail project rules <project> [--file <md>|- | --clear]`), the
  project's standing rules, UTF-8 text of at most 4096 bytes, empty for none,
  that every session in the project is given
  ([agent-card.md](agent-card.md#project-rules)). Without `--file` or
  `--clear` the command shows them.

The two worktree settings take any text a ref name may hold, and an empty
value clears them. The dashboard sets them from a project's menu (Worktrees…).
The daemon trims the rules text and records who set it in the record's
`changedBy`, worded once on the host that set it: empty for the person,
`the project's lead, @<name>` when the calling session (the MCP caller, or the
CLI's `sourceSessionId`) leads that same project, else the session's name.
Setting any of them is gated like any `project-setting`: a lead may set its
own project's, and a worker, or a lead of another project, asks the person.

- `project-setting` (`agenthail project mcp <project> on|off`) is a
  `POST /api/v1/actions` action, so every front end sends the same body:

  ```json
  {"action": "project-setting", "projectId": "repo:github.com/example/app", "setting": "mcp", "value": "off"}
  ```

  `projectId` is a project row's `id`. The reply is
  `{"ok": true, "setting": {"project": "...", "name": "mcp", "value": "off"}}`.
  It is refused with `400 invalid_request` when `projectId` is missing, when
  the setting has no such value, or when the id is a folder of another host
  (`<host>::implicit:...`), which only that host can set; and with
  `409 project_linked` when the project is linked into another, since a linked
  project follows its survivor's settings and the setting goes there.
- A client reads the current value from the snapshot's project rows: each row
  in `projects` carries `mcp`, `on` or `off`, `worktreeBase` and
  `worktreePrefix` when set (`agenthail project list` shows them too), and
  `rules` (`{"text", "changedBy", "changedAt", "host"}`, `host` the name of the
  host they were set on) when the project has rules. The snapshot's `projectSettings`
  list is what paired hosts adopt and holds only keyed projects' records.
- Settings are stored in `project_settings`, one record per project and
  setting, so two hosts changing different settings never overwrite each other.
  Of two records for one setting the later `changedAt` wins, the origin host id
  breaking a tie, and a host writing a record dates it past the one it replaces.
- A keyed project's settings reach every paired host the way links do: the
  snapshot carries `projectSettings`, the `project.setting` catalog event
  carries each change, and a host adopts a record newer than its own. A
  setting of a host's own folder stays on that host. A project move carries
  the old key's settings to the new key, except one the new key already has.

## Tile order

The person's order of the project tiles, and which are pinned, is kept by a
daemon so every app showing that daemon's projects shows the same row. It lives
on the computer each app talks to first: the Mac app's own computer, the
phone's first paired computer, and the computer serving the web dashboard. A
paired host's daemon keeps its own order for its own dashboard; orders are not
shared between hosts.

- The snapshot (the base snapshot too) carries
  `"tileOrder": {"order": [...], "pinned": [...], "revision": 3}`. `order` and
  `pinned` are project ids as that daemon names them; a paired host's folder
  is `<host>::implicit:...`. Ids the daemon does not know are kept. Revision
  `0` with empty lists means no app has written one yet.
- `PUT /api/v1/projects/tiles` with `{"order": [...], "pinned": [...], "revision": 3}`
  replaces both lists when `revision` is the current one, needs the `control`
  scope, and answers `{"tileOrder": {...}}` with the next revision. Against an
  older revision it answers `409 conflict` with the current `tileOrder`. An
  app holding a change the person made sends its whole order again once,
  against that revision, so the later write wins; a second 409 makes it take
  the daemon's order. `revision` is required. A write publishes `state.changed` with
  `"source": "tiles"`, and `GET` returns the current order.
- Each app keeps the last order it read and applies a change at once. A change
  made while the daemon cannot be reached is sent when it answers again, and
  the later write wins. Until the daemon holds an order, every app shows
  its own activity ranking and writes nothing. The daemon's first order is
  the Mac's existing one, sent when the Mac first finds none, or the first
  change a person makes in any app, which records the order that app showed
  with that change. A Mac whose first order is refused because another app
  wrote one first takes that one instead. A pin is sent as the whole pinned list, so sending an
  order again after a lost answer never undoes a change. The phone
  names its first computer's own folders `<host>::<id>`, as it does
  everywhere, and sends them back in the computer's names.
- Moving a project to a new key keeps its tile's place and pin under the new key.
- The order is stored in `project_tiles`.

## Linked projects

A link joins one project into another, so a fork and its upstream, or a
repository and a folder that belongs with it, are one project with one lead and
one ledger:

- `project-link` (`agenthail project link <joined> <into>`) takes `projectId`
  (the project joined) and `survivor` (the project it joins). The resolver
  answers the survivor wherever it would have answered the joined project, so
  rows, the project list, `@lead` and ledger capture all follow the link.
  The joined checkout keeps its folder and carries `linkedFrom`, its own
  project before the link; the survivor lists it under `linked`.
- `project-unlink` (`agenthail project unlink <joined>`) makes the joined
  project its own again.
- Links are stored in `project_links`, one record per joined project. An
  unlink stays as a tombstone so a host that still holds the link takes the
  unlink instead of reviving it. Of two records for one project the later
  `changedAt` wins, the origin host id breaking a tie; a host writing a record
  dates it past the one it replaces even when its clock is behind.
- A link between two keyed projects reaches every paired host: the snapshot
  carries `projectLinks` and the `project.linked` catalog event carries each
  change, and a host adopts a record newer than its own. A link naming a
  host's own folder stays on that host. For a keyed project, a host's own
  record of the link decides over the `linkedFrom` a paired host's row
  arrived with, so a host that has not yet taken an unlink cannot keep the
  projects joined.
- A project that already has a lead, a ledger board (enabling the ledger
  starts one) or ledger grants is refused as the joined side
  (`409 project_history`):
  when only it has that, the message names the link the other way round, and
  when both do, merging them is not supported. A host that adopts a link onto
  such a project holds it: the project stays its own, with `linkHeld` naming
  why, and `agenthail doctor` fails until it is resolved. Chains are refused
  (`409 project_linked`) and held when they arrive.
- A joined project's past leads become the survivor's: each host moves the
  project's `coordinator_history` rows to the survivor in the transaction
  that records or adopts the link. A host where the joined project still has
  its own lead keeps those rows until the lead is cleared, and the clear moves
  them. An unlink leaves the moved history with the survivor, so the joined
  project comes back with no past leads.
- Two unlinked projects whose repositories share a root commit are named in
  `sameHistory` on the one with fewer sessions, and `project list` and
  `doctor` print the link command that would join them.

## Scopes

Each row carries `current`, which the session's surface computes, and
`archived`, which the daemon sets from the archive state. The snapshot and the
`scope` filter use these definitions:

| Scope | A session is in it when |
|---|---|
| `running` | it is working |
| `current`, `recent` | its row is `current`, or it is pinned |
| `all` | it is not archived |
| `archived` | it or its project is archived |

`running`, `current` and `recent` exclude archived sessions. Without `scope`
a snapshot returns every row. The full snapshot's `counts` gives the size of
each scope in session families: a subagent counts with its root when the root
is listed.

The full snapshot also lists `projects`, newest activity first: `id`,
`displayName`, `kind`, `key` and `repository` when it has a key, `lastActive`,
`sessionCount` (over its non-archived top-level sessions), `archived`, and
`checkouts`. Each checkout is one host's project with that id: `host`,
`projectId` (its `localId`, host-qualified for a paired host), `rootPath`,
`added`, `sessionCount` and `archived`, this host first. Two clones of one
repository on a host are two checkouts. Added projects appear even before they
have sessions.

## Archive

`session-archive` and `session-unarchive` take `sessionId`;
`project-archive` and `project-unarchive` take `projectId`. Archiving a
session first stops its run on the host that owns it, wherever the archive was
asked for, then hides it (`doSessionArchive`, `surface.RunStopper`):

- a session in the Claude host is closed, and a Claude background job stopped;
- a Codex thread, whether Codex Desktop or Codex's app-server daemon has it
  loaded, first has an active goal paused (`thread/goal/set`), since Codex
  starts a goal's next turn whenever any client loads or resumes the thread.
  Its running turn is then interrupted and its background terminals ended
  (`thread/backgroundTerminals/clean`); an interrupt alone leaves them running
  until Codex unloads the thread. Neither app-server is stopped, and Codex has
  no way to close a thread, so it stays loaded, idle. A loaded thread with
  neither a turn nor a terminal has nothing to stop. Terminals Codex still
  lists once the clean has had its time are named in `notStopped`. In the
  daemon, every Agenthail subscription to the thread is dropped; in Desktop,
  the app's own view of the thread stays. A thread neither has loaded still
  has an active goal paused;
- a Claude session in a terminal is not Agenthail's to stop: it is hidden and
  left running.

The reply's `run` says what happened: `stopped` when a run was ended,
`goalPaused` when a goal was paused, and `notStopped` naming a run left going.
Unarchiving resumes what the archive stopped: a Claude host session or
background job is resumed, and a paused goal is made active again, which
starts its next turn. If the stop fails, the archive is
refused (`502 stop_failed`) and the session stays listed, since a session still
working would be unarchived by the next catalog pass. The conversation is
kept, and queued delivery continues: a message delivered to an archived
session resumes it, which unarchives it. Archiving a project hides it and does
not stop its sessions. A session is archived when it or its project is.

An archived session stays in the `archived` list after its conversation is
gone: a catalog pass retires its row instead of removing it. Archiving a
session no catalog pass lists, such as one whose start never opened it, gives
it that row, so it is listed as archived too.

New activity unarchives the session and its project: a turn after the
archive, work in progress, a queued item, or an open attention item. Nothing
that needs the user stays hidden. Work in progress counts only when the row's
busy status was read from its surface after the archive
(`dashboardSession.StatusReadAt`): the archive stops the run first, and a row
read before the stop, such as the stored row the archive's own catalog pass
settles or a discovery pass that listed before it, still shows the turn the
stop ended. A run that survives the stop is read working by the next
discovery pass and unarchives the session then.

A Codex session's last activity is dated only from its turns: a turn's start
or end, or a record inside a turn. A read that finds no turn's start or end in
the part of the rollout it reads, such as one turn longer than that window,
dates activity from the newest record that is not a settings record. Codex
records the thread's settings in the rollout each time it loads the thread, as
when its app-server restarts and loads the threads it had open, and the end of
a command a stopped turn left running can land just after the turn ends.
Neither is activity, so neither unarchives the session or drops what its
archive stopped.

Archive state is per checkout, in the owning host's registry. A project entry
is archived only when every checkout is.

## Snooze and inbox sections

Each row in the session view carries `inboxSection`, the one section of the
inbox it belongs to. The first that applies wins:

| Section | A session is in it when |
|---|---|
| `archived` | it or its project is archived |
| `needsYou` | it has `attention` |
| `snoozed` | its snooze still holds |
| `running` | it is working, finishing background work, or has queued messages |

Any other row has no `inboxSection`. A `done` section needs a session's
end-of-turn record, which rows do not carry yet.

A request for the person outranks a snooze, so snoozing never hides one.

`session-snooze` takes `sessionId` and either `until` (an RFC 3339 time in the
future) or `wake: "finished"`. A `until` snooze holds until that time. A
`finished` snooze holds while the turn that was running when it was set keeps
running; it needs a working session. A session that is archived, or whose
project is, cannot be snoozed but can be woken. Times are kept to the
millisecond.
`session-wake` takes `sessionId` and clears the snooze. Both answer the new
`snooze` and the `previous` one, so a client undoes either by sending the
previous snooze back, or `session-wake` when there was none. From the CLI:
`agenthail thread snooze <target> --until 2h|<time>`,
`agenthail thread snooze <target> --until-finished` and
`agenthail thread wake <target>`.

Rows carry `snooze: {snoozedAt, until, wake}` for the last snooze set, even
after it stopped holding; `inboxSection` says whether it still does. The view's
`refreshAt` includes the next `until`, so a client rereads when a snooze ends.
State lives in `sessions.snoozed_at_ms`, `snoozed_until_ms` and `snooze_wake`,
read with the pin in one query per catalog pass.

- A project id with a key applies to every checkout of this host with that key
  and is forwarded to every paired host whose mirrored sessions have it. A host
  that receives the forwarded action applies it to its own checkouts only.
- A `localId` applies to that one checkout, and a host-qualified `localId`
  routes the action to its host.
- The answer lists each checkout in `checkouts` (`host`, `ok`, `error`) and is
  `502` when any host failed.
