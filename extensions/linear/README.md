# Linear

An Agenthail extension that keeps the work of the projects you choose in step
with one Linear team each:

- links a ledger item to a Linear issue, by its id (`ABC-12`) or URL, or
  imports an issue as a new item;
- moves state both ways through a mapping you can change, with an optional
  phase on the ledger side and separate rules for items with a given label;
- copies comments both ways and attaches each pull request an item's log
  names to its issue;
- optionally creates a Linear issue for each new item under a feature you
  choose, or for every new item.

Nothing leaves the ledger for an item unless it carries the project's
shareable label, `linear` unless you name another. Without it the item sends
nothing to Linear: no state, comment, pull request or new issue. Comments made
while an item was not shareable stay in the ledger after it becomes shareable.
Linear's changes still reach a linked item, since that sends nothing out.

To share new work by default, turn on `shareNew` for the project (`"shareNew":
true` in its config, or **Share new items** on the page). Every item added
after you turn it on gets the shareable label once; items that were already
there are left as they are. Taking the label off such an item keeps it out of
Linear: it is not labelled again and gets no new issue. Saving the config
again keeps that time while `shareNew` stays on; turning it off and on again
starts from the new time. It is off unless you turn it on.

## Install

```
agenthail extensions install linear
agenthail extensions approve linear
agenthail extensions key linear api --key-file ~/path/to/linear-key
agenthail extensions ledgers linear +<project>
```

The key is a Linear personal API key, made in Linear's settings under API.
Agenthail reads it from where you keep it and sends it to `api.linear.app`
only; `--key-env`, `--keychain-service`/`--keychain-account` and
`--key-command` name the other places. The extension does nothing until all
four steps are done, and reaches only the projects you name in the last one.

Then open the Linear page, set up the project with its Linear team key, and
link or import issues there. Sessions can link and import too:

```
agenthail extensions call linear link --input '{"project": "<project>", "item": "<item>", "issue": "ABC-12"}'
agenthail extensions call linear import --input '{"project": "<project>", "issue": "ABC-12"}'
```

Only you set up or stop syncing a project.

## State

Each project maps ledger states to Linear states (ledger → Linear) and back
(Linear → ledger). Without your own rules it uses Linear's default workflow:

| Ledger | Linear |
|---|---|
| open | Todo |
| parked | Backlog |
| in_progress | In Progress |
| in_review | In Review |
| done | Done |
| closed | Canceled (and Duplicate back to closed) |

A rule may name a phase, which wins over the rule for its whole state, so
`{"state": "in_review", "phase": "verify", "linear": "Ready for QA"}` sends
items in review's verify phase to Ready for QA. Several Linear states may map
to one ledger state. A rule naming a state the team does not have is refused
when you save it; a default rule for one is dropped.

Linear moves a ledger item only the way a tool outside the work may: it parks
and unparks, blocks and unblocks, closes and reopens. Claiming, review and
finishing claimed or asked work stay with the session that holds the item and
its reviewer. When Linear moves an issue somewhere only they can take the item,
the item is left where it is, the difference is noted on it once, and the page
lists it under **Differs from Linear** and counts it on the extension's badge.

## Label profiles

A project can map some items by their own rules, chosen by a ledger label:

```json
"profiles": [
  {"label": "bug", "outbound": [{"state": "open", "linear": "Bug Review"}], "inbound": [{"linear": "Bug Review", "state": "open"}], "linearLabels": ["Bug"]},
  {"label": "chore", "outbound": [{"state": "open", "linear": "Backlog"}]}
]
```

An item takes the first profile, in this order, whose label it carries; any
other item uses the project's rules. A profile that leaves out a direction
follows the project's rules for it. When an item gains or loses a profile's
label, the next sync maps it by its new rules, and sets the issue's state only
if those rules put it somewhere else. An issue you import takes a profile when
it carries one of that profile's `linearLabels` in Linear, and otherwise none.

When both sides moved since the last sync, the side you chose wins: the
ledger (the default) sets the issue back, or Linear moves the item as far as
it may.

## Sync

The daemon is not reachable from the internet, so Linear cannot call it.
Every minute the extension asks Linear which linked issues changed since its
last look. A change in the ledger is sent at once, without asking Linear
anything. Each linked issue gets an attachment naming its ledger item by its
id alone; the project's key and repository are not sent.

## Deletion

The sync never deletes anything. Deleting a shareable ledger item moves its
issue to the team's canceled state, with a comment saying the item was
deleted, and the item is left out of the sync from then on; restoring the
item moves the issue to where its state maps.

When a linked issue is deleted in Linear, moved to Linear's trash, or out of
the key's reach, the item is noted as differing ("the Linear issue is gone"),
listed under **Differs from Linear**, and otherwise left as it is; the rest
keep syncing. Restoring the issue from the trash picks the link up again at
the next look, and sends what was said in the ledger meanwhile. An issue
Linear archives by itself is still read and keeps syncing.

A link that fails to sync is tried again at the next look without holding up
the others.

## New items

A project's create rules make a Linear issue for each new shareable item they
cover:

```json
"create": [
  {"feature": "W12", "projectId": "<Linear project id>"},
  {"feature": "*"}
]
```

A rule names a feature item, and covers the items under it. The rule for `*`
covers every other item, including items under no feature. A rule naming the
item's feature wins over `*`. A rule may name a Linear team by `teamId` and a
Linear project by `projectId`; without them the issue goes to the project's
team and into no Linear project.

A rule covers only items added after it was first saved. The ledger records
when an item was added to the second, so an item added in the same second as
the rule counts as already there. Saving the config again keeps that time for
every rule whose feature is still there, so a change to the config never makes
existing items new.

Items that were there before a rule get an issue only when you ask, with
backfill: **Preview backfill** on the page, or

```
agenthail extensions call linear backfill --input '{"project": "<project>"}'
```

lists every shareable item that is not settled, has no link and no
`linear:<id>` label, and that a create rule covers, whenever it was added. It
creates nothing. **Create issues** on the page, or `"dryRun": false`, then
creates an issue for each, one at a time, linking each item before going on
to the next. A call starts no new item after 20 seconds and answers how many
are `remaining`; the page goes on until none are, and from the command line
you run it again. Running it again creates nothing new. An issue is made under an
id the extension keeps before asking Linear, so a run cut short after Linear
made an issue finds that issue the next time instead of making another. Only
you run backfill; it never runs by itself.

## Tests

```
runtime/node/bin/node --test extensions/linear/test/*.test.ts
go test ./internal/daemon -run TestTheShippedLinearExtension
```

They run against a mocked Linear API and never reach Linear.
