# The intent ledger

The intent ledger keeps what the person asked for next to the work agent sessions do about it. It is per project, keyed by the repository's remote, so every session working on the same repository shares one ledger.

A folder needs no repository to have a ledger. A project added with `agenthail project add` whose folder is not a Git repository, or has only a remote on this machine (a path or a `file:` URL), keeps its ledger under its project id, `project:<id>`. Once anything is kept in that ledger (a captured word, a session's grant or an owner), it stays under the id when the folder later gains a remote, and when the folder is removed and added again it takes the same id back, with its ledger; meanwhile `agenthail ledger` in the removed folder names the kept ledger, and sessions there use whatever ledger the folder resolves to without the project, such as its repository's. Linking a project away is refused while it holds a ledger, as it is for a repository's; a project linked into another uses the survivor's ledger. Another host that owns or replicates the ledger holds it under the same key.

Every change is an event in an append-only log; the board you read is rebuilt from that log. Nothing is edited in place: a correction is a new event that supersedes an old one.

## Capture and scope

Every project with a lead captures the person's words to that lead, from the moment it became the lead. Its forks are captured the same way from their creation. Each message is recorded verbatim and stays *provisional* until a session attaches it. Nothing waits on a provisional message: no turn is held for it, and no session is told to attach it before replying. A Claude session in scope sees one line after each prompt saying how many of the person's messages are provisional; in a project that attaches at checkpoints, it sees that line only at those checkpoints. The bare `agenthail ledger` command lists the newest five provisional messages with a count; `--all` shows the whole board with every one, and `--provisional` lists only them.

```
agenthail ledger enable              # capture the person's words to every session in this project
agenthail ledger enable --attach checkpoints   # the same, but show the provisional count at checkpoints instead of with each message
agenthail ledger enable @session     # the same for one session, and the forks made from it afterwards
agenthail ledger disable             # capture nothing in this project, not even the lead's words
agenthail ledger disable @session    # take back a session's grant
```

A project's enable or disable is an event in its ledger, so it holds on every host that keeps or replicates the ledger. A session's grant stays on the host where the session runs, since that is where its words are captured. Both are made by the local daemon, so these commands fail while it is stopped; start it with `agenthail daemon start`. Other programs make the same change with `POST /api/v1/ledger/scope`, sending `projectKey`, `enabled`, and either `attach` (`prompt` or `checkpoints`) or a `sessionId` to grant or revoke.

Words are captured from three sources, and each message is recorded once even when more than one source sees it:

- **The prompt hook.** Terminal prompts are captured as they are submitted. Run `agenthail hooks install` once per Claude config root.
- **Delivery.** Messages the person sends through Agenthail are captured when they are delivered.
- **The session journal.** Prompts the hook missed are picked up from the session's transcript later.

A captured message is an *utterance*, identified by a ref such as `claude-prompt:<id>`. If a message is larger than one ledger event can hold (4 MiB), the ledger keeps its beginning with a visible marker, its original size and its sha256, under the same ref.

## Attaching words: goals, asks and clauses

Attaching a provisional message records what it means and confirms it. Any session in scope can attach the person's words; `agenthail ledger --provisional` lists the ones waiting, with their utterance refs. The session replies with the readback that `attach` prints, so the person sees how their words were recorded.

```
agenthail ledger goal "Search"                                   # create a goal, or show it
agenthail ledger attach <utterance> --as new-ask --to <goal> --clause "build search"
```

A message that carries several intents is attached in one call, one fragment per intent, with `--and` between them. Each fragment is recorded on its own: a refused fragment prints why and leaves the others attached, and the command fails so the session sees it.

```
agenthail ledger attach <utterance> --as extends --to <ask> --clause "and the docs" --and <utterance> --as decides --to project --clause "use sqlite"
```

An ask also records what must not change and the examples that show what the person means:

```
agenthail ledger attach <utterance> --as preserves --to <ask> --clause "a permission prompt still blocks its tool call"
agenthail ledger attach <utterance> --as example --to <ask> --clause "the person messages an agent with an open question" --expected "the message is delivered; the question stays open"
agenthail ledger attach --as example --to <ask> --source proposed --clause "a permission prompt is open when the person messages" \
  --reading "every open ask blocks => the message waits" --reading "an approval blocks only its operation => the message is delivered"
```

An example is one situation with the result expected in it, or two or more readings of the ask with what each predicts there; such an example shows where the readings disagree. Examples and preserves are clauses of kind `example` and `preserve`, so they follow the clause rules: a proposed one binds no one until the person adopts it, and `--to` a clause or a goal with one ask means that ask.

`--to` takes any goal, ask, clause or work item, or `project`, and `attach` reads it as the anchor the relation needs. The readback names each step it took:

- A work item stands for the clause it serves. Found work, which serves no clause, stands for the project.
- A clause stands for its ask, or for its goal if it has no ask.
- `new-ask` with `--to project`, or with no `--to`, goes on a goal named after the project. That goal is made the first time.
- `extends` or `delegates` with `--to <goal>` uses the goal's only ask. If the goal has no ask, or more than one, `extends` starts a new ask on it, and `delegates` asks you to name one.
- `decides` with an ask or a clause decides on its goal.
- `refines` or `reacts` with `--to <ask>` uses the ask's only clause.
- `conversation` binds nothing. A `--clause` is kept as a note on the attach; a `--to` is dropped, and the readback says so.
- `reacts` with none of `--adopt`, `--reject` or `--ack` records a reaction that changes nothing.

`attach` refuses only an id that names nothing, and a request it cannot carry out as written, such as adopting a clause that is not a proposal.

`--as` can be left out. `attach` then reads it from the other flags, and the readback says which relation it chose and why:

| Given | Read as |
| --- | --- |
| `--session` | `delegates` |
| `--ack` | `reacts --ack` |
| `--adopt` or `--reject` | `reacts` |
| `--to <question>` | `answers`; with a `--clause` only for a question on an ask, where the answer adds a clause |
| no `--to` and no `--clause` | `conversation` |
| `--to` but no `--clause` | `reacts`, which changes nothing |
| `--to <clause>` or `--to <ask>` with a `--clause` | `extends`: the words become a new clause on the ask |
| `--to <goal>`, `--to project`, found work, or no `--to`, with a `--clause` | `new-ask` |

A work item counts as the clause it serves. Nothing that rewrites or drops the person's words is guessed: rewording a clause needs `--as refines`, acking a cut needs `--ack`, an answer that rewords a clause or records a decision needs `--as answers`, and constraints and decisions need their `--as`.

```
agenthail ledger attach <utterance> --to <ask> --clause "and the docs"   # intent ledger: +1 clause on <ask> (...) (no --as, read as extends: --to is an ask)
```

### When a session hears about provisional words

`agenthail ledger enable` shows each Claude session the provisional count after every prompt. `agenthail ledger enable --attach checkpoints` shows nothing per message. Instead, the count appears at points a session reaches anyway:

- adding, claiming or submitting a work item (`ledger add`, `start`, `review`, and the same writes over MCP, whose result carries it as `ledgerCheckpoint`);
- the start of a session, a resume and a compaction;
- `agenthail ledger`, which lists the project's provisional words.

Either way the count is a note, not a request: attach the words with one `--and` call when you know what they mean. Running `enable` again with the other `--attach` value switches the mode without changing when capture began.

### Filing messages automatically

A local model can file a provisional message under one of the project's goals. It is off until `~/.agenthail/config.json` names it:

```json
{"ledgerSorter": {"url": "http://192.0.2.10:8100", "model": "d1-3b"}}
```

The daemon then sends each new message to `<url>/v1/systemone`. The question names every goal as the board stood when the message was recorded, with up to twelve of its newest clauses, and gives the agent's previous reply as context. Words captured on this host are sorted by this host.

- **Filing.** Only an existing goal of the message's own project, chosen with confidence 0.9 or more, files the message. The board then lists it under that goal as `filed automatically (0.93)`, and it no longer counts as provisional. "A new topic", "thanks only" and anything less sure leave it provisional, and the answer is kept in the ledger as `utterance.unfiled` with the choice and confidence, so the model is never asked about that message again.
- **Attaching wins.** A session can still attach a filed message. The attach replaces the filing; if it names another goal, the board counts it as overridden (`auto-filed N, overridden M`), so the 0.9 cutoff can be checked against real use.
- **No waiting.** Capture only queues the message. One worker asks the model, one message at a time, and waits at most 10 seconds for each answer. The queue holds 64 messages; one that doesn't fit stays provisional.
- **In capture order.** A project's messages are asked about in the order they were captured, whatever order their contexts arrive in: a message waits while an earlier one in its project has not been asked yet, for at most that one's context wait (20 seconds) plus 2. A message whose answer failed does not hold later ones; it is retried as below.
- **When the model is down.** A failed or unreadable answer leaves the message provisional and is not retried at once. The board read reports `sorter` with the model, `unavailableSince`, the last `error`, the count of `failures`, and how many messages were `dropped` from a full queue. After the next answer, the daemon sorts again, oldest first, exactly the messages whose answer failed or that didn't fit the queue, going back no further than 24 hours. A message the model did answer, even with no goal, is not asked again. While messages are owed a sort, it also tries once every 5 minutes, so recovery doesn't wait for a new message. The daemon logs each change between up and down once.
- **After a restart.** The daemon reads what is owed from the ledger, not from memory: when it starts, it sorts every provisional message this host captured in the last 24 hours that the model has not answered, oldest first, once it has recorded the context each of them was waiting for.

`--as` says how the message relates to what is already on the board:

| `--as` | Meaning |
| --- | --- |
| `new-ask` | A new request; its `--clause` texts become its clauses |
| `extends` | Adds clauses to an existing ask, goal or the project |
| `constrains` | Adds a constraint |
| `refines` | Replaces a clause's text with a new version |
| `reacts` | Reacts to something on the board: `--adopt` or `--reject` a proposed clause, `--ack` a cut |
| `delegates` | Hands an ask to another session (`--session`) |
| `decides` | Records a decision |
| `answers` | Answers an open question |
| `conversation` | Not a request; nothing is added beyond an optional `--clause` note |

Use the person's own words and their broadest reading. Anything narrowed or left out becomes a *cut*, which the person has to acknowledge.

Each clause records where it came from:

- `stated`: the person said it;
- `inferred`: read from what they said;
- `proposed`: a session suggested it (`agenthail ledger propose`); it binds only once the person adopts it;
- `adopted`: a proposal the person accepted;
- `delegated`: assigned through delegation.

The ledger refuses a stated or inferred clause that does not point at a captured utterance of the person's.

A clause moves through states as the work goes on: `captured`, `read-back`, `owned`, `briefed`, `built`, `connected`, `merged`, `verified-live`, `reported`, or `rejected`.

```
agenthail ledger own <clause> [--session <id>]
agenthail ledger progress <clause> --ref <commit|file|PR|evidence>
agenthail ledger wait <clause> --condition "..." --deadline 4h
```

The bare `agenthail ledger` command shows goals, open asks, decisions and provisional words. `ledger goals`, `ledger asks` and `ledger ask <id>` show more detail.

### The turn gate

At the end of a turn, a session that owns clauses in a project that is enabled or granted to it is held until it does one of these:

- reports progress on its clauses;
- records a wait;
- depends on someone else's work.

Provisional words never hold a turn. The gate does not hold a session while the person has spoken to it in the last 10 minutes. After 3 holds on the same clause, the clause is waived so a session is never stuck.

### Narrowing checks and cuts

`agenthail ledger check <goal>` queues a narrowing check. A sandboxed session compares the goal's clauses with the person's words and raises what is missing as cuts. A cut stays on the board until the person acknowledges it (`attach --as reacts --ack`). It is withdrawn when a clause taken from the words it was raised from covers it (`attach --covers <cut>`).

## Questions

A session that needs the person to decide something records a question instead of guessing:

```
agenthail ledger question --to <goal|ask|clause|item|project> "Index titles only, or bodies too?" \
  --recommendation "titles only" --default "titles only" --deadline 4h --kind scope [--keeps-breadth]
```

The question is an ask for the person on the asking session's row, with the recommendation and the default as its options and room for their own words. They are notified when it is asked. Their answer is recorded as their utterance and attached to the question as its answer, and the asking session gets one message with it. An answer recorded another way (`attach --as answers` with words the person typed) closes the ask. `agenthail ledger questions [--all]` lists open questions, and with `--all` the answered ones too.

A question to a work item is about that item: it takes the goal of the item's clause, a deleted item is refused, and while the person's ask is open the item alone waits on `person` in the Waiting on you lane, and Needs you names it. It stays a ledger question with these rules, not an agent's ask recorded on the item.

If nobody answers by the deadline:

- A `scope` or `framing` question with `--keeps-breadth` applies its default and records the decision. The ask expires, and the asking session gets one message naming the default.
- Any other `scope` or `framing` question records its default as a cut the person must acknowledge. Its ask stays open.
- An `outward` question never acts on its own. Its ask stays open.

### Decisions

A question with `decides` is a decision, with revisions, comments and the views it rests on. Its kind sets who decides it:

| `decides` | Decided by | Rests on |
| --- | --- | --- |
| `spending` | the person; an outward question, default "don't" | a scoped work item and at least one view |
| `user-facing`, `feature` | the person | a scoped work item and at least one view |
| `intent` | the person: one direct question when their words leave the intent open | anything |
| `routine` | the project's lead, with its reason and basis | anything |

A decision has no deadline unless it is given one. Over HTTP and MCP, `/api/v1/ledger/question` (op `question`) takes an `action`:

- `ask` (the default) records it, at revision 1, with `options` [{label, does}] and `views` [{sessionId, name, version}].
- `revise` is the asker's: what `changed`, the comments it `answers`, and any new text, recommendation, options or views. It becomes the next revision.
- `comment` adds a comment on the revision shown, general or on a `view` with the `quote` it is about. An open comment on the current revision blocks answering it until a revision answers the comment.
- `dismiss` needs a `reason`, which the asker is told.
- `decide` is the lead's, with `asLead`, for a routine decision: the `answer`, the `reason` and the `basis` it rests on.

An answer names the revision it read (`attach --as answers --revision <n>`); an answer to an older revision is refused as stale.

## Work items

Work items are the project's tasks. *Asked* work hangs off a clause, so it traces to the person's words. *Found* work is work a session came across, such as a bug it hit: it has no clause, and it stays out of the person's intent (goals, asks, the turn gate and the checker) until it is linked to one.

```
agenthail ledger work add "add the index" --clause <clause>       # asked work
agenthail ledger add "index build leaks a handle" --type bug --priority P1 --found-in <item>   # found work
agenthail ledger work link <item> <clause>  # found work the person wants becomes asked work
agenthail ledger work link <item> <other clause> --reason "..."  # move asked work linked to the wrong clause
agenthail ledger work edit <item> --priority P0 --label perf --unlabel db --text "..."
agenthail ledger work claim <item>          # waits for the item's dependencies
agenthail ledger work block <item> --reason "..."
agenthail ledger work submit <item>         # in_review
agenthail ledger work approve <item>        # or reject; done after approval
agenthail ledger work review-pass <item> --reason "..."   # the project's lead hands the review to the person
agenthail ledger work dep <item> --on <other item>
agenthail ledger work handoff <item> --done "..." --remaining "..."
agenthail ledger work release <item>        # give back an item you hold, open for the next session
```

Every `ledger work <command>` can also be written without `work`, as in td: `ledger list`, `ledger show <item>`, `ledger add` (or `create`, `new`), `ledger edit` (or `update`), `ledger start` (claim), `ledger review` (submit), `ledger close`, `ledger delete`, `ledger reopen` and the rest. `agenthail ledger help` lists them all, and so does an unknown command. Every item has a type (`task`, the default, `bug`, `feature`, `ui-change`, `research`, `model-run` or `idea`) and a priority from `P0`, the most urgent, to `P3` (default `P2`), and can carry a description, acceptance criteria and labels. `--found-in` names the item or clause the work was found from. Any session may move an item that hangs off a clause to another live clause with `work link` and a `--reason`; the item's timeline records the move and the reason, and the item then shows under the new clause only. When the move leaves the old clause with no work that is not closed or deleted, the reply says so (`C139 now has no work`), so an ask is not left without work by accident. A moved item belongs to the clause it moved to: if the person's words behind the clause it moved off are later reclassified, the item stays; if the words behind the clause it moved to are reclassified, the item becomes found work again rather than going back.

An item moves through `open`, `in_progress`, `blocked`, `parked`, `in_review` and `done`. Work that will not be done is closed instead, with a reason: `agenthail ledger work close <item> --reason "duplicate of <item>"` (the reason starts with `duplicate`, `wontfix` or `obsolete`). Work nobody holds that was finished elsewhere, such as an imported issue that already shipped, is closed as done with what finished it: `agenthail ledger close <item> --reason "done: PR #12"` takes an open or blocked item with no assignee straight to `done`. A reason that starts with none of these words, such as `--reason "finished in PR #12"`, is read as done, and the readback says so. Claimed work is finished through `submit` and review. `delete` hides an item from every list and `restore` brings it back; `reopen` takes a done or closed item back to open. Closing or deleting an item frees the items that wait on it, and closing work never closes the clause above it.

Claimed work whose holder will never finish it, because its session was archived or is gone, is taken over by another session: `agenthail ledger work takeover <item> --then release|submit|done --reason "..."`. `release` puts it back to open for the next session. `submit` sends it to review with the taker as its submitter, so a third session or the person approves it. `done` finishes it outright, and only when the item's log holds a `PR merged: <url>` line that Agenthail's PR watcher wrote for a PR linked to that item; a log a session typed does not count. A PR is linked to the item its link names (`agenthail pr link <pr> --item <item>`, or `item` on `agenthail_pr`; add `--project`, or `project`, when the session holds an item with that id on two ledgers), else to the session's only item in progress, else to none. The daemon judges the holder when the request is made, asking the paired host the holder runs on: `archived`, `gone` (no host knows it, and every paired host answered), `live`, or `unknown` (a host did not answer). The item's timeline records who took it over, from whom, that judgment, the reason and, for `done`, the PR. A live or unknown holder is refused: ask it to hand the item off, or the person takes it over by passing their words with `--utterance <id> --force`. An agent takes over under its role's `work-takeover` decision: by default a project's coordinator may, and the person is told; a worker may not, and asks the person instead. The person's words, passed with `--utterance`, decide in place of the role.

Who reviews an item in review. In a project without a lead, the person does: the item is in Needs you (`GET /api/v1/decisions`, kind `review`) and pushes once, `"<title> is ready for your review"`. In a project with a lead, the lead reviews first, and the item stays in the lead's list (`leadHandling`), out of the person's Needs you and without a push. The lead approves or rejects it as any session does, or hands it to the person with `agenthail ledger work review-pass <item> --reason "<what the person decides>"` (MCP: `agenthail_ledger_write` work action `review-pass`, with `itemId` and `reason`). Only the project's lead may pass a review on. The pass holds until the item leaves review, so an item sent back and submitted again goes to the lead first again. Nothing the lead is doing, busy, waiting on the person or holding its own open ask or prompt, takes a review from it, and a review never falls through to the person on its own: only the lead's pass sends it there. A lead that is archived keeps its reviews until the project has a new lead, which then holds them. This holds wherever the lead runs: a ledger kept on one computer gives its reviews to a lead on another paired computer. A lead that did the work itself cannot review it, so its review goes to the person. The person approves or sends back from Needs you; their words are recorded as said to the item's holder, and the holder is told. Every item counts its submits (`submit`: 1 the first time it goes into review, one more each time it goes back in), so a review can name the one it read: `agenthail ledger work approve <item> --submit 2` (`--submit <item>=<n>` for each item of a batch, and for each item in review under a feature; `submits: {itemId: n}` over MCP and HTTP). A review that names submits is refused when an item it decides was sent back, submitted again or approved since, or, approving a feature, when an item under it went into review since, and nothing it names is decided. A review that names none decides whatever is in review.

Two kinds of notes attach to an item:

- `agenthail ledger work comment <item> "..."`: anyone can comment.
- `agenthail ledger work log <item> "..." [--type progress|blocker|decision|hypothesis|tried|result]`: the running log of the session holding the item.

`agenthail ledger work <item>` shows everything a session picking the item up needs in one read: its fields, the clause it serves with its ask, goal and the person's own words, where it was found, what it waits on and what waits on it, any handoff, and its full timeline of state changes, edits, comments and log entries. `agenthail ledger list` lists unfinished items, and `--all` adds done and closed ones. `agenthail ledger search <words>...` finds items in any state but deleted that have every word somewhere in their id, td id, text, description, acceptance criteria, labels, comments or logs. Both take the same filters:

- `--state`, `--type` and `--priority` take one value or a comma list (`--priority P0,P1`).
- `--label` can be repeated, and an item must have every label given.
- `--assignee <session>` or `--mine`, `--clause <id>`, and `--found` for found work only.
- `--sort id|priority|created|updated` (newest first for the dates) and `--limit <n>`.

`agenthail ledger status` (or `ledger current`) is where a session stands, in one read:

- the items it holds, each with its newest log line, any handoff's remaining work, and its unfinished children with who holds them;
- items a reviewer sent back to it, with who rejected them and why, until it submits them again;
- items it holds that are blocked or wait on unfinished dependencies;
- what it submitted that waits for review;
- others' work in review that it could review, most urgent first (ten at most, with the total);
- the top three of `ledger ready`.

It is about the calling session; `ledger status <session|@alias>` shows another one, and `--json` prints the same as the `status` view of `agenthail_ledger_read`. A Claude or Codex session that starts, resumes or compacts while holding work is told which items it holds and how to log to them, and for an item sent back from review, who sent it back and why.

Every command that takes an item also takes an imported item's td id, with or without the `td:` prefix: `ledger show td-1a2b3c`, `ledger close td-1a2b3c --reason "done: PR #12"`, `ledger dep td-1a2b3c --on td-4d5e6f`. Only the whole id matches.

Comments and logs stay on the item when the clause above it is cut, and they survive a rebuild. When the person's words behind a clause are retracted, asked work added under that clause goes with them, notes included, and the board lists it among the retractions; found work that was linked to the clause goes back to found.

### Scoping before a change

Before a change is made, the item's type says what has to be mapped out, and `submit` is refused until it is. `agenthail ledger work <item>` lists what is still missing.

| Type | Needs before submit |
| --- | --- |
| `feature` | problem, prior art, current behavior, before and after, what must not change, examples, an example where two readings of the ask disagree, an assumption, alternatives, authority |
| `ui-change` | prior art, current behavior, before and after, what must not change, examples, an assumption, authority |
| `bug` | problem, current behavior, before and after (expected against actual), what must not change, examples |
| `research` | problem, prior art, method, examples, a splitting example, an assumption |
| `model-run` | problem, prior art, method, the dataset (counts, sources, gaps, how it was verified), a pilot, the cost, examples, a splitting example, an assumption including one that would make the run worthless if false (`--kill`), authority |
| `task`, `idea` | nothing |

```
agenthail ledger work scope <item> --section "prior-art=the shared selector already picks an account" --section "method=..." \
  --assumption "the reader opens full text => count excerpt reads in the pilot log" --kill "every source is in the corpus => compare counts with the source list"
agenthail ledger work procedure --type model-run --section dataset-sources --as-lead   # this project's model runs also need dataset-sources
```

What must not change, examples and splitting examples count when they are on the item's ask (`attach --as preserves` and `--as example`) or written as a section of the same name. An assumption is unverified until evidence settles it. Items under a feature that is scoped need no scoping of their own, and items added before scoping existed need none.

### Repeats on add

Every add, from `ledger add`, `agenthail_ledger_write` or another host, answers with the five past items closest to the new one, in any state but deleted, so a repeat of earlier work, including work closed as `wontfix` or `duplicate`, is seen when it is filed. Each shows its id, state and, once done or closed, its reason (`similar` in JSON and over MCP):

```
Similar items already filed:
  proj-W12  closed  0.83  Large uploads stall on a slow link
      wontfix: uploads move to the resumable client
```

Items are matched on their title, description, close reason, comments and logs, so an item whose title names a symptom is still found by the cause recorded in its notes. Keyword matching with stemming always runs. With an embeddings endpoint configured, matching also compares meaning, and the number after the state is that similarity, from 0 to 1. The endpoint is any OpenAI-compatible `/v1/embeddings` service, named in `~/.agenthail/config.json`:

```json
{"ledgerEmbeddings": {"url": "http://192.0.2.10:8100", "model": "example-embed", "holdAbove": 0.80}}
```

- **Holding an agent's add.** When an agent's add is at least `holdAbove` (default 0.80) similar to a past item, it is not added. The agent is shown the matches and either sends the same add again with `confirmNew: true` (`ledger add --confirm-new`), or comments on or links the item it repeats. A step added under `--parent` is never held for resembling its parent or the parent's other steps. The person's adds and an extension's are never held, and without an endpoint, or while it fails, matches are only shown.
- **Cost.** The daemon embeds each item's texts in the background as they are written, for the ledgers this host keeps, and stores the vectors, so an add makes one embeddings call, for its own text, and waits at most 3 seconds for it. Changing `model` embeds everything again. The first run embeds the whole ledger; on a ledger of about 1,000 items with 3,500 comments and logs that is a few minutes.

`go run ./cmd/similar-eval -items <file>` measures the matching on a real ledger: it reads `agenthail ledger list --all --limit 0 --json` output, takes every item closed as a duplicate of an earlier one, and reports how often the earlier one is among the five shown when the repeat was filed, with only what existed then. `-url` and `-model` add the embeddings and report how many adds each threshold would hold; `-cases` adds repeats the ledger did not record.

### Parking work

Work that should wait for another day is *parked*, with why. A parked item has no assignee, is not offered by `ready` or `next`, and cannot be claimed until it is unparked. Items that depend on it keep waiting. A clause whose unfinished work is all parked does not hold its owner at the end of a turn.

```
agenthail ledger park <item>... --usage claude[:<root>]|codex   # waits for that provider's usage headroom
agenthail ledger park <item>... --later "after the release" [--until 2026-12-01|7d|2w]
agenthail ledger park <item>... --person "Titles only, or bodies too?" [--ask <ask id>]   # waits on the person's decision
agenthail ledger park <item> --idea --utterance <ref> [--goal "..."] [--plan "..."] [--first-test "..."]   # the person's idea, in their words
agenthail ledger attach <utterance> --as idea --clause "<title>" [--goal "..."] [--plan "..."] [--first-test "..."]   # a new idea from the person's words
agenthail ledger unpark <item>...
```

Each item is parked on its own: a refused one is named and the others still park, and the command fails so the session sees it. Every kind takes `--why` and `--until`. An idea keeps the ref of the person's captured words, and the ledger refuses one that names no captured utterance; the goal, plan and first test are the session's free-form shape of it. `attach --as idea` turns the person's words into a new work item of type `idea`, already parked, and attaches the words to it like any other attach. It is found work under no goal, so it stays out of goals, asks and the end-of-turn check until it is linked to a clause with `work link` or the person's words are attached as a new ask. A work item can't be added or edited into an idea any other way.

Claimed work is parked by its assignee, or for it with `--for-session <session>`, as when a session has run out of usage and cannot make the call itself. Parking claimed work takes the same `--done`, `--remaining`, `--decisions` and `--uncertain` as a handoff, so whoever picks it up reads where it stopped in `ledger work <item>`. `unpark` returns the item to open with that handoff, for the next session to claim. `close`, `delete` and `edit` work on parked items too.

A park is a `work_item.state` event carrying `park` (`kind`, `why`, `revisit`, the parking `session`, and `usage`, `idea` or `person`), so it replicates like any other state change.

`agenthail ledger backlog` lists parked work, with the items that can come back first, and says why each one waits. Unpark is still a choice: the backlog never unparks anything itself.

- Usage work can come back when its provider's reading shows headroom again on the host it named, or when its `resetsAt` has passed. Headroom means under 90% of both the session and weekly windows, the same test as the offer to move a limited Claude session to another account. When work is parked for usage, the host that takes the write records itself, the Claude root (when none is named, the one the parked session hit its limit on, otherwise the primary one) and, if the provider is at its limit, the reset time from its own reading. A write that goes on to another host's ledger carries that reading with it. A reading older than an hour counts as no reading. With no live reading, the item comes back after that recorded reset, and with neither, it waits.
- Later work can come back on its `--until` date. Without one, it waits until someone unparks it.
- An idea waits until someone takes it up.
- Work waiting on the person comes back once the ask it names (`--ask`) is answered. Until then it is listed in the person's Needs you, as a row of its own under the session that parked it. While that ask is still open, the ask's own row stands for it. An ask that expired unanswered leaves the item in Needs you, and work parked with no ask stays there until someone unparks it. Only the host that keeps the ledger lists it, so it shows once when several computers' pages are merged. The host that takes the park records itself as the ask's host when it holds that ask, and each sweep it tells the ledger's owner the state of its asks, since the owner may not be able to reach it.
- A parked item with unfinished dependencies still waits on them.

`--kind usage,later` keeps those kinds, and `--ready` keeps the items that can come back. The read goes through the daemon, because it holds the usage readings. The same list is `view=backlog` on `GET /api/v1/ledger` (`kind`, `ready`) and `view: backlog` in the MCP ledger read. The ETag covers readiness.

The board's `backlog` counts parked items and how many can come back, in total and by kind. The daemon checks readiness every 30 seconds, from the usage readings it took last, and sends `ledger.changed` when an item turns ready or stops being ready.

When a project's coordinator gets a prompt, the session-context hook (`UserPromptSubmit`) adds one line to its context naming each item of the project it coordinates (not of the checkout it is working in) that has become ready since it was last told, for example `Backlog: widget-W12 ready (later: its revisit date came), parked by <session>.` The hook asks the daemon at `POST /api/v1/ledger/backlog-line` only for a session that is a coordinator. Each item is named once each time it turns ready, even when two copies of the hook run for the same prompt. The mark is kept on this host only, in its registry, and is dropped when the item stops being ready. Only the coordinator is told, and nothing unparks or starts a session.

`agenthail ledger backlog --triage [--days N]` lists open or blocked items that nobody holds and that have had no activity for N days (14 by default), to park them in a batch with `ledger park <id>...`. It is `view=triage` (`days`) on the same endpoint.

### Sub-items

An item can be a step of a bigger one. `ledger add "<text>" --parent <item>` adds it under that item, on the parent's clause, or as work found in the parent when the parent is found work or its clause is no longer in scope. It takes no `--clause` or `--found-in` of its own. `ledger edit <item> --parent <other>` moves an item under another, keeping the clause or origin it already had, and `--no-parent` takes it out. The parent is the item's `parent` field (on `work_item` when it is added, on `work_item.edit` when it moves), and each item lists its `children`, so it replicates like any other field.

A parent waits on its children as it waits on its dependencies:

- It is not in `ready` while a child is unfinished; its open children are.
- It cannot be submitted, approved, closed or deleted while a child is unfinished. The refusal names each one, for example `widget-W12 has 2 open children: widget-W13 in_progress, widget-W14 open`. Claiming it stays allowed, so a session can hold the whole piece while others take the steps.
- A finished parent takes no new children, and a closed or deleted child of one is not reopened or restored until the parent is reopened.
- Making an item a child of something it already waits on, or a dependency of its own child, is refused as a cycle.
- The critical path counts children as steps.

`ledger show` lists the children and how many are finished. `ledger tree [<item>]` prints unfinished items nested under their parents (`--all` adds finished ones), and `ledger list --parent <item>` lists one item's children. `ledger dep <item> --on <other> --remove` drops a dependency (`work_item.undep`).

To pick up work:

- `agenthail ledger work ready` lists open items whose dependencies and children are settled, the most urgent first and then the ones that unblock the most.
- `agenthail ledger work next` shows the first of those.
- `agenthail ledger work critical-path` shows the longest chain of unfinished items.

### Moving over from td

`agenthail ledger import td [<path>]` reads a td database, read-only, and brings its open, in-progress, blocked and in-review issues over as found work. Each item keeps its title, type, priority, description, acceptance criteria and labels, plus its comments, logs, handoffs and reviews, at their original times and with the td session that wrote them. `--all` also brings closed issues, as done. The default path is `.todos/issues.db` in the current directory or the nearest parent that has one, and `--dry-run` shows what would come over without writing anything, leaving out what this host's copy of the ledger already holds.

The import maps td onto the ledger as follows:

- An epic becomes a `feature` labelled `epic`, and each issue under a td parent becomes that item's child.
- td dependencies become dependencies. One that would make a cycle is skipped and listed.
- `P4` becomes `P3`.
- In-progress and in-review issues come over open: their claims were td sessions, which cannot submit or hand off in the ledger.
- A log type the ledger does not have becomes a progress log whose text starts with that type.
- An open or blocked issue deferred to a future date arrives parked for later (`deferred in td`), coming back on that date. A defer date that has passed is dropped, and the issue arrives open.
- `agenthail ledger import td [<path>] --fix-parents` puts items already imported under their td parents, for a ledger imported before parents were kept, when each link became a dependency of the parent on its child. It drops that dependency and records the parent, as ordinary events, imports nothing new, and changes nothing on a second run. It needs the td database the items came from.
- Deleted issues, points, sprints, minor flags, due dates, and td's notes, boards, file links and work sessions are not carried over. The import lists how many of each it left behind.

Each item records the td issue it came from (`imported from td:td-1a2b3c` in `ledger work <item>`), and running the import again skips issues already imported, so an interrupted import can simply be rerun. Imported items are found work until they are linked to a clause of the person's.

## Keeping a ledger on another host

By default each host keeps its own ledger. To share one project's ledger between two paired hosts, say a laptop and a server, make one of them the **owner**:

```
agenthail ledger owner server     # run once on the laptop, per project
agenthail ledger owner            # show the owner, sync cursor and replay backlog
```

Joining a folder on another computer to a project (`agenthail project add <path> --host <host> --join <project>`) assigns the owner for you: the joined computer's ledger of the project becomes a replica of the one the project's computer keeps.

Nothing changes on upgrade: a project you do not assign stays local. You assign each project separately, and different projects can have different owners. If the laptop already holds history for the project, that history moves to the owner. This works only while the owner has no history of its own for that project.

Once a project has an owner:

- **Writes that create an ID** (goals, asks, clauses, cuts, decisions, work items, questions) go through the owner, so IDs never change.
  - If the owner cannot be reached, the write is refused. The message names the owner and says nothing was recorded; retry once it is back.
  - A write the owner refuses because it runs an older release than the laptop, and does not know a key the laptop sent, is refused as outdated: the message names both releases and the host to update. A request with a key neither host knows, such as a handoff's `done` sent outside `handoff`, is refused on the laptop before it is sent, and the message says where the key belongs.
- **Everything else** (captured words, comments, logs, gate results) is recorded on the laptop first and replayed to the owner when it is reachable.
  - A laptop that travels keeps capturing offline and catches up on reconnect.
- **The laptop pulls the owner's log** and keeps its board in the owner's order. Both hosts end up with the same log, event for event, and every write lands once.

Assigning an owner runs in two phases, so a failure partway never leaves only one host thinking it owns the project:

1. The owner holds a pending claim, which is not ownership.
2. The laptop commits locally.
3. The laptop confirms, and the owner commits.

If the confirmation is lost, `ledger owner` says the assignment is not confirmed yet, and sync confirms it once the owner answers. If the owner refuses, or refuses a key in the confirmation while it runs the same or a newer release, the laptop keeps its ledger alone again. Moving a ledger to a different owner later is not supported.

### When the owner goes back to an earlier copy

Restoring the owner's registry from a backup takes its latest events away, and it then gives their positions and ids to new ones. Before a paired host sends or pulls anything, it compares the part of the log both have. Being behind, or an owner that is offline or cannot answer, is not a difference, and syncing goes on as usual.

When the logs do differ, the owner's version is the right one if a restore explains the difference: everything before it is identical, and from there the owner either has nothing or has later events. The host then:

1. Writes the events the owner lost to `~/.agenthail/ledger-set-aside/`, one JSON event per line after a header.
2. Replaces that part of its log with the owner's in one step. A crash in between changes nothing, and the next sync does it again.
3. Sends the person's messages captured on this host to the owner again. Anything else, such as a comment on an item the owner no longer has, stays in the file. So does an event not yet sent that names such an item.
4. Tells the project's lead once: how many events, which file, and which ids no longer name what they did.

It does this alone only when the owner still has at least half of the events they shared, lost at most 2,000, and none of those is older than 7 days. Otherwise it stops syncing that ledger, tells the lead once and changes nothing. Messages are still recorded on the host, and writes that need the owner are refused with the reason. An event from the same moment with different content on the two hosts is no restore: the host only reports it, and sends nothing until it is settled.

To take the owner's version anyway, run this yourself on the host, outside every session:

```
agenthail ledger owner --accept
```

It writes the file first, says how many events leave the host, and asks before it goes on.

When it is the paired host's own registry that goes back, the host loses its latest events and starts numbering new ones where the lost ones began. The owner drops an event whose number it already has from that host. So after a start the host sends nothing of a ledger until it has pulled all of it once, which brings its lost events back. A new event whose number turns out to be taken gets another one, and both are kept.

A host on an earlier release may already have sent such events and count them as delivered. It finds them as a difference in the logs: the owner has another event from this host under the same number. If that explains every difference, the host gives its own events new numbers, sends them again and tells the project's lead once how many of the person's messages were among them. Otherwise it only reports the difference, as above.

After going back to an older Agenthail with `agenthail registry restore`, the older release does the syncing, so it must have both repairs. On a paired computer, the first release with this section in its docs is the oldest one that is safe to go back to.

### Checking that two hosts agree

On every pull, the owner sends a digest of its log through the laptop's new cursor. The laptop compares it with a digest of its own log over the same range. If the two differ, the laptop finds the first owner position where they diverge, and doctor reports it. Each host keeps a running digest and adds only new events to it. It hashes its whole log at the first pull after the daemon starts, when a stored event gains or loses its owner position, after a repair, and at least once an hour, so an event altered in place is found within the hour. The laptop also hashes its whole log before it reports a difference.

To check by hand, run on each host:

```
agenthail ledger digest [--project <project>] [--through <owner position>]
```

It prints the number of events and a sha256 through an owner position. The default is the sync cursor on a replica, and the end of the log on the owner. Run it with the same `--through` on both hosts; equal digests mean equal logs.

The digest covers, for each event in owner order:

- its position;
- its origin host and sequence;
- its type, ref and actor;
- its creation time;
- its payload bytes.

## Reading the ledger from another program

Sessions read the ledger with the `agenthail_ledger_read` MCP tool, their own project's unless they name another in `project` that their role reaches; a remote agent identity, which is in no project, always names one (see [Ledger reach](maintainers/mcp.md#ledger-reach)). Other clients use the daemon's HTTP API, which answers from the same code, so the two always agree.

```
GET /api/v1/ledger?projectKey=<key>                         # the board
GET /api/v1/ledger?projectKey=<key>&view=work&state=open&q=index
GET /api/v1/ledger?projectKey=<key>&view=work&since=<version>  # only the work that changed after a version
GET /api/v1/ledger?projectKey=<key>&view=item&id=<item or ask>
GET /api/v1/ledger?projectKey=<key>&view=words&id=<utterance ref>&context=2
GET /api/v1/ledger/events                                   # ledger.changed, one per project when it changes
```

- **Projects.** `projectKey` takes a ledger key, the `id` the snapshot lists a project under (`p-…`, `repo:…`, a checkout's local id), or a project's name, on this route, `/api/v1/ledger/g2`, every ledger write, and as `project` on `/api/v1/ledger/search`, as the CLI's `--project` does. A name several projects share is refused with `400 ambiguous_project` and their ids; a project that keeps no ledger, and a key no project or ledger answers to, are refused with `404` and the forms `projectKey` takes, never read as an empty ledger. The daemon reads an id as that project's ledger, which is not always its repository key: an added project's ledger stays under `project:<id>` after it gains a repository. Each snapshot project carries that key as `ledgerKey`, and the answer's `projectKey` names it, so match `ledger.changed` events against it.
- **Views.** `view` is one of:
  - `board`, the default: capture state, sync state, counts, parked work by kind with how many can come back (`backlog`), the first page of goals, and the newest five provisional words with their total (`provisional`), how many messages were filed automatically and overridden (`autoFiled`), and, when a sorter is configured, its health (`sorter`);
  - one list, paged: `goals`, `asks`, `decisions`, `questions` or `work`;
  - `ready`, the ranked next work;
  - `backlog`, parked work with whether each item can come back and why (`kind`, `ready`), and `triage`, unowned open or blocked work idle `days` days (14 by default), as `agenthail ledger backlog` prints them;
  - `item`: one work item with its context, or one ask, as `agenthail ledger show --json` prints it.
  - `status`: where the session `id` stands, as `agenthail ledger status --json` prints it. Over MCP, `id` defaults to the calling session.
  - `words`: one captured message, what was typed and what was quoted, and with `context` (0 to 20) the turns around it from the session's journal, as `agenthail ledger words --json` prints it. Only the host that captured the message holds those turns; asked elsewhere, it answers `409` naming that host. `agenthail ledger words` reads through this view, so it needs the daemon running.
- **Work filters.** With no filter, the `work` view lists every work item, settled and deleted ones included. With any filter, it selects as `agenthail ledger list` does: `q`, `state`, `type`, `priority`, `label`, `assignee`, `clause`, `found` and `all`.
- **Paging.** Lists are ordered by id and paged with `limit` (1 to 100) and the `nextCursor` of the previous page. A page starts after that id, so items added meanwhile don't shift it. A page also ends early when the next entry would take it past the reader's size limit (16 KiB over MCP, 1 MiB over HTTP). An item that alone exceeds that limit, on a page or in the `item` view, keeps the newest timeline entries that fit, and its `timelineOmitted` counts the older ones left out; `agenthail ledger show` prints the whole timeline.
- **Reading only what changed.** An unfiltered `work` view carries a `version`. Send it back as `since`, or send a version from the change stream, to get only the items that read differently now, whatever changed them:
  - The answer has `partial: true`, the changed items whole in `work`, the ids of items that left the ledger in `removed` (on the first page only, and only when there are any), and the new `version`. An item that was deleted is still an item: it comes in `work` with `state: "deleted"`. When only something other than work changed, `work` is empty.
  - Replace items by `id`. Pages work as in a full read: send the same `since` with each `cursor`, keep the first page's `version`, and use it once the last page is in. A change made between pages comes with the next `since`, so an item can come twice.
  - A version the daemon does not know, such as one from before it restarted or from another daemon, is answered as a full read with `partial: false`. If a later page of a partial read has no `partial: true`, drop that read and start a full one. A daemon older than this ignores `since` and sends no `partial`.
  - `since` with a work filter or another view is refused with `400`.
- **Caching.** Every answer carries an `ETag`, a hash of its exact bytes. Send it back as `If-None-Match` and an unchanged answer is `304 Not Modified`. Two different answers never share a tag, including after the daemon rebuilds a board from the log.
- **Sync.** On a host that replicates the ledger, the board's `sync` shows the owner, the pulled cursor, writes not yet replayed, the owner's head as last seen, and how far behind that is. While the two logs differ, it shows `log: "mismatch"` and `firstDifference` in place of `behind`. A write from this host goes to the owner, and the daemon pulls right after, so a read that follows shows it. If that pull fails, the write still stands, since the owner recorded it. `sync.error` says why the pull failed until a later pull succeeds.
- **The change stream.** `GET /api/v1/ledger/events` is server-sent events, and keeps no history:
  - On connect, it sends a `ledger.changed` event with the current `version` for every project with a ledger. The version is a string to compare for equality or send as `since`; it changes whenever a work item or the board reads differently, and when the daemon restarts.
  - After that, it sends one event per changed project at most once a second, however many events were written meanwhile. A client that reads slowly gets the newest version of each project it missed, and is never dropped.
  - A client that reconnects should refetch what it shows.

## The Work page

Each project's view in the dashboard has a Work section: the project's ledger as the person reads it, without the ledger's own terms. It opens with a board of the work in flight. Each item in progress, in review or blocked sits in exactly one lane, the first that matches:

| Lane | When |
|------|------|
| Waiting on you | an ask about the item is open with the person, or its holder has an open ask to the person about no item in particular |
| CI failing | a PR the item's log names is open and its checks fail |
| Waiting on CI | such a PR is open and its checks are still running |
| In review | the item is in review |
| Blocked | the item is blocked, or waits on an item not yet done |
| Working now | its holder session is busy |
| Held, not running | anything else |

The Waiting on you lane also lists work parked on a question for the person. A card shows the item's title, its holder by alias with whether that session is working, idle or ended, its PR with checks and review, and how long it has been in its state (for an ask, since the ask was raised). Opened, it shows the asks, every PR with a link, why it is blocked or what it waits on, and the newest line of its log. An item is tied to a PR only by the line the PR watcher writes to the item's log when its holder links the PR (`PR opened: <url>`, or `PR merged:` or `PR closed unmerged:` for a PR that had already ended), until a `PR unlinked: <url>` line unties it; a PR is never guessed from sharing a holder. A session's own log line that reads the same counts for nothing, as in the desktop app. A URL also counts only when this host has that PR linked, so a PR linked on a paired host shows on that host's page. Checks and review are this host's last read of the PR. When two sessions have the PR linked, the page and the desktop app show the same copy: one still watched and read since its watch last turned on, before one that is not, then the one a read changed last, then the first session by id.

Below the board come set-aside work that can come back now, with why (its revisit date came, usage is back, the person answered), the same items the backlog lists as ready and a coordinator is told of; then up next and set aside, each with its title, the first line of its description, the words of the person's it serves, and who holds it by alias. Last, the 20 most recent items done in 30 days, with who checked each. Answering stays in Needs you. The page is read-only. It follows the ledger's changes as they land, and a holder going busy or idle, a PR's checks or review, or an ask changing what the board shows, read at most once a second.

The daemon builds the page in and serves it on its own local port, the way an extension's page is served, so the apps can show the same page inside a project. `GET /api/v1/extensions` names that port under `builtIn.ledger` (`port`, `entry`, `published`); it is not listed among the extensions, and no extension folder can be named `ledger`. On that port:

```
GET /?project=<project id>                 # the page
GET /ledger?project=<project id>           # what it shows, as JSON, with an ETag; held items under board.<lane> with their flight
GET /events?project=<project id>           # ledger.changed for that project only, also when its board changes
```

The project id is any id the project list names the project by: a repository project's key, an added project's id, or one of its checkouts' `projectId` (`implicit:<folder>`, bare or with its host's id and `::` in front). The daemon looks a checkout's id up in the sessions it has seen there, on this host or a paired one, and finds the ledger the way sessions in that project do. A project with no ledger yet reads as an empty list. Like an extension page, the port answers only for this machine's own names, and asks for `read` scope. `GET /api/v1/extensions?host=<paired host>` gives a paired host's Work page a local port of this daemon's, as it does that host's extension pages, so a Mac can show the Work tab of a project on a server.

## Doctor

`agenthail doctor` reports on the ledger:

- **Prompt hooks:** one line per Claude config root whose prompt hook is missing or outdated, meaning terminal words are not captured live. It names the project whose ledger is enabled there.
- **Ledger sync:** one line per project kept on another host:
  - the owner and whether it is connected;
  - when it last synced, and how many owner events this host is behind;
  - how many local events are waiting to replay;
  - the last sync error;
  - the log check: whether the log matches the owner's through the cursor, or the first owner position where they differ. While they differ there is no count of events behind;
  - events set aside after the owner went back to an earlier copy, with the file that holds them and the ids that no longer name what they did. The lines go once the file is moved or deleted;
  - why syncing is stopped, when it is, and the command that takes the owner's version.

`agenthail doctor --json` returns the same under `ledgerSync`. Each entry has these fields:

| Field | Meaning |
| --- | --- |
| `owner`, `ownerName`, `ownerState` | The owner host and whether it is connected |
| `cursor`, `ownerHead`, `lag` | How far this host has pulled, the owner's latest position, and the gap. `lag` is left out while the logs differ |
| `unreplayed` | Local events not yet replayed to the owner |
| `syncedAt`, `lastError` | The last successful sync and the last error |
| `log`, `logThrough` | `match`, `mismatch` or `unchecked`, and the owner position checked through |
| `firstDifference`, `logError` | The first owner position where the logs differ, or why the check failed |
| `stopped`, `held`, `reusedIds` | Why syncing is stopped, or why this host sends nothing, and the ids the owner has given to something else |
| `setAside` | Each file of events set aside: `file`, `events`, `resent`, `at` and its `reusedIds` |

A mismatch, a failed check, an unreachable owner or a sync error makes doctor exit non-zero.
