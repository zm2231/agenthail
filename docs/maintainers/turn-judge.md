# Turn judge

The turn judge reads how each turn ended and records what it finds. A local model answers four questions about the reply, and the daemon stores the answers next to what it knows itself about the work still going on. The judge is built in layers. The first records judgments, and the second shows each turn's state on its session row. The thresholds for later layers are set from these records.

## Turning it on

It is off until `~/.agenthail/config.json` names a System One endpoint:

```json
{"turnJudge": {"url": "http://192.0.2.10:8100", "model": "d1-3b"}}
```

The block has the same shape as `ledgerSorter`, and both go through `internal/systemone`. A malformed block keeps the judge off, and `GET /api/v1/turn-judgments` reports the error in `judge.error`.

`promiseModel` names a different model for the promise question alone, at the same `url`:

```json
{"turnJudge": {"url": "http://192.0.2.10:8100", "model": "d1-3b", "promiseModel": "d1-3b-promise"}}
```

This is how a model tuned for the promise question is served without changing the other answers, which were measured on `model`. Without it, both calls go to `model`. A `promiseModel` that is present but blank, null or not a string keeps the judge off, with the error in `judge.error`.

## What is judged

When the observer sees a session's turn complete with a finished reply, it records one judgment for that turn. It skips stale completions, such as one read again after a restart, and failed turns.

It never judges a scripted run: a Claude CLI process (`claude-cli` runtime) whose entrypoint is `sdk-*` (`sdk-cli`, `sdk-ts`, `sdk-py`) and that has no `session_origins` row. Such a run answers the script that started it, so nobody can answer a question it ends on. The observed entrypoint is used, then the transcript's first `entrypoint` record for a run that exited before discovery read its session record, then the stored one. Agenthail's Claude host and Claude Code's background agents also report `sdk-*` entrypoints, under the `claude-host` and `claude-bg` runtimes, and they hold conversations, so only the `claude-cli` runtime counts. A judgment a run got before its entrypoint was known is dropped when the entrypoint is recorded. The same rule keeps a scripted run that stops on a permission prompt or question from opening a permission ask, since the script answers it, its observations and catalog row carry no wait, turn stop or usage limit, so it is never a stopped or limited card and its lead is never told it stopped, and a usage limit it hits does not hold its queue. An upgrade clears the stops, limits and waits already stored. So such a run never waits, pushes, moves to a lead or reaches Needs you unless it calls Agenthail's own tools to ask or to end its turn waiting, which it does on purpose.

The reply goes to the model in two parts:

- `reply`: the last two sentences of the reply. Code blocks are dropped, including an unclosed one through the end, and so is a closing block of links or `Sources:`. Each line, including each list item, is split separately. A promise to act next sits at the end, and a longer ending dilutes it. On 200 hand-labeled turns, the last paragraph raised false holds from 10 to 63 at the threshold that kept the known positives.
- `full_reply`: the whole reply, up to its last 6000 characters.

The model reads everything in a call's state, so the questions go in two calls. `promise` is asked alone, with only `reply` in its state: next to the whole reply, the model loses a promise made at the end. On 204 labeled turns, asking it beside `full_reply` ranked unkept promises barely better than chance (AUC 0.54), and asking it on `reply` alone with the wording below ranked them at 0.79. The other two questions share the second call, which has both parts.

| Name | Type | Asks |
|---|---|---|
| `promise` | probability | whether `reply` says the agent itself is starting or continuing work right now, so stopping leaves that work undone |
| `needs` | probability | whether `full_reply` asks its reader a question, or needs a decision or action from its reader; quoting or reporting a question already sent to someone or already answered does not count |
| `state` | choice | `done`, `waiting_person`, `waiting_work` or `continuing` |

`needs` reads the whole reply because the ending alone drops the words that say a question is only quoted. A worker that got its lead's answer and replied "GOT ANSWER: 1. Pick a color? Blue" has the ending "Pick a color? Blue", which scored 0.89 asked of `reply` and 0.34 of `full_reply`. The wording was measured on 253 replies: 242 recorded on a Linux build host, rebuilt from their transcripts with the same ending the judge read, and 11 written to quote or ask. Hand-labeled, 17 put a question to their reader and 74 only report, quote or say a question was already sent. With the earlier wording ("ask the person a question or need a decision or action from them"), at 0.5 on either reading, the notice in [A question no one was asked](#a-question-no-one-was-asked) went to all 17 that ask and to 59 of the 74. With this wording, on `full_reply` alone, it goes to 16 and 21, and to none of 143 other recorded turns. Of seven wordings tried, those that cut the reports further also lost questions. A one-line quote with no other words, such as "GOT ANSWER: Which branch? main", still scores 0.62 under every wording that keeps the questions. `go test -tags judge_live ./internal/daemon -run TestLiveJudge` asks a running judge, named by `AGENTHAIL_JUDGE_LIVE_URL` and `AGENTHAIL_JUDGE_LIVE_MODEL`, about recorded replies that quote or ask, and checks which would get the notice.

## What the daemon knows

The facts are read when the turn ends, not when the answer arrives, because the work a turn waits on may have finished by then:

- `backgroundRunning`, `backgroundSource`, `backgroundTasks`: the session's background tasks as the observer saw them. `backgroundSource` is empty when no task was listed. For a hosted Claude session the source is `host`: the Claude host keeps the set of live tasks from the SDK's `background_tasks_changed` messages. Codex tasks come from the app server's list of background terminals, or from the transcript when that list can't be read.
- `openAsks`, `askedOf`: the session's open asks, of any origin, and where each is routed: a session id, or `person`.
- `childrenWorking`, `children`: sessions it started that are busy or whose task is running, by id.
- `awaitedRelays`, `awaiting`: active one-time relays into the session from a live session, that is, replies it is waiting for, by the sending session's id.
- `typed`: the person typed the prompt that opened the turn into the session itself. The prompt hook reports each prompt to the daemon, which records it on the turn's `turn_ends` row as typed unless it is a message the person sent through Agenthail (the daemon holds each of those for the hook to claim), an agent's message, a task notification or a command. Codex reports the prompt under its `turn_id` when the hook gives no `prompt_id`. A session without the prompt hook never has a typed turn.

A turn with any of these will be woken again by that work, so it cannot leave a promise unkept. The judgment also keeps the turn's `end_turn` headline, if the agent gave one.

## The row

Each session row in the session view, the snapshot and the catalog stream carries `turnState {state, reason, source, turnId, pushed}` for its last completed turn, and the row's label says it. The state comes from the first of these that applies:

1. An open ask to the person: `waiting_person` from `facts`.
2. The judgment's facts, from `facts`: a worker awaiting its project's lead waits on `@lead`; any other awaited session, or a running child, is named by alias, else "a session", with "and N others" for more; running background tasks read "background work". All are `waiting_work`.
3. An `end_turn` whose `waitingOn` says what the person has to do ([work record](work-record.md#agenthail_end_turn-mcp-always-loaded)): `waiting_person`, from `endTurn`, with `reason` the `waitingOn` text, `turnId` the completed turn and `pushed` whether its push went out. A worker in a project with a lead reads `waiting_work` on `@lead`. A judgment of an older turn does not apply.
4. The judge's state, from `judge`. A worker in a project with a lead never waits on the person: the lead is who it answers to, so `waiting_person` reads `waiting_work` on `@lead`. A turn that called `end_turn` (its judgment keeps the headline) said through `waitingOn` whether it waits, so the judge's `waiting_person` never makes it wait on anyone: the row reads `done` from `endTurn`, it is not in Needs you, it does not push, and no lead is told. Needs you holds a session only when work stops until the person acts: an ask, a permission request, or an `end_turn` `waitingOn`. When such a turn reads as asking (`needs` at least 0.5), its agent is told instead ([A question no one was asked](#a-question-no-one-was-asked)). A session that never calls `end_turn` keeps the judge's state alone. A judgment whose last attempt failed reads `unjudged`, from `judge`, while a retry is pending and after the last one: nothing has read the ending, so it may still need the person, and an `end_turn` does not make it `done`.
5. An `end_turn` for the turn: `done`, from `endTurn`.

Otherwise the row has no `turnState` and keeps its usual label. The labels are "Done", "Needs you", "Said it would continue", "Ended, not checked", "Waiting on <reason>", "Waiting for <event>" and "Sleeping until <time> · <headline>". The row stays `idle`. A wait on the person, judged or from `waitingOn`, is listed in Needs you as kind `turn`, and its row carries attention kind `turn`, so it counts in Needs you and is never in Working, even while the session is busy. An idle row with such a wait reads "Needs you" even while messages are queued for it, its process is closed or it cannot be reached; the detail then says "Offline" or "Unavailable" or keeps the queued count. A busy or finishing row keeps its activity label. When the person sets it aside with Not now, it leaves Needs you, its attention and its count, and the row reads "Set aside" until the next turn changes its state.

A turn the session opens ends the wait on the catalog stream promptly. The session's prompt hook opens the turn in its own process and touches `changes/turns` next to the registry, and the daemon, when it can watch that file, re-sends the session's catalog row then; otherwise the row is re-sent on the next scan. A catalog row takes its turn from the registry under the session's lock just before it is written, and a row rewritten from its stored copy takes its turn from a view read after that copy. So `/api/v1/catalog-events` never sends a wait older than a row it already sent clear.

A judgment that lands after the turn completes republishes the row, so a paired viewer shows the host's state. The viewer never judges a mirrored session itself.

## A question no one was asked

When the judgment of a turn that called `end_turn` without `waitingOn` lands as `waiting_person` with `needs` at least 0.5, the daemon sends the session itself an `[agenthail]` notice: its reply reads as asking for a decision, but no one was asked; if work stops until someone decides, it should ask with `agenthail_ask` or end its turn again with `waitingOn`, and otherwise carry on. On recorded turns, replies below 0.5 wait for an event ("I'm idle until the lead says #1442 merged"), say a question was already sent, quote one already answered, or report work in progress ("Reviewing PR #12 now"); above it are replies that ask in prose, and status updates that mention a question sent elsewhere ([What is judged](#what-is-judged)). The notice is keyed by session and turn (`turn-unasked:<session>:<turn>`), so a turn judged again is told once. It is sent only while the turn is still the session's last with none running, so the next turn to open is the one the notice starts, and never for a turn the person typed (they are at the session reading the reply) or for a delegated session. The turn right after a told turn is never told, whatever started it and however the notice reached the session, so an agent that answers the notice in prose is not told twice in a row. Each notice wakes the session and costs it a turn, so only a turn judged within `staleCompletionAge` (5 minutes) of its end is told, and never one judged by the pass over turns left unjudged when the daemon stopped ([Load](#load)): a restart can find many turns days old whose questions are long settled.

## The push

A turn whose row reads "Needs you" from the judge pushes "<session> needs you: <headline>" to the person's devices once, whether the person, an agent or the session itself started it. It does not push when:

- the person typed the turn's prompt into the session (`typed`), since they are at it;
- a newer turn has started or completed by the time the judgment lands;
- the session is delegated, or a worker whose lead the state names instead;
- the state comes from an open ask, which was announced when it reached the person;
- the judge reads any other state.

A turn whose `end_turn` gave `waitingOn` pushes "Needs you: <waitingOn>" in place of its finished push, under the same rules, keys and event type, as soon as it completes. It is claimed on the turn's `turn_ends` row (`waiting_pushed_at_ms`) the same way, and the judge never pushes it, since the row's state comes from `endTurn` before the judge. A typed turn does not push but is still listed in Needs you.

## A worker's wait on its lead

A session with a hearer (the session that started it, else its project's lead, as for [asks](asks.md#routing)) reads `waiting_work` on that hearer, with `onLead` true and the turn's `turnId`, when its state comes from an `end_turn` `waitingOn`, from awaiting the hearer (facts), or from a judged `waiting_person` of a turn that never called `end_turn`. The row names its first hearer even while that one cannot be reached, so it reads the same while hearers come and go. The daemon checks every 30 seconds, after it moves asks, and at once when a turn completes or is judged.

- The hearer of a `waitingOn` or judged wait is told once, as an `[agenthail]` notice keyed by worker, the turn the wait began with, and hearer: what the worker waits on, how to answer (`agenthail_send` to the worker; its next turn clears the wait), how to snooze it, and how to pass it to the person, saying why: `agenthail_answer {"requestId": "turn:<turnId>", "sessionId": "<worker>", "decision": "escalate", "message": "<why>"}` or `agenthail answer <worker> escalate --request turn:<turnId> --reason "<why>"`. Only the worker's current hearer may snooze it or pass it on, and passing it on takes a reason.
- While it stays open the hearer is reminded on a widening schedule: 5, 15, 30 and 60 minutes after its last notice, then every 60 minutes. Only one notice of a wait stands at a time: a reminder withdraws the one before it if that was not yet delivered. Each reminder carries the worker's newest wording and turn.
- The hearer's answer is a message from it to the worker since the wait began (a `queued`, `transport-accepted`, `sent` or `delivered` delivery from the hearer to the worker); a message from anyone else, such as a pull request notice, does not count. An answer withdraws the wait's undelivered notice and restarts the clock from the answer without restarting the schedule: the next reminder comes at the gap the wait has reached, and never sooner than 15 minutes after an answer. The last answer seen is recorded (`turn_waits.answered_at_ms`), so the delivery history's 2000-row window does not lose it.
- A wait with no answer from its hearer, and not snoozed, for two hours moves to the person, with the note "@lead has not answered in 2 hours". The two hours count from the wait's start, the hearer's last answer, or the end of its last snooze, whichever is latest.
- It never moves because of what the hearer is doing: a hearer busy, waiting on the person, or with its own ask or prompt open still holds it. A hearer that cannot be reached ([asks](asks.md#routing): ended or archived, on a computer no longer paired, or on one that has not answered for the whole reminder window) is passed over for the next, which is told as of a new wait. It moves to the person when a hearer passes it on, or at once when no hearer can be reached, with the first hearer's reason as the note ("@lead was archived or removed"), or when the notice could not be queued. A wait moved because no hearer could be reached goes back once one can, and starts its schedule over. The same test decides whether a hearer holds a worker's prompt.
- A worker awaiting its hearer's reply (facts) asks the person nothing: it is not noticed, and it moves only once no hearer can be reached.
- A compaction Agenthail starts on an idle session does not complete a new turn, so it neither raises a wait nor refreshes one.

A new turn ends the wait, so the hearer answering the worker clears it.

### Snoozing a wait

The hearer snoozes a wait with `agenthail_answer {"requestId": "turn:<turnId>", "sessionId": "<worker>", "decision": "snooze"}` plus `minutes` (5 to 1440) or `until` (the shape `end_turn` takes: `pr`, `release`, `task` or `condition`), or `agenthail answer <worker> snooze --request turn:<turnId> [--minutes N | --until <kind>:<target>]`. With neither it is the hearer saying it will answer, and lasts 60 minutes. An event snooze lasts until the event happens or its `hours` run out. `until` is read on the computer the worker runs on, against the worker's repository and project. A snooze withdraws the wait's undelivered notice. While it holds there are no reminders and the wait does not move to the person. When it ends, the hearer is reminded at once and the schedule starts over from its first step, so the wait reaches the person two hours later if still unanswered.

### A wait carried on

A turn that ends waiting on the same session (`waitingFor`) as the turn before it, when that wait was not moved to the person, carries the earlier wait on, whatever its `waitingOn` says: workers reword a wait they repeat. The `turn_ends` row records the turn that first ended with it (`wait_origin_ms`, the start of that turn), and the row's `endTurn` carries `waitOrigin` and `waitSince`. Its `turnState` adds `parked` and reads "Parked on @lead". A parked wait keeps the first turn's notice keys and its place on the schedule, so a hearer already told is not told again, and a hearer that was not, such as a new lead, is told once. It is not held under the hearer in Needs you, and can still be snoozed or passed on with the current turn's `turn:<turnId>`.

A wait's schedule, last answer and snooze are one `turn_waits` row, keyed by the worker and the completed turn the wait began with. The sweep drops a row once no turn carries its wait.

### Waiting on a named condition

A worker that waits on someone's word that something is done, rather than on that someone, ends its turn with `until {"kind": "condition", "target": "forge free"}`. The name is trimmed, folded to lower case and its spaces collapsed. No hearer is told. Any session of the project signals it once with `agenthail_send {"condition": "forge free", "message": "<what the waiters read>"}` or `agenthail signal "forge free" "<message>"`. The signal wakes every session of the project whose turn waits on that condition, on this computer and on each paired computer with the project; a computer that cannot be reached holds the signal until it can, as a project channel post does. It also ends hearers' snoozes until it. The project's newest signal of each condition is kept (`conditions`). A signal wakes only the waits that stand when it comes, so an `end_turn` waiting on a condition signaled since the session's last turn ended is refused with the signal's message, unless that last turn's wait on it was what the signal woke.

### Sleeping until a time

A session that has nothing to do until later ends its turn with nothing, or with `until {"kind": "time", "at": "2026-12-14T18:47:00-06:00"}` (a time with its zone offset) or `until {"kind": "time", "after": 90}` (minutes). A clock time alone is refused, since the daemon's computer may keep another zone than the person's. The time is 1 minute to 7 days ahead, and `hours` is refused with it. The wait is stored in the turn's `wait_event` like any other event wait, with `at` as its deadline. The observer pass wakes the session once at that time with an `[agenthail]` message that names the time and the turn's headline, and says how late it is when the daemon was not running then. The message is queued, so it resumes a session whose process exited. No hearer is told or reminded, and a later turn drops the sleep. The row's `turnState` reads `waiting_work` from source `sleep` with `until` and the headline as `reason`; it is never in Needs you. Its label is "Sleeping until 12:47 PM CST · <headline>": each viewer formats `until` in its own zone, and the daemon's own label (the CLI's) uses the computer's. A sleeping row whose process exited reads as sleeping rather than "Offline". A row waiting on any other event reads "Waiting for <event>".

A wait on the turn of the caller's own lead or spawner is refused, before any other check of the target: each of that session's turns would wake the caller, and its messages already do. A turn wait on any other session is unchanged.

To wake itself or another session at a time without ending a turn on it, an agent sets a wakeup with `agenthail_wakeup {"target": "me", "after": 60, "message": "..."}` or `agenthail wakeup me --in 1h "..."`; see [mcp.md](mcp.md).

The move is recorded on the turn, as `lead_escalated_at_ms` on its `turn_ends` row for a `waitingOn` wait or on its judgment otherwise, with the reason in `escalation_note`, and only while that turn is still the session's last with none running. The row then reads `waiting_person` with `escalated` true. A `waitingOn` wait keeps `reason` as the `waitingOn` text, followed by the note in parentheses ("Approve the schema change (@lead: it changes billing)"); any other reads the note, followed by the turn's headline when it has one ("@lead was archived or removed: <headline>"). `endTurn.escalationNote` carries the note. It is listed in Needs you as kind `turn` with key `turn:<sessionId>:<turnId>`, and pushes "Needs you: <reason>" once, through the same claim, keys and event type as above, whoever typed the turn's prompt.

Only the prompt hook marks a turn typed. A terminal Claude without `agenthail hooks install`, or any Codex thread, Agenthail's included, without `agenthail hooks install codex`, gets no mark, so a turn the person types there pushes too; `agenthail doctor` says so for missing or outdated hooks. Claude sessions Agenthail hosts run the hook themselves.

The host claims the push on the judgment (`pushed_at_ms`) in one write that also requires the judged turn to still be the session's last, with none running, and the row's ask to be the one the state was read with. The project and its lead are not in that write, so the state is read again once claimed: the claim is confirmed and pushed only if the row still needs the person, and released otherwise. Until it is confirmed the claim reads as not pushed, so no row, and no paired viewer, sees a push that may not happen. So a turn judged again never pushes twice, a new turn, ask or lead that arrives while the state is read stops the push, and the row's `turnState` carries the judged `turnId` and `pushed`. A paired viewer pushes a mirrored turn only once its host's row says `pushed`, under the host's dedupe key `sha256(host, session, turn, "needs_you")`, so the relay delivers it to a phone once. The push and the turn's finished push share the collapse id `turn-<sha256(host, session, turn)>`, so a phone shows "needs you" in place of "finished". The event type is `turn.needs_you`.

## One push per burst

A session pushes once for a burst of turns, such as a turn and the follow-up a queued peer message starts right after it. A finished turn's push is held in the daemon (`turn_push_settle.go`) and settles once:

- verdict: the judge's verdict for the turn lands. A needs-you verdict sends only the needs-you push; any other verdict sends the finished push.
- idle: no verdict is coming, no message waits in the session's queue, and no message sent to the session is still expected to start a turn.
- deadline: `turnPushSettle` (25 s, which covers one 20 s attempt of the judge) passes after the push was last held for one of those reasons.
- shutdown: a stopping daemon sends what it still holds.

A turn seen starting holds the push until that turn ends; its own completion replaces the held push, so the burst pushes once, for its last turn. A message the daemon sends to the session while a push is held is expected to start a turn, and the next turn that ends meets it. A needs-you verdict that lands after the deadline push still goes out under the same collapse id, so it replaces the entry; a later done verdict sends nothing. Each settled push logs `push settled session=... turns=... reason=... event=... injected=N`, where `injected` counts peer messages that reached the session mid-turn. Those are not tied to a later turn, so a burst they start can still push twice.

A viewer mirrors a host's finished push from the row's `turnCompletion`, which the host records only for the push it sends.

## Load

Recording a judgment does not delay the turn's completion, its notification or anything else. A judgment is queued, and two workers ask the model. Both calls of one attempt share a 20 second limit. The queue holds 64 turns. A turn that doesn't fit is not recorded and counts in `judge.dropped`, so a full queue never adds a write to the turn's completion. A failed attempt is recorded with its error and its number in `attempts`, and counts in `judge.failures` until the next answer. It is asked again 15 seconds, then 1 and 4 minutes after each failure, four attempts in all, on the facts read when the turn ended, and only while that turn is still the session's last. A retry goes through the same queue and counts in `judge.dropped` when it does not fit. Nothing else retries a judgment: the System One client makes one request per call, and Go's HTTP client does not resend a POST. While a turn is unjudged its row keeps the reply the judge reads, and the reply is cleared once an attempt answers. The daemon restarts on every install and update, so nothing waiting is lost: a judgment still queued when it stops is recorded as `unjudged` with no attempt spent, and so is an attempt the stop cuts short. At the next start, before any worker runs, the daemon reads every `unjudged` turn that has attempts left and is still its session's last, and queues them oldest first ahead of new turns. A row that kept no reply, such as one recorded before replies were kept, is asked on its stored ending. A turn that ended more than 5 minutes before that start (`staleCompletionAge`, the observer's rule for a completion first seen late) is judged and recorded without its push, so a turn from days ago never reaches the person's phone; its row and Needs you still show it, and its wait follows the usual rules from then on. A turn whose attempts all fail stays `unjudged`. The daemon logs each change between up and down once. Judgments older than 30 days are deleted as new ones are written.

The limit and the retries come from the stored judgments. On two hosts, 2.8% and 3.0% of judgments failed, nearly all at the old 15 second limit; the rest were 502s and dropped connections that failed in under a second. A failed turn's ending, sent again alone, was answered in under 2 seconds every time, so the failures come from load on the shared endpoint, not from the input: answers slow by about 1.3 seconds for each request ahead of them. Answered judgments took a median of 1.5 seconds, and 99% took under 10.6 seconds. Past 11 seconds, fewer than 8% of the judgments still waiting were answered in each further second, and from 14 to 15 seconds 3%, so a call that slow is more likely stuck than about to answer, while a new attempt is answered within 5 seconds 92% of the time. The 20 second limit keeps about twice the 99th percentile, and the retries cover the stuck calls and the bursts of load, which came in clusters of up to 17 failures in an hour.

Measured on a Linux build host against the endpoint: one call takes about 0.5 seconds, so a judgment takes about 1 second. Twenty calls at once took a median of 4.1 seconds, and 77 of 100 took more than 2. That is why the queue limits concurrency, and why no layer may wait on the model for every turn.

## Reading the records

`GET /api/v1/turn-judgments` (read scope) returns `judge`, the endpoint's health (`model`, `promiseModel`, `since`, `error`, `failures`, `dropped`; null when the judge is off), and `judgments`, newest first. `sessionId` filters to one session, and `limit` takes 1 to 1000 (default 50). Each judgment has the turn, `endedAt`, `judgedAt`, `model`, the `promiseModel` that answered `promise`, `ms`, the four answers with the state's probabilities, the `ending` that was asked about, the `headline`, the `facts` and any `error`.

## Later layers

1. Judgments are recorded. This exists.
2. State and headline drive the row, the status dot and the push. The state on the row and the needs-you push exist; the rest does not yet. They arrive asynchronously: the completion notification waits for the judgment, up to the deadline in [One push per burst](#one-push-per-burst), and the row fills in when the judgment lands. `end_turn` is optional: a turn that ends without it is never held or prompted again. An explicit headline still wins, but the state, the unkept promise and the needs answer always come from the judge. The lead's panel lists the project's ready backlog items, which the coordinator is already told of in its prompt context (see [the ledger](../ledger.md)).
3. The unkept hold. A turn is held only when nothing is pending, no ask is open, and the promise score is high. It needs a Stop hook again, which Agenthail no longer installs: the judge would be called synchronously from it only when the facts already say nothing is pending, which is a small minority of turns. The hook would pass its `last_assistant_message`: the transcript is written only after a tool returns, so a check made during the turn cannot read the reply from it. A hosted Claude session's host already knows whether the turn wrote a reply from the SDK's assistant messages, and could report it next to the tasks. Codex would hold through its Stop hook; a turn with no hook would get a follow-up message instead.
4. The needs item: a judged question to the person raises an Inbox item with its own ask origin, added to every origin filter.
