# Work record: end of turn, worktrees, pull requests

Agenthail keeps a record of the work in each session it launches, beside the session catalog, and gives agents tools built on it. Three capabilities, in order: a structured end of turn, a worktree per task, and pull requests linked to sessions and watched.

## What agents actually use

Measured over every Claude transcript in one config root: about 1,400 `agenthail` CLI calls (1,062 of them `send`, 115 `help`) against 9 MCP calls. Two causes, both observed:

- The start card teaches seven CLI lines and no MCP tool (`internal/agentcard/render.go:21-37`).
- Claude defers every `mcp__agenthail__*` tool behind ToolSearch, so an MCP call costs a load step; Bash is always loaded.

The design follows from that:

1. **Mechanics before instructions.** Most of the three capabilities need no agent call at all: the turn judge reads how a turn ended, `gh pr create` links its PR, a merged PR settles the session. What an agent must know fits in two card lines.
2. **One service, three faces.** The work record lives in a new `internal/workrecord` package over the registry. Writes go through `performAction`, the path the CLI (`internal/cli/daemon_api.go:110`) and MCP writes (`internal/daemon/mcp_write.go:29-46`) already share. One spec table per tool (name, one-line use, input struct) registers the MCP tool, builds the CLI help, and supplies the card line, so the three cannot drift.
3. **Hosted sessions are taught the tools.** A session holding a live Agenthail MCP credential (every Claude host session and every Codex thread Agenthail starts) gets a card naming MCP tools; a terminal Claude or Codex session whose own config starts the stdio relay is taught the tools too, without the line to call `agenthail_end_turn` before each turn's reply, and one without the server keeps the CLI card. A small core is always loaded through `_meta["anthropic/alwaysLoad"]: true` (supported by Claude Code 2.1.316): `agenthail_send`, `agenthail_create`, `agenthail_wait`, `agenthail_result`, and later `agenthail_end_turn` and `agenthail_pr`. Everything else stays deferred. `agenthail_end_turn` is MCP only, because the clients need its structure and validation.
4. **A budget test.** A Go test pins the bytes of the rendered card, the always-loaded tool JSON and the whole tool list. Growth fails the test until the pinned numbers are raised in the same change.

### Text injected

| Piece | Today | After |
|---|---|---|
| Start card (once per session) | 1,666 bytes (test fixture) | slice 0: 1,702 for the tool card, CLI card unchanged; later slices +300 at most |
| Always-loaded tool schemas, Claude | 0 | slice 0: 3,993 bytes for send, create, wait, result; then `agenthail_end_turn` and `agenthail_pr` |
| MCP tool list JSON | 18,849 bytes, 26 tools | slice 0: 19,001 (the `_meta` marks); later +2 tools, at most +4 KB |
| PR wake, only on a change that needs the agent | 0 | at most 600 bytes each |

Whether Codex defers MCP tools is not yet verified; if it does not, the two new tools cost Codex their full schema each turn, which is why the PR tool is one action tool rather than five.

## Data model

Tables beside the catalog, keyed by session id, one migration per slice. Each takes the next free schema number when it lands, after rechecking main and every open PR.

**`sessions.pinned_at`** (pinned sessions)

| Column | Meaning |
|---|---|
| `sessions.pinned_at` | unix ms, null when unpinned; set by `session-pin`, cleared by `session-unpin` |

**`turn_ends`**, primary key `(session_id, started_at)`

A row opens when the turn's `UserPromptSubmit` hook runs (Claude host, and Codex with its hooks installed), which also drops any older row that never ended, so a session that never calls the tool holds one row at most. `agenthail_end_turn` fills the open row, or adds one when there is none. The observer binds `completed_turn_id` to the newest row opened by the time the turn completed, so a completion seen only after the next turn opened stays with its own turn. Codex states that time in whole seconds, so a Codex completion with no row opened by then goes to the oldest unbound row opened within that second. A session whose newest row has no completion is watched for 24 hours (`TurnEndWatch`), even once its process has exited, so a turn the session started itself is seen ending. Seeing such a session busy does not arm a notification: only a turn the daemon was already watching for sends, deliveries or tasks pushes. A call is a repeat, and refused, when the latest row has ended, has not completed, and the runtime names no other active turn than the one recorded with it. An end stands, for the row and its attention, until a newer turn opens or a later turn completes.

| Column | Meaning |
|---|---|
| `ended_at_ms` | when `agenthail_end_turn` was called; 0 while the turn runs |
| `turn_id` | the runtime's active turn at the call, when the observer had seen it |
| `completed_turn_id` | the runtime's turn id, bound at completion |
| `needs` | `you` or `nothing` |
| `headline` | one line, kept up to 1000 characters and cut to 80 where shown |
| `asks_json` | `[{question, options:[{label, does}], suggested, links:[{title, url}]}]` |
| `next_json` | follow-ups, at most 3 |
| `source` | `tool` |
| `routed_to` | the session told of a needs-you instead of the person |
| `waiting_person` | what the person has to do before the work goes on, from `waitingOn`; empty when nothing waits on them |
| `work_item`, `ledger_key` | the work item the wait holds up, and the ledger that keeps it |
| `waiting_pushed_at_ms` | when the wait was pushed to the person; negative while a push is claimed and not yet sent |

Slice 4 (schema 64) adds `answered_at_ms`, set when the person's reply claims the ask, and `answer_status` and `answer_message_id` from its delivery receipt (`unknown` when delivery failed in a way that may still have reached the session).

**`work_records`**, primary key `worktree_path`, one per session (`session_id`, unique once set)

The row is written, in state `creating` and with no session, before `git worktree add`, so a crash between the two never leaves a worktree nobody tracks.

| Column | Meaning |
|---|---|
| `repo_root`, `worktree_path`, `branch`, `base_ref`, `base_commit` | what was made |
| `state` | `creating`, `active` (its session started), `settled` |
| `settled_reason` | `task_reported`, `archived`, `person`, `merged` (a linked PR from its branch merged), `orphaned` (a create that never recorded its session) |
| `cleanup` | `pending`, `removed`, or `kept` with `cleanup_reason` (`dirty`, `ignored`, `unpushed`, `running`, or `failed: ...`) |
| `kept_paths` | up to five ignored files that kept it, as JSON |
| `created_at`, `settled_at` | |

**`session_prs`**, primary key `(session_id, repo, number)`

| Column | Meaning |
|---|---|
| `repo` | `host/owner/name` |
| `url`, `source` | `agent`, `created` (from `gh pr create`), `branch` (found by the work record's branch), `person` |
| `unlinked` | hidden by an unlink; found links leave it hidden, an explicit link restores it |
| `watch` | on by default |
| `title`, `state`, `head_sha`, `mergeable`, `review`, `checks` | last read; `review` is `approved`, `changes_requested` or `none` |
| `failed_checks`, `passed_head`, `conflict_head`, `remarks_through_ms`, `remark_ids` | what has already woken the agent, so a change wakes it once |
| `wakes`, `comment_wakes`, `read_failures`, `last_read_at_ms`, `linked_at_ms` | `wakes` counts wakes, re-watches and re-links, and a read applies only if it is unchanged since the read began; `comment_wakes` counts comment-only wakes in a row |

**`work_files`**, primary key `(session_id, path)`, and **`work_commits`**, primary key `(session_id, sha)`

Derived in the daemon from the session's tool events, with no model: Claude `Edit`, `Write`, `MultiEdit` and `NotebookEdit`, Codex file changes, and shell calls running `git commit`.

| Column | Meaning |
|---|---|
| `work_files`: `added`, `removed`, `last_at` | lines changed, summed per path |
| `work_commits`: `subject`, `at`, `pushed` | `pushed` once a remote branch contains it |

A session with none of these rows looks exactly as it does today; adopted terminal sessions gain only what they opt into (an end-of-turn call, an explicit PR link).

## Tools

### `agenthail_end_turn` (MCP, always loaded)

```
headline   string, cut to 80 where shown   sidebar and push line
next       up to 3 strings, each cut to 160 where shown
waitingOn  optional, one line, at most 120 characters: what the person has to do before the work goes on
item       optional, the work item the wait holds up
```

**Waiting on the person.** `waitingOn` is for a turn whose work cannot go on until the person acts, such as uploading a file or signing in; a decision between options is an ask. A longer `waitingOn` is refused, as is `item` without `waitingOn`. The wait is linked to the named item, which the session must hold in progress or blocked, or else to the session's only item in progress, the rule the PR watcher logs a pull request by; with several in progress and none named, the result's `note` says to name one. Once the turn completes, the row's `endTurn` carries `waitingOn`, `turnId`, `workItem`, `ledgerKey` and `waitPushed`, and its `turnState` reads `waiting_person`, or, for a session with a hearer, `waiting_work` with `onLead` true until the hearer passes it on or no hearer can act ([turn judge](turn-judge.md#a-workers-wait-on-its-lead)). The wait stands until a newer turn opens.

`GET /api/v1/decisions` lists it as kind `turn`, group `waiting`, `answerable` false, with `reason` the `waitingOn` text, `since` when the turn ended, and `workItem`, `workTitle` and `ledgerKey` when linked. A wait of a session with a hearer (its starter, else its project's lead) is in `leadHandling` instead, with `heldBy` the hearer and `role` `spawner` or `lead`, while the hearer can act; when no hearer can act (ended, archived, unavailable or itself waiting on the person), or the hearer passes it on with a reason, the wait is the person's and pushes once ([turn judge](turn-judge.md#a-workers-wait-on-its-lead)); the same test decides whether a hearer holds a worker's prompt. An archived session's wait is not listed. The person dismisses it with `dismiss-decision` and its `sessionId`; another session is refused. Every decisions item carries a `key`, unique within the page and stable while the item stays: `ask:<askId>`, `request:<sessionId>`, `stopped:<sessionId>`, `turn:<sessionId>:<turnId>`, `parked:<ledgerKey>:<workItem>`, `review:<ledgerKey>:<workItem>`. Clients key items by it.

**Reviews.** A project's lead stands in for the person on reviews; the person reviews only what the lead can't do. A work item `in_review` in a ledger this host keeps goes to the person when the project's lead passed it on (`work_item.review.passed`: it needs the person's hands, their device or a product call, and the reason says which), or when the project has no lead. Every other item stays in `leadHandling` (`workItem`, `ledgerKey`, `heldBy` the lead) whatever the lead is doing, and never falls through to the person. `leadHandling` is the lead's list: the person's inboxes on the Mac, iPhone and dashboard do not show it. For asked work (an item that hangs off a clause), the daemon tells the lead once per time it went into review how to approve it for the person. When the lead holds an item itself, the holder can't approve it, so the daemon tells the lead once to start a reviewer session.

Found work is approved or sent back by any session other than its holder. Asked work is approved for the person only with `asLead`, by the lead or a session it started, and only when the item has a brief and at least one proof step with outcome `pass` recorded in the current review round; otherwise the ledger refuses and names what is missing. Asked work reaches `done` only through that approval or the person's words: `close --reason done` and `takeover --then done` refuse it, and found work already approved must be reopened before it is linked to a clause. That approval records `reviewer` (the session) and `reviewedFor: "person"`, and its timeline entry reads "approved by <session> for the person", so the person can read finished work, with its brief and proof, in the work views on their own time and reopen it. The person's own approval, with their words, needs neither.

The person's reviews in one ledger are one decisions item of kind `review`, group `review`, key `review:<ledgerKey>`, with `answerable` false, `ledgerKey`, `projectId`, `projectName`, `reason` ("3 to review") and `since`, the oldest item's time in review. Its `reviews` lists each item, oldest first: `workItem`, `title`, `holder`, `since`, `asked` (the person's own words from the item's clause), `brief` (`{changed, see, checked, by, at}`, or null when nobody wrote one), `passed` (the lead's review-pass reason), `submit` (how many times the item has gone into review, so 2 after one send back), `parent`, `phase`, `proof` (`{pass, fail, pending}`) and `prs`. A feature (an item of type `feature`, a one-line goal with its work under it) is one entry with `feature: true` and `items`, the items under it that are in review, those under a feature inside it included, each in the same shape; an item whose feature is in the person's queue is listed only there. Approving a feature approves those items with it in one `work_item.state` event that lists them in `covers`, and it is refused, naming them, while any item under it is still being worked; a send back names one item. When asked work, or an item in the person's batch, has no brief, its holder is told once to write one. A review cannot be dismissed; it leaves when the item leaves review. The batch pushes once when it opens, event `work.review`, one collapse key per ledger; items that join an open batch do not push, and the batch closes when a sweep finds it empty (`work_review_batches`).

The person decides with the `work-review` action, `{action: "work-review", ledgerKey, workItems: [...], verdict: "approve"|"reject", note, submits}`; `workItem` names a single item for clients that predate the list. A send back names one item and needs a note. A session, even one acting for the person, is refused `403 forbidden`. An item no longer in review, or a ledger this host no longer keeps, is `409 stale`. With `submits` (`{workItemId: n}`, each item's `submit` from the batch, the items in a feature's `items` included), an item sent back, submitted again or approved since, or an item that went into review under a feature since, is `409 moved_on` with a message that says what changed, and nothing is decided; the dashboard sends it. For each holder, the daemon records "Approved." or "Sent back." and the note as one utterance of the person's, captured by `ask` and said to that holder, then approves that holder's items with it (`approve` with `itemIds`, which records the list with the utterance so the same words approve nothing else), and tells the holder. To act on a review listed by a paired host, send `host` with the action rather than the holder's `sessionId`, since the holder may run elsewhere.

**Briefs.** A brief is what the person reads first: `changed` (what changed for them), `see` (how they see it themselves) and `checked` (what was checked live, and how), each at most 600 characters. The holder writes it with `submit` or the `brief` action while the item is in progress, blocked or in review; the project's lead can rewrite it with `asLead` once the item is in review. Sending work back clears it. A brief that names a commit hash or an item id is recorded, with a warning in the readback. The lead can also add proof steps with `asLead` to an item in review it does not hold. The daemon refuses `asLead` from anyone but the project's lead or a session the lead started, before the write reaches the ledger.

**Order.** The agent calls the tool when the turn's work is done and then writes its reply as its final message, with no tool call after it; a successful result says so. Claude Opus 5.5 returns text written between tool calls as a progress-update `thinking` block holding only a summary of that text, so a reply written before the call would reach the transcript as a Thought rather than as the reply. Only the text after a turn's last tool call is kept verbatim.

Only a blank headline is refused. Line breaks fold into spaces, next items past 3 are dropped, and a second call in the same turn replaces the first headline. When the headline runs past 80 characters, or names a PR or issue number, a work item id, a review round, a commit hash or a step of the work (review or re-review, gate, rebase, squash, pushed, pushing, before push or before the push, SHIP or NO-SHIP, the lead), the result's `then` gives the text as the person will see it, names each thing that matched, and asks the agent to call again with the outcome in plain words. For a step it adds that a turn in which nothing changed for the person says where the work stands in their words. Outcomes such as merged, released or installed are not steps, and neither is a bare push (a phone push) or a lowercase ships. The call is never refused for these. A turn that needs a decision raises an ask first ([asks.md](asks.md)); the ask, not the end of turn, puts the session in Needs you.

**Skipped call and spoken questions.** Nothing holds or prompts a turn that ends without `agenthail_end_turn`: the turn judge reads its state from the reply, and the row shows no headline. A reply that asks the person something no ask carries is judged waiting on the person and pushes Needs you ([turn judge](turn-judge.md#the-push)). Agenthail installs no `Stop` hook. A `Stop` hook an earlier install wrote goes away without the person doing anything: the daemon, when it starts (as after an update), removes from every Claude config root's `settings.json` and from Codex any agenthail hook this binary no longer writes, and installs nothing; `agenthail hooks install` and `uninstall`, and their `codex` forms, remove them too. Until then `agenthail hook stop` reads its input and exits 0 with no output, so an old hook neither errors nor holds a turn. The daemon starts Codex for this only when its `hooks.json` or `config.toml` names such a hook, and leaves every other hook where it is, so Codex keeps trusting them.

**Effects.** Session rows, in the session view and the snapshot, carry `endTurn {headline, next, endedAt}`, with the wait's fields above once its turn completed, while the end stands, with the headline cut to 80 characters and each next item to 160. The turn-completed notification says "done: headline" with the same cut headline, or nothing when the session has an ask open to the person, which was announced on its own. A desktop notification never leaves the computer, so it is titled with the session's alias, else its title, else the app ("Codex agent"). A phone push passes through the relay and Apple, so it never carries the title, which can hold the person's own words (a Codex title is often the first line of a prompt). It is titled with the alias, else the name Claude Code generates from the folder ("news-fqs-pilot-b9" in news-fqs-pilot), else the app and the folder's name ("Codex agent in deals"), else the app.

### `isolation: "worktree"` on `agenthail_create` and `agenthail thread create --worktree`

Optional `branch` (default `ah/<alias or 8 hex>`) and `base` (default the spawner's `HEAD` commit, so a child sees committed parent work; the create result's `worktree.behind` says when that `HEAD` was behind its upstream). The `session-create` action takes the same as `isolation`, `worktree` (the branch name; a non-empty `worktree` alone also asks for one, which is what the apps' worktree name sends) and `base`. `internal/worktree` finds the main checkout (from `git rev-parse --git-common-dir`, or a submodule's `core.worktree`), records the work, adds `<main>/.worktrees/<branch slug>` (the convention host moves already use) and starts the session in the same relative folder inside it, or at the worktree's top when that folder is not in the base commit. When `.worktrees/` is not already ignored, it is added to the repository's `.git/info/exclude`; the repository's `.gitignore` is never written. Refused when the folder or branch exists, the base is not a commit, or the cwd is not in a repository; a session started in a terminal cannot have one. A child's ceiling roots inside the checkout move to the same places in the worktree, so the child works only there. A start that returns no session removes the worktree and its record. The local CLI create runs the same package against the registry directly.

**Settle and clean up.** A session settles when it reports with `agenthail_report`, when it is archived, when the person runs `work-clean` (`agenthail thread clean <target>`), or when a watched PR whose head branch is the worktree's branch merges. Cleanup runs on the host that owns the folder: a `work-clean` for another host's session is forwarded there like any session action. It removes the worktree with `git worktree remove` (no force) and deletes the branch when nothing would be lost: no tracked or untracked changes, no ignored files outside regenerable folders (ignored files under `node_modules`, `.build`, `build`, `dist`, `target`, `bin`, `obj`, `DerivedData`, `__pycache__`, `.venv`, `.gradle`, `.next` or `coverage` never keep it; any other, such as a `.env`, does, and the row lists them in `kept_paths`), and every commit the branch or the worktree's own `HEAD` reaches merged into the base, contained in a remote branch, or contained in the head commit of a pull request merged from it, so a squash-merged branch whose remote branch GitHub deleted is removed, while work committed on a detached `HEAD`, after the merged head, or after deleting the branch is kept. Otherwise it keeps both and records why (`dirty`, `ignored`, `unpushed`, or `ignored-many` when more than 50 ignored files would keep it, of which the row lists the first 50). A session mid-turn is kept as `running` and retried once a minute until its turn ends. Automatic cleanup also keeps work as `open` while its session, or any session whose folder is inside it, is not archived, since sessions sit idle for days and then resume there; it is retried once a minute and removed once they are archived. Archiving a session, moving one to another host and removing a project each check kept work again at once rather than on the next sweep, so a worktree whose last open session was just archived goes right away, and one another open session still works in keeps `open`. Automatic cleanup keeps work as `project` while its folder is added as a project (see [worktree-projects.md](worktree-projects.md)), and retries once a minute. The person's own `work-clean` waits only for a running turn, so the apps offer Remove, not Check again, for work kept as `open` or `project`. `work-clean` on kept work checks again. With `removeIgnored` (`--remove-ignored <path>`, once per file) it also deletes ignored files, but only when they are exactly the files named: if any was added or is gone, it keeps the work and lists the new set, so a person deletes only what they were shown. Work kept as `ignored-many` is never removed this way. An agent's session cannot run `work-clean`.

**Reconcile.** The same once-a-minute sweep finds `creating` rows more than an hour old: a create that crashed between the row and its session (the CLI creates outside the daemon with any `--timeout`, so age is the only safe sign). A registered session whose folder is inside the worktree takes it; otherwise the row settles as `orphaned` and is cleaned like any other, its row dropped once removed. Claude's own `--worktree` passthrough is removed, since this replaces it.

A settled worktree stays reachable after its session is archived, whatever it settled as (merged, archived, reported, orphaned or by the person): the session view's `worktree=settled` filter (also accepted under its older name, `worktree=merged`) keeps only sessions whose worktree settled and is not yet removed, and with `scope=archived` and `projectId` it lists a project's archived sessions that still have one. The dashboard's Worktrees card reads both the project's listing and that one, and offers Remove, Check again or Remove anyway on each. Each session row in the API carries `worktree {path, branch, base, state, settledReason, cleanup, cleanupReason, keptPaths, hint}`, where `hint {reason, command}` on kept work says why in a sentence and, for `dirty`, `unpushed`, `ignored` and `ignored-many`, gives the `git -C <path> ...` command that shows what is in the way. The session view reads it from `work_records` for this host's sessions, and a trigger on those columns moves the presentation version, so any write, the CLI's included, changes the view's cache key. The daemon makes every write through one helper that also republishes the session's catalog row, which is what event streams and paired hosts see. A write made outside the daemon, such as the CLI's local create, reaches them on the daemon's next discovery pass (every 30 seconds), which republishes any row whose worktree changed.

### `agenthail_pr` (MCP) and `agenthail pr` (CLI)

```
action   "link" | "unlink" | "watch" | "unwatch"
pr       URL, or number
repo     optional owner/name for a number; default the session's linked PR with that number, else its folder's origin
item     link only: the work item the PR is for, one the session holds; default its only item in progress
session  optional; default yourself (MCP: a session you spawned or lead)
```

The `pr` action (`{action: "pr", sessionId, op, pr, repo, item, project}`) backs both, and replies with the session's linked PRs. `link` reads the PR through GitHub (see **GitHub reads** below) and refuses with the reason when no host can read it; the other ops need no GitHub read. A link through MCP or the CLI is `source: agent`, one from the apps `person`. `unlink` keeps the row as unlinked so nothing found later brings it back; only an explicit `link` does. A `link` or `watch` that starts watching an open PR reads it from GitHub at once (during a sweep, right after the sweep's own reads), so a copy watched again does not show what it had when its watch stopped. Of two sessions' copies of one PR, a watched copy holds what GitHub has now; `lastReadAt` moves only when a read changes a copy, so an unwatched copy can carry the later `lastReadAt` with older data. Each session row in the API carries `prs [{repo, number, url, source, watch, title, state, headSha, mergeable, review, checks, problem, item, itemLedger, itemFrom}]`; `problem` says why a watched PR is not being read (no `gh` sign-in, a rate limit, or GitHub not returning it three reads running). As with worktrees, the session view reads them from `session_prs` for this host's sessions under a trigger that moves the presentation version, and every daemon write goes through one helper that also republishes the session's catalog row. The trigger fires only when a value it watches changes, so a watch read that finds nothing new leaves cached views alone, and the watcher republishes a row only when what it shows changed.

**Work item.** A linked PR belongs to at most one ledger work item, kept as the key of the ledger it is on and its id there, in `session_prs.item_ledger` and `item_id` and on the PR as `itemLedger` and `item`. Both are needed: repository ledgers number items by the repository's name, so `repo:github.com/a/widget` and `repo:github.com/b/widget` can both have `widget-W1`, and one session can hold both, one on its own project's ledger and one through a grant. It is the item the link names, which the session must hold (else `invalid`), or, for a link that names none (an automatic one included), the session's only item in progress; a session with none or several leaves it empty. A link that names an id the session holds on two ledgers is refused unless `project` names which, by project name, id or ledger key. `item_from` records which: `named` or `only-in-progress`, shown on the PR as `itemFrom`, so a wrong attribution can be traced. An explicit link with an item names it again on a PR already linked. PR titles, bodies and branches are never read for this, since they are public and carry no item ids. When the PR is linked to an item the watcher writes the state it read at the link: `PR opened: <url>`, or `PR merged: <url>` or `PR closed unmerged: <url>` for a PR that had already ended. It writes `PR merged:` or `PR closed unmerged:` when the PR ends later, `PR opened:` when it reopens, and `PR unlinked: <url>` when the PR is unlinked or named for another item, which unties it from the item: its phase, the board and review drop it, and a takeover no longer counts it. It writes to that item only, on that ledger only, and only while the session still holds it, with the source `pr-item`, which no request can set. A link recorded before PRs kept the item's ledger is keyed on the first daemon start of a build that keeps it, before the watcher runs; such a row is one with an `item_id` and no `item_ledger`, which no later link writes. It is keyed to the only ledger the session reaches with an item of that id, else the only one of those the session holds, else the one keyed by the PR's own repository. A PR that still matches several is untied from its item; each held item it could be for gets `PR unlinked: <url>` and a blocker line with the `agenthail pr link` command that ties it again, and `daemon.log` counts how many were keyed and untied. Unlinked rows lose their item outright, since their `PR unlinked:` line was already written. A takeover's `then: done` counts only a `PR merged:` line with that source, so lines with any other source, the `pr-watcher` lines an earlier watcher wrote to every item a session held among them, never finish an item.

**Automatic link.** When a session Agenthail started (not a terminal session or a delegated subagent) completes a turn, the daemon reads that turn's timeline and pairs each shell call (`Bash`, `exec_command`) with its result. A successful call whose command runs `gh pr create` and whose output has a line that is only a PR URL links that PR with `source: created`. It ports T3's guards (`PullRequestSyncReactor.ts:58-174`): unwrap `sh -lc`, strip heredocs, quotes and comments, require the create to start a shell command, and skip when the script also lists PRs, names the number elsewhere, or prints more URLs than it created. Every 2 minutes the daemon also looks up, in one GraphQL request per GitHub host, the worktree branches whose session has no PR in that repository (the branch's remote, else `origin`), and links same-repository PRs opened on them since the worktree was made (`source: branch`). Links are idempotent, so a turn read twice links once.

**Hand-made worktrees.** Every 10 minutes the daemon also looks at the worktrees in the worktrees folder (`.worktrees`) of each project's main checkout that no `work_records` row owns, such as ones an agent made with `git worktree add`. One is removed, with its branch, by the same check once a pull request from its branch (found in one GraphQL request per GitHub host, as for the automatic link) has merged and no session that is not archived has its folder inside it. A branch with no pull request, or only open or closed ones, is never touched, and neither is a detached worktree. Each removal is logged with the pull request that merged.

**Watch.** Every 2 minutes, one `gh api graphql` query per GitHub host reads state, mergeability, head, check rollup (with each check's required flag), reviews and the last 20 comments for every watched PR on it, through the person's own `gh` sign-in (see **GitHub reads**); when no host can read GitHub, the PR's `problem` says so and nothing wakes. A rate-limited read backs that host off from 4 minutes, doubling to 30; a read that leaves under 100 points waits for the limit's reset. A wake is queued into the session as an `[agenthail]` turn when, per head: a check newly fails; all required checks pass (all checks, when none is required); the branch conflicts; or someone other than the `gh` user reviews or comments. The first read takes existing reviews and comments as seen. A new head re-arms all of these. A task that has already reported is not woken; its spawner is, with the child named. Ten comment-only wakes in a row end the watch; watching it again starts the count over. Closed unmerged wakes once and stops. **Merged** wakes no one and stops the watch; when the PR's head branch is the session's active worktree branch, it settles the work as `merged` and starts worktree cleanup. Unwatching, re-watching or unlinking during a read drops that read, so it neither wakes nor overrides the person's choice.

## Clients

This work owns the data, the API fields and the actions (`session-pin`, `session-unpin`, `respond` for an ask, `pr`), and the end-of-turn card's content. The sidebar rows, the details and work panel layout and the window frame belong to the client redesign, which binds to these fields as they land and reviews the card's look.

- **Composer card** (Mac, iOS, web): the headline, then the asks through the existing `QuestionPager` and `question-pager.js` with the suggested option marked, an optional note, then one Send that posts `respond`. In the app an ask is never sent on one tap, so the note can go with it; a notification button answers a single ask with 4 or fewer options in one tap. It uses the redesign's tokens and row grammar.
- **Row fields**: `endTurn.headline` for the row subtitle, `turnState` for the row's label ([turn-judge.md](turn-judge.md#the-row)), `ask` attention for the Needs you band, and `pinnedAt`. Placement and controls are the redesign's.
- **Work fields**: branch, worktree path, kept-cleanup reason, each PR with its state, review and check summary, `work.files` and `work.commits`. The panel is the redesign's.
- **Push**: needs you and done text from the headline; ask buttons through the request path above.

## Slices

Each slice is one PR, builds on a working product, and lands with the budget test updated.

| # | Slice | Acceptance tests |
|---|---|---|
| 0 | Tool spec table and budget test | `tools/list` is generated from the spec; the test pins card, always-loaded and list bytes and fails on growth |
| 1 | Pinned sessions stay listed: `pinned_at`, `session-pin`/`session-unpin` (CLI `agenthail pin`/`unpin`) | a pinned session stays current and is never retired, process up or not; nothing starts it on its own, and a message resumes it; a project's first lead starts pinned, a replacement lead inherits the old one's pin, and unpin always works |
| 2 | `agenthail_end_turn`, `turn_ends`, `ask` attention, push text | MCP call stores the row; each refusal case; a needs-you turn puts the row in the Needs you band and the push says "needs you: headline"; a worker's needs-you reaches its spawner or lead, not the person |
| 3 | No Stop hook | a turn that ends without a headline is never held; Claude settings and a real `codex app-server` in its own `CODEX_HOME` lose an agenthail `Stop` hook an earlier install wrote, on install and uninstall, and keep the person's own |
| 4 | One reply and the card | `respond` to an ask delivers exactly one numbered message, replays on a same-key retry, refuses a second answer and two concurrent answers with one `409`, keeps a possibly delivered answer claimed, and clears the attention, including for a session with no live provider requests; notification buttons answer an ask; the card in web `question-pager.js` (Mac and iOS follow against [asks.md](asks.md)) |
| 5 | Worktree isolation, `work_records`, cleanup | temporary repository: create makes branch and worktree and starts there; settle removes a clean merged worktree; dirty or unpushed is kept with its reason; Claude passthrough removed |
| 6 | PR link, `session_prs` | explicit link and unlink through CLI and MCP; `gh pr create` cases link, guarded cases do not; branch link; without `gh` or a sign-in here, link reads through a paired host; when no host can, it refuses naming each host tried |
| 7 | PR watch and settle | fake GitHub reads: a failing check wakes once per head; a new head re-arms; conflict wakes once; merged settles the session and removes its worktree without a wake |
| 8 | Files and commits | recorded transcripts of Claude and Codex edits and commits produce the expected `work_files` and `work_commits` rows; a commit is marked pushed once a remote branch has it |
| 9 | Work data on the API | the session view carries branch, worktree, PRs with checks, files, commits and kept reason; the panel itself is the client redesign's |

## Decisions

1. Hosted sessions are taught MCP tools, with a small always-loaded core; terminal sessions keep the CLI card. One spec table generates both cards and the MCP tool list.
2. The worktree base defaults to the spawner's `HEAD`, with an explicit `base` (for example `origin/main`). The task result says when `HEAD` was behind its upstream.
3. GitHub goes through whatever `gh` is signed into, including `GH_TOKEN` setups. Agenthail stores no token. Without a host that can read GitHub, PR features are off and the work panel says why.

**GitHub reads.** Every GitHub read (a link, a watch, a branch's pull requests) runs on this host's `gh` first. When that `gh` is missing, signed out or its token is refused, the read goes to a paired host, through the host-only `POST /api/v1/host/github` (`internal/daemon/github_route.go`): owners of ledgers mirrored here first, then every other paired host. The request names one of three typed reads (`pull`, `branches`, `watch`), never a GraphQL query, so a peer cannot run anything else with the person's sign-in there. The peer answers from its own `gh` only and never forwards again. A missing pull request or a rate limit from a peer is final. A peer that cannot reach GitHub either, is not connected, or runs an Agenthail without the endpoint (`404`) is skipped. When no host can read, the refusal names each host tried and why, e.g. `no host here can reach GitHub (this host: gh is not signed in to github.com; run gh auth login; mac: not connected)`.
4. A worker's needs-you goes to its spawner or lead, the same routing as permission prompts. The person sees it when the lead escalates it, or when the session has no lead.
