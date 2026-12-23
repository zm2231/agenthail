package cli

const ledgerHelp = `Intent ledger (agenthail ledger <command>; agenthail ledger help prints this):

 Every command:
  ledger <command> [--project <project>] [--from <session>] [--json]
                                 --json prints JSON. --project reads or writes another project's ledger, on
                                 every command but asks, ask, words, goals, questions, enable, disable and
                                 check-report. It takes the project's name or id, as agenthail project list
                                 shows them, or its ledger key (repo:<host>/<owner>/<repo>, project:<id>);
                                 one that names no ledger is refused. --from acts as another session, on the commands that write,
                                 on status, and for --mine on list and search

 Work items (each is also "ledger work <command>"; an <item_id> can be an imported item's td id):
  ledger list | ledger work | ledger search <words>... [--all] [--state <s,...>] [--type <t,...>]
      [--priority <P0,...>] [--label <l>]... [--assignee <session> | --mine] [--clause <id>] [--found]
      [--parent <id>] [--sort id|priority|created|updated] [--limit <n>] [--project <project>] [--from <session>] [--json]
                                 List unfinished work items, or with search those with every word in their id,
                                 td id, text, description, acceptance, labels, comments or logs, in any state
                                 but deleted; --all adds done and closed ones, and every --label must match.
                                 ledger work <item_id> is ledger show
  ledger show <item_id|td_id|ask_id>
                                 Everything about one item in one read: fields, the clause with the person's
                                 words, where it was found, dependencies both ways, handoff and timeline
  ledger words <utterance_id> [--context N] [--json]
                                 One captured message: what the person typed, what they quoted, and the reply
                                 it answered; --context N adds the N turns before and after it, read from the
                                 session's journal on the host that captured it (other hosts refuse)
  ledger add "<text>" [--clause <clause_id> | --found-in <item|clause>] [--parent <item_id>] [--type task|bug|feature]
             [--priority P0-P3] [--description "..."] [--acceptance "..."] [--label <l>]... [--confirm-new]
                                 Add asked work under a clause, or found work with none (create, new);
                                 --parent makes it a step of a bigger item, on that item's clause.
                                 --type feature opens a feature: a plain one-line goal the work under it
                                 serves; work found in an item under a feature lands under that feature.
                                 Prints the closest past items, closed ones too, with state and reason.
                                 An agent's add that may repeat one is not added until it is sent again
                                 with --confirm-new; comment on or link the past item if it is the same
  ledger edit <item_id>... [--text|--type|--priority|--description|--acceptance "..."] [--label|--unlabel <l>]
             [--parent <item_id> | --no-parent]
                                 Change an item's fields, or move it under another item (update);
                                 several items at once only move, as when grouping work into features
  ledger tree [<item_id>] [--all]
                                 Unfinished items nested under their parents; --all adds finished ones
  ledger start <item_id> [--reason "..."]
                                 Claim an item; waits for its dependencies (claim)
  ledger log <item_id> "<text>" [--type progress|blocker|decision|hypothesis|tried|result|verify]
                                 Add to the running log of an item you hold
  ledger verify <item_id> "<what you are checking>"
                                 Mark an item you hold as built and being checked: its phase is Verify
                                 until a new pull request opens or it is claimed or sent back again
  ledger proof <item_id> [--title "..." --expected "..." [--observed "..."] [--outcome pass|fail|pending]
             [--revision <commit>] [--link <title>=<url>]...] [--step <id> --base <version> [--remove]] [--as-lead]
             [--operation <id>]
                                 What the holder checked on an item, expected against observed; with no
                                 fields, lists it. --step replaces a step and --remove drops one, both at
                                 the version you last read; the lead adds proof with --as-lead once the
                                 item is in review
  ledger phases [--label <phase>=<name>]...
                                 Each phase (scope, build, review, verify, check, ship) and this
                                 project's name for it; --label renames one, an empty name restores it
  ledger comment <item_id> "<text>"
                                 Comment on an item from any session
  ledger handoff <item_id> [--done "..."] [--remaining "..."] [--decisions "..."] [--uncertain "..."] [--reason "..."]
                                 Hand off a claimed item with its state; it reopens for the next session
  ledger release <item_id> [--reason "..."]
                                 Give back an item you hold without a handoff; it reopens for the next session
  ledger takeover <item_id> --then release|submit|done --reason "..." [--utterance <id> [--force]]
                                 Take over an item whose holder is archived or gone; done needs a merged PR the watcher logged,
                                 and work the person asked for is taken over with --then submit
  ledger park <item_id>... --usage <provider[:root]> | --later "<why>" | --person "<question>" [--ask <ask_id>]
             | --idea --utterance <ref> [--goal "..."] [--plan "..."] [--first-test "..."]
             [--why "..."] [--until <YYYY-MM-DD|7d|2w>] [--for-session <id>] [--reason "..."]
             [--done "..."] [--remaining "..."] [--decisions "..."] [--uncertain "..."]
                                 Set work aside with why it waits, and what is done and left
  ledger unpark <item_id>... [--reason "..."]
                                 Bring parked work back to open
  ledger backlog [--kind usage,idea,later,person] [--ready] [--limit <n>]
                                 Parked work, the items that can come back first
  ledger backlog --triage [--days N]
                                 Open or blocked work nobody holds, idle N days (14), to park in a batch
  ledger block <item_id> --reason "..." | ledger unblock <item_id>
  ledger review <item_id> [--changed "..." --see "..." --checked "..."] [--reason "..."]
                                 Submit a claimed item for review (submit), with its brief
  ledger brief <item_id> --changed "..." --see "..." --checked "..." [--as-lead]
                                 What the person reads first: what changed for them, how they see it,
                                 and what was checked live and how; the holder writes it, the lead
                                 can rewrite it with --as-lead once the item is in review
  ledger scope <item_id> [--section "<name>=<text>"]... [--assumption "<claim> => <check>"]... [--kill "<claim> => <check>"]... [--drop <id>]... [--as-lead]
                                 Write what a feature, ui-change, bug, research or model-run item needs
                                 before it is submitted; ledger work <item_id> lists what is missing
  ledger procedure --type <type> [--section <name>]... --as-lead
                                 Sections every item of that type in this project also needs
  ledger approve <item_id>... [--utterance <id> | --as-lead] [--submit <n> | --submit <item_id>=<n>]... [--reason "..."]
  ledger reject <item_id> --reason "..." [--utterance <id> | --as-lead] [--submit <n>]
                                 Review submitted work: another session, the project's lead with
                                 --as-lead even on an item it holds, or the person's own words;
                                 one utterance approves every item named with it. Work the person asked
                                 for is approved for them by the lead, or a reviewer it started, with
                                 --as-lead once it has a brief and a passing proof step from a live check
  ledger review-pass <item_id> --reason "..."
                                 As the project's lead, hand a review to the person: only what the lead
                                 can't do (their hands, their device, a product call), with what they decide
  ledger close <item_id> --reason "done: <PR, commit or where it landed>"
                                 Mark unclaimed found work done that was finished elsewhere; claimed work
                                 and work the person asked for go through review
  ledger close <item_id> --reason "duplicate|wontfix|obsolete ..."
                                 Close work that will not be done, without review
  ledger reopen <item_id> [--reason "..."]
                                 Take a done or closed item back to open
  ledger delete <item_id> [--reason "..."] | ledger restore <item_id> [--reason "..."]
                                 Hide an item from every list, or bring it back
  ledger dep <item_id> --on <item_id> [--remove] | ledger work undep <item_id> --on <item_id>
             [--project <project>] [--from <session>] [--json]
                                 Record that one item waits on another, or that it no longer does.
                                 A parent waits on its children too: it is not ready, and cannot be
                                 submitted, approved, closed or deleted, while one is unfinished
  ledger link <item_id> <clause_id> [--reason "..."]
                                 Hang found work off a clause of the person's
  ledger ready | ledger next     Open items whose dependencies are settled, most urgent first
  ledger status | ledger current [<session|@alias>] [--json]
                                 What a session holds, was sent back, handed in, could review and could take next; yours by default
  ledger critical-path           Longest chain of unfinished items

 The person's intent:
  ledger [--all|--provisional] [--json]
                                 Show goals, open asks, decisions and the person's provisional words for the current project;
                                 --provisional lists only the provisional words
  ledger goals                   List goals with the clauses gathered under each
  ledger goal <name>             Create a goal, or show the one with that name
  ledger asks | ledger ask <ask_id>
                                 List all asks, or show one with its clauses
  ledger attach <utterance_id> [--to <id|project>] [--clause "..."] [--as <how>] [--and <utterance_id> ...]...
             [--type build|inquiry|decision] [--source stated|proposed|adopted|delegated|inferred]
             [--adopt|--reject] [--ack] [--session <id>] [--covers <cut>]... [--goal|--plan|--first-test "..."]
             [--expected "..."] [--reading "<reading> => <what it predicts>"]...
                                 Attach the person's words, several fragments in one call with --and:
                                 new-ask, extends, constrains, refines,
                                 preserves (behavior the ask must leave as it is),
                                 example (--clause "<situation>" --expected "<result>", or two or more
                                 --reading to show where readings of the ask disagree),
                                 reacts (--adopt|--reject a clause, --ack a cut), delegates [--session],
                                 decides, idea (--clause "<title>" [--goal|--plan|--first-test "..."],
                                 parked found work in the person's words), conversation;
                                 --covers <cut> withdraws a checker's cut
                                 with a clause from the words it was raised from. Without --as it
                                 is read from the flags: words on a clause or ask extend the ask,
                                 on a goal or the project start a new ask, on a question answer it;
                                 no --clause is a reaction, and neither --to nor --clause conversation.
                                 Rewording (refines), acking (--ack), an answer that rewords or decides
                                 (answers) and constrains/decides need saying
  ledger propose --to <id|project> --clause "..." [--as <how>] [--type build|inquiry|decision]
                                 Propose clauses; they bind once the person adopts them
  ledger question --to <id|project> "<question>" --recommendation "..." --default "..."
                  --deadline <30m|4h|2d> --kind <scope|framing|outward> [--keeps-breadth]
                                 Ask the person; they answer its ask, or with attach --as answers.
                                 Unanswered, only a --keeps-breadth default applies itself;
                                 any other waits for the person's ack
  ledger questions [--all]       List open questions (--all includes answered ones)
  ledger own <clause_id> [--session <id>]
                                 Take ownership of a clause (or give it to a session)
  ledger progress <clause_id> --ref <commit|file|PR|evidence>
                                 Report self-reported progress on a clause you own
  ledger wait <clause_id> --condition "..." --deadline <30m|4h|2d>
                                 Declare what a clause you own is waiting on
  ledger check <goal_id>         Queue a narrowing check: a sandboxed session compares the goal's
                                 clauses with the person's words and raises what they miss as cuts
  ledger check-report <run> (--none | --missing "<breadth>" --in <utterance_id> ...)
                                 The narrowing check session's own report; refused from any other session

 Setup:
  ledger enable [@session] [--attach prompt|checkpoints]
                                 Capture the person's words to every session in this project, or only for
                                 one session and its later forks; without it, only the lead's words are
                                 captured. Words stay provisional until attached and nothing waits on them;
                                 each message tells the session how many are provisional, or with
                                 --attach checkpoints only at points it already reaches (work add, claim
                                 or submit, a start or compaction, and ledger)
  ledger disable [@session]      Capture nothing in this project, or take back a session's grant
  ledger owner [<host>]          Keep this project's ledger on a paired host, which then plans every write and
                                 syncs its log back; without a host, show the owner, sync cursor and replay backlog
  ledger owner --accept          Take the owner's version where this host's log differs from it. Says how many
                                 events leave this host and which file keeps them, then asks; only you can run
                                 it, from a terminal outside every session
  ledger import td [<path>] [--all] [--dry-run] [--project <project>] [--from <session>] [--json]
                                 Bring a td database's open issues over as found work, with their comments,
                                 logs, handoffs, reviews and dependencies; --all adds closed ones as done.
                                 The default path is .todos/issues.db here or above. Running it again skips
                                 what is already imported; --dry-run leaves out what this host's copy holds.
                                 td parents become the items' parents
  ledger import td [<path>] --fix-parents [--dry-run] [--json]
                                 Put items already imported under their td parents, dropping the
                                 dependency an earlier import recorded for each link instead
  ledger digest [--through N]    Hash of this host's ledger log in owner order through owner position N (default:
                                 the sync cursor, or the log's end on the owner); equal on two hosts means equal logs
`
