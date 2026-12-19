use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::Receiver;

use rune::{Cx, El, ScrollSpec, TextEdit, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, KitCx};
use rune_theme_opencode::icons;
use serde_json::Value;

use feed::catalog::RespondError;
use feed::ledger::{self, Move};

use feed::derive::phase::{CHECK, SHIP, phase, shown_step, step_word};
use feed::derive::proof::{Outcome, ProofCounts, Step, shown};
use feed::derive::work::{commit, pr, unchecked};
use feed::wake::Sender;

use crate::over::{WorkKey, plain, short_id};
use agenthail_ui::page::Page;
use crate::over::ui::{self, BODY, BODY_MED, HEAD, META, META_MED, TITLE, base, strong, weak};
use crate::over::go;
use crate::{App, Screen};
use agenthail_ui::wake::channel;

fn phase_badge(w: &feed::derive::Work, k: &Kit) -> El {
    let Some(phase) = shown_step(&w.phase, &w.state) else {
        return ui::pill(&icons::STATUS, &step_word(&w.phase, &w.state, &w.steps), weak(k), k);
    };
    let color = if phase == CHECK { k.c.warning.icon } else if phase == SHIP { k.c.success.icon } else { k.c.text_accent };
    ui::pill(&icons::STATUS, w.steps.name(phase), color, k)
}

fn tile(i: usize, step: &Step, k: &Kit) -> El {
    let outcome = step.outcome();
    let (glyph, color) = match outcome {
        Outcome::Passed => (&icons::CIRCLE_CHECK, k.c.success.icon),
        Outcome::Failed => (&icons::CIRCLE_X, k.c.danger.icon),
        Outcome::NotRun | Outcome::Stale => (&icons::DASH, k.c.text_weak),
    };
    let ran = matches!(outcome, Outcome::Passed | Outcome::Failed);
    let observed = if step.observed.is_empty() { "Nothing observed yet.".to_string() } else { plain(&step.observed) };
    let heading = if step.revision.is_empty() { plain(&step.title) } else { format!("{} · {}", plain(&step.title), step.revision.chars().take(9).collect::<String>()) };
    let section = |t: &str| text(t.to_uppercase()).font(k.text(rune::TextStyle::new(10.5, 600.0))).color(weak(k));
    col()
        .key(format!("tile-{i}"))
        .w(380.0)
        .grow(1.0)
        .gap(8.0)
        .padding(14.0)
        .radius(12.0)
        .fill(k.c.surface_base)
        .border(1.0, if ran { color.alpha(0.3) } else { ui::rule(k) })
        .child(row().w_full().gap(8.0).items_center().child(text(heading).font(k.text(META_MED)).color(base(k)).truncate().shrink()).child(ui::spacer()).child(ui::pill(glyph, outcome.label(), color, k)))
        .child(section("Expected"))
        .child(text(plain(&step.expected)).font(k.text(BODY)).color(strong(k)).wrap())
        .child(section("Observed").mt(4.0))
        .child(text(observed).font(k.text(META.lh(18.0))).color(if ran { base(k) } else { weak(k) }).wrap())
}

pub fn view(s: &App, cx: &mut Cx<App>, key: &WorkKey, _layer: &mut Vec<El>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let Some(w) = s.ov.d.work.get(key) else {
        let note = col().key("work-note").w_full().padding(24.0).children(crate::over::worksearch::note(s, key).map(|n| text(n).font(k.text(BODY)).color(weak(&k)).wrap()));
        let page = Page { title: crate::over::nav::arrows(s, &k), actions: Some(ui::needs_button(s, &k)), body: note, detail: None };
        return ui::frame(cx, s, Some(ui::sidebar(s, None, None, &k)), page, main_kit);
    };
    let read = w;
    let decided;
    let w = match crate::over::inbox::sent_for(&s.ov.inbox, w).and_then(feed::review::from_outcome).filter(|_| phase(w) == CHECK) {
        Some(verdict) => {
            decided = feed::review::decided(w, verdict, &time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default());
            &decided
        }
        None => w,
    };
    let project = s.ov.d.project_name(&w.project);
    let phase = phase(w);
    let pr = pr(w);
    let commit = commit(w);
    let revision = commit.clone().map(|c| c.chars().take(9).collect::<String>()).unwrap_or_else(|| "the latest revision".into());
    let steps = shown(w);
    let unchecked = unchecked(w);
    let counts = ProofCounts::of(&w.proof);
    let gaps_shown: Vec<String> = steps.iter().filter_map(|p| p.gap()).collect();

    let listed = crate::over::work_review(s, key);
    let review = listed.clone().unwrap_or_default();
    let linked = pr_of(s, w, &review, pr.as_deref());
    let goal = col()
        .w_full()
        .gap(8.0)
        .child({
            let mut r = row().gap(8.0).items_center().child(phase_badge(w, &k)).child(ui::id_label(&short_id(&w.id), &k)).child(ui::chip(&icons::TASK, &format!("{} · {}", w.priority, w.kind), &k));
            if let Some(c) = &commit {
                r = r.child(ui::chip(&icons::BRANCH, c, &k));
            }
            if let Some(n) = linked.as_ref().filter(|p| p.number > 0).map(|p| p.number) {
                let checks = linked.as_ref().and_then(feed::derive::work::checks_word);
                r = r.child(ui::chip(&icons::GITHUB, &checks.map_or(format!("PR #{n}"), |c| format!("PR #{n} · {c}")), &k));
            }
            r
        })
        .child(text(plain(&w.text)).font(k.text(TITLE.lh(30.0))).color(strong(&k)).wrap())
        .children((!w.description.trim().is_empty()).then(|| text(plain(&w.description)).font(k.text(BODY)).color(base(&k)).wrap().max_lines(3)))
        .children(moves(s, read, &k).map(|m| m.pt(4.0)))
        .children(crate::over::worksearch::note(s, key).map(|n| text(n).font(k.text(META)).color(ui::needs_color(&k)).wrap()))
        .children(crate::over::work_review(s, key).is_none().then(|| crate::over::inbox::moved_for(&s.ov.inbox, w)).flatten().map(|n| text(n).font(k.text(META)).color(ui::needs_color(&k)).wrap()));

    let mut links = row().gap(4.0).items_center();
    if let Some(p) = linked {
        let label = if p.number > 0 { format!("Open PR #{}", p.number) } else { "Open PR".into() };
        links = links.child(Button::new(label).variant(ButtonVariant::Ghost).icon(&icons::GITHUB).on_press(move |_: &mut App| crate::open_link(&p.url)).build(&k).key("work-open-pr"));
    }

    let waiting = if phase == CHECK {
        let held = listed.is_none().then(|| s.ov.inbox.inbox.as_ref().and_then(|i| feed::review::lead_of(&i.lead_handling, w))).flatten();
        let sent = listed.is_none().then(|| crate::over::inbox::sent_for(&s.ov.inbox, w)).flatten();
        let heading = match (held, sent) {
            (Some(h), _) => format!("With {}", s.ov.d.name_of(&h.held_by)),
            (None, Some(outcome)) => outcome.to_string(),
            (None, None) if listed.is_some() => "Waiting on you".into(),
            (None, None) => "In review".into(),
        };
        let c = col()
            .w_full()
            .gap(14.0)
            .padding(20.0)
            .child(row().gap(8.0).items_center().child(ui::pill(&icons::CHECKLIST, &heading, if held.is_some() || sent.is_some() { k.c.text_accent } else { k.c.warning.icon }, &k)).child(text(match s.ov.d.ago(&w.submitted_at()).as_str() {
                "" => String::new(),
                "now" => "submitted just now".into(),
                ago => format!("submitted {ago} ago"),
            }).font(k.text(META)).color(weak(&k))))
            .child(text("Does this revision do what was agreed?".to_string()).font(k.text(HEAD.lh(22.0))).color(strong(&k)))
            .children((!w.acceptance.trim().is_empty()).then(|| {
                col()
                    .w_full()
                    .gap(4.0)
                    .pl(12.0)
                    .border_sides([0.0, 0.0, 0.0, 2.0], k.c.border_strong)
                    .child(text("What was asked".to_string()).font(k.text(META_MED)).color(weak(&k)))
                    .child(text(plain(&w.acceptance)).font(k.text(BODY)).color(base(&k)).wrap())
            }))
            .child(verdict_row(s, w, listed.as_ref(), &revision, &k))
            .child(links.w_full().child(ui::spacer()).child(Button::new("Next waiting").variant(ButtonVariant::Ghost).icon(&icons::ARROW_RIGHT).build(&k).key("work-next").on_press(crate::over::next_need)).child(ui::ghost_keys(&["⌘", "J"], &k)))
            .child(row().gap(6.0).items_center().child(icon(&icons::INFO, k.text_size(13.0)).color(weak(&k))).child(text(format!("Approval covers {revision} only. A new commit asks again. Merging is a separate step.").to_string()).font(k.text(META)).color(weak(&k))));
        col().w_full().radius(14.0).fill(k.c.surface_raised).border(1.0, k.c.warning.icon.alpha(0.4)).child(c)
    } else {
        ui::card(col().w_full().padding(16.0).gap(8.0).child(text(match s.ov.d.whose_move(w).as_str() {
            _ if w.state == "parked" => "Parked. It's off the board until someone unparks it.".to_string(),
            _ if w.state == "closed" => "Closed without shipping. Reopen it to put it back on the board.".to_string(),
            _ if w.state == "done" => "Done. Nothing waits on you.".to_string(),
            "You" => "Your move. You hold it.".to_string(),
            whose => format!("{whose}'s move. Nothing waits on you yet."),
        }).font(k.text(BODY_MED)).color(strong(&k))).child(links), &k)
    };

    let brief_rows = feed::derive::review_brief::rows(w);
    let mut brief = col().w_full().gap(2.0).padding(8.0);
    for (i, (t, b)) in brief_rows.iter().enumerate() {
        brief = brief.child(
            row()
                .w_full()
                .gap(14.0)
                .items_start()
                .padding(10.0)
                .radius(8.0)
                .child(text(format!("{}", i + 1)).font(k.text(META_MED)).color(weak(&k)).w(14.0))
                .child(col().grow(1.0).w(1.0).gap(3.0).child(text(t.to_uppercase()).font(k.text(rune::TextStyle::new(11.0, 600.0))).color(k.c.text_accent)).child(text(b.clone()).font(k.text(BODY)).color(strong(&k)).wrap())),
        );
    }
    let brief = col().w_full().gap(10.0).child(ui::section_head("Review brief", None, Some(ui::section_note("read this before the evidence", &k)), &k)).child(ui::card(brief, &k));
    let mut tiles = row().w_full().gap(12.0).flex_wrap().items_stretch();
    for (i, p) in steps.iter().enumerate() {
        tiles = tiles.child(tile(i, p, &k));
    }
    let note = match counts.line() {
        Some(line) => format!("{line} · from the item's recorded proof"),
        None if steps.is_empty() => "No checks recorded on this item".to_string(),
        None => "Every recorded check is from before it was sent back or changed hands".to_string(),
    };
    let proof = col().w_full().gap(10.0).child(ui::section_head("Evidence", Some(counts.total()), Some(ui::section_note(note, &k)), &k)).children((!steps.is_empty()).then_some(tiles));

    let mut gaps = col().w_full().gap(8.0).child(ui::section_head("What wasn't checked", Some(unchecked.len() + gaps_shown.len()), None, &k));
    for g in &gaps_shown {
        gaps = gaps.child(gap_line(g, &k));
    }
    for u in &unchecked {
        gaps = gaps.child(gap_line(&format!("Raised after it was submitted: {u}"), &k));
    }
    if unchecked.is_empty() && gaps_shown.is_empty() {
        gaps = gaps.child(text(if steps.is_empty() { "Nothing was recorded as checked." } else { "Every recorded check passed." }.to_string()).font(k.text(BODY)).color(weak(&k)));
    }

    let body = col()
        .w_full()
        .max_w(860.0)
        .gap(26.0)
        .px(28.0)
        .pt(22.0)
        .pb(48.0)
        .child(goal)
        .children(shown_step(&w.phase, &w.state).is_some().then(|| ui::card(col().w_full().padding(18.0).child(ui::stepper(w, &k)), &k)))
        .child(waiting)
        .child(brief)
        .child(proof)
        .child(gaps);
    let main = col().key(format!("work-{}-{}", key.ledger, key.id)).w_full().h_full().items_center().scroll(ScrollSpec { stick_bottom: false }).child(body);

    let mut people: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    for t in w.timeline.iter().rev() {
        let n = s.ov.d.name_of(&t.actor);
        if seen.insert(n.clone()) {
            people.push(n);
        }
    }
    let mut who = col().w_full().gap(8.0).child(ui::label("Who's working", &k));
    for (i, n) in people.iter().take(4).enumerate() {
        let role = if Some(n) == w.assignee.as_ref().map(|a| s.ov.d.name_of(a)).as_ref() { "Holds it" } else if i == 0 { "Last to act" } else { "Worked on it" };
        who = who.child(row().w_full().gap(8.0).items_center().child(ui::avatar(n, 20.0)).child(text(n.clone()).font(k.text(META_MED)).color(strong(&k)).truncate().shrink()).child(ui::spacer()).child(text(role.to_string()).font(k.text(META)).color(weak(&k))));
    }
    let rail = col()
        .key("work-rail")
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w_full().gap(14.0).px(16.0).pt(14.0).pb(24.0).child(who).children(also_held(s, w, &k)).child(el().h(1.0).w_full().fill(ui::rule(&k))).child(ui::label("Timeline", &k)).child(timeline(s, w, 12, &k)));

    let pkey = w.project.clone();
    let crumb = row()
        .gap(14.0)
        .items_center()
        .child(ui::avatar(&project, 18.0))
        .child(row().on_press(move |s: &mut App| go(s, Screen::Project(pkey.clone()))).child(ui::crumb(&[(&project, false), ("Work", false), (&ui::short_title(&plain(&w.text), 34), true)], &k)));
    let page = Page::new(main)
        .title(crate::over::nav::title(s, &k, crumb))
        .actions(row().gap(6.0).items_center().child(ui::needs_button(s, &k)).child(crate::over::panel::button(s, &k)))
        .detail(Some(rail));
    ui::frame(cx, s, Some(ui::sidebar(s, Some(&w.project), None, &k)), page, main_kit)
}

fn also_held(s: &App, w: &crate::over::Work, k: &Kit) -> Option<El> {
    let holder = s.ov.d.session(w.assignee.as_deref()?)?;
    let others = s.ov.d.also_holds(holder, &w.key());
    if others.is_empty() {
        return None;
    }
    let mut c = col().w_full().gap(2.0).child(ui::label(&format!("{} also holds", s.ov.d.title(holder)), k));
    for o in others {
        let open = o.key();
        c = c.child(
            row()
                .key(format!("also-{}-{}", o.ledger_key(), o.id))
                .w_full()
                .gap(8.0)
                .items_center()
                .px(6.0)
                .py(5.0)
                .radius(7.0)
                .hover(k.c.surface_raised_hover)
                .on_press(move |s: &mut App| go(s, Screen::Work(open.clone())))
                .child(text(plain(&o.text)).font(k.text(META_MED)).color(strong(k)).truncate().grow(1.0).min_w(0.0))
                .child(text(ui::mini_shown(o).1).font(k.text(META)).color(weak(k)))
                .child(ui::id_label(&short_id(&o.id), k)),
        );
    }
    Some(c)
}

pub fn pr_of(s: &App, w: &crate::over::Work, review: &feed::decisions::Decision, number: Option<&str>) -> Option<feed::catalog::Pr> {
    s.ov.d.work_pr(w, &review.prs, number)
}

fn verdict_row(s: &App, w: &crate::over::Work, d: Option<&feed::decisions::Decision>, revision: &str, k: &Kit) -> El {
    let missing = d.is_none();
    let fallback = feed::decisions::Decision::default();
    let d = d.unwrap_or(&fallback);
    let st = &s.ov.inbox;
    let ready = crate::over::inbox::reviewable(st, d) && crate::over::inbox::loaded_current(s, d);
    let busy = st.acting.contains(&d.id());
    let unconfirmed = st.unconfirmed.contains(&d.hold_key());
    let approve = if busy { "Sending…".to_string() } else if unconfirmed { "Sent, not confirmed".to_string() } else { format!("Approve outcome for {revision}") };
    let (da, dc) = (d.clone(), d.clone());
    let mut r = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(Button::new(approve).variant(ButtonVariant::Contrast).shortcut("A").disabled(!ready).on_press(move |s: &mut App| crate::over::inbox::review(s, &da, feed::review::Verdict::Approve, "")).build(k).key("work-approve"))
        .child(ui::ghost_keys(&["A"], k))
        .child(Button::new("Ask for changes").variant(ButtonVariant::Outline).control_size(ControlSize::Regular).shortcut("C").disabled(!ready).on_press(move |s: &mut App| crate::over::inbox::ask_changes(s, &dc)).build(k).key("work-changes"))
        .child(ui::ghost_keys(&["C"], k));
    let note = if missing {
        Some(feed::review::unlisted_note(st.inbox.as_ref(), w, |id| s.ov.d.name_of(id)))
    } else {
        crate::over::inbox::outdated(st, d).then(feed::review::needs_newer_note).or_else(|| crate::over::inbox::note_of(st, d))
    };
    if let Some(n) = note {
        r = r.child(text(n).font(k.text(META)).color(ui::needs_color(k)).wrap());
    }
    r
}

fn gap_line(t: &str, k: &Kit) -> El {
    row().w_full().gap(10.0).items_start().child(row().pt(3.0).child(icon(&icons::WARNING, k.text_size(14.0)).color(k.c.warning.icon))).child(text(t.to_string()).font(k.text(BODY)).color(base(k)).wrap().grow(1.0).w(1.0))
}

fn clip(t: &str, n: usize) -> String {
    if t.chars().count() > n { format!("{}…", t.chars().take(n).collect::<String>()) } else { t.to_string() }
}

fn timeline(s: &App, w: &crate::over::Work, max: usize, k: &Kit) -> El {
    let mut c = col().w_full().gap(0.0);
    let steps = feed::derive::timeline::timeline(w, max);
    let n = steps.len();
    for (i, step) in steps.iter().enumerate() {
        let t = step.entry;
        let dot = el().size(7.0, 7.0).radius(3.5).fill(if step.moved_back { k.c.warning.icon } else if t.kind == "state" { k.c.text_accent } else if t.kind == "comment" { k.c.info.icon } else { k.c.border_strong });
        let rail = col().w(7.0).h_full().items_center().child(dot.mt(5.0)).child(el().w(1.0).grow(1.0).fill(if i + 1 < n { ui::rule(k) } else { rune::Color::TRANSPARENT }));
        c = c.child(
            row()
                .w_full()
                .gap(10.0)
                .items_stretch()
                .child(rail)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .pb(12.0)
                        .child(row().gap(6.0).child(text(s.ov.d.name_of(&t.actor)).font(k.text(META_MED)).color(base(k)).truncate().shrink()).child(text(s.ov.d.ago(&t.at)).font(k.text(META)).color(weak(k))))
                        .child(text(clip(&step.what, 180)).font(k.text(META)).color(weak(k)).wrap().max_lines(3)),
                ),
        );
    }
    c
}

type Done = (WorkKey, Move, Result<Value, RespondError>);

pub struct Words {
    item: WorkKey,
    title: String,
    m: Move,
    pub(crate) text: TextEdit,
    held: Option<String>,
}

pub struct State {
    tx: Sender<Done>,
    rx: Receiver<Done>,
    acting: HashSet<WorkKey>,
    notes: HashMap<WorkKey, (bool, String)>,
    verdicts: HashMap<WorkKey, (&'static str, String)>,
    sends: ledger::Sends,
    pub words: Option<Words>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { tx, rx, acting: HashSet::new(), notes: HashMap::new(), verdicts: HashMap::new(), sends: ledger::Sends::default(), words: None }
    }
}

pub fn start(s: &mut App, key: &WorkKey, m: Move) {
    let Some(w) = s.ov.d.work.get(key) else { return };
    if !m.needs_words() {
        send(s, key, m, "");
        return;
    }
    let sends = &s.ov.work.sends;
    let held = sends.held_key(key, m).map(str::to_string);
    let mut text = TextEdit::new(sends.kept_words(key, m).unwrap_or_default().to_string());
    text.focused = true;
    s.composer.focused = false;
    s.ov.work.words = Some(Words { item: key.clone(), title: plain(&w.text), m, text, held });
}

fn changed_while_held(s: &App, n: &Words) -> bool {
    s.ov.work.sends.held_words(&n.item, n.m).is_some_and(|said| said != n.text.text.trim())
}

fn settled_while_open(s: &App, n: &Words) -> bool {
    n.held.as_deref().is_some_and(|key| s.ov.work.sends.held_key(&n.item, n.m) != Some(key))
}

const SENDING: &str = "Sending…";

fn refusal(s: &App, item: &WorkKey, m: Move, words: &str) -> Option<&'static str> {
    let Some(w) = s.ov.d.work.get(item) else { return Some(ledger::ITEM_GONE) };
    let sends = &s.ov.work.sends;
    if s.ov.work.acting.contains(item) {
        Some(SENDING)
    } else if sends.held(item).is_some_and(|h| h != m) {
        Some(ledger::OTHER_HELD)
    } else if sends.held(item) == Some(m) && !sends.asks_again(item, m) {
        Some(ledger::ANSWERED_UNKNOWN)
    } else if sends.held_words(item, m) != Some(words) && !ledger::offered(w).contains(&m) {
        Some(ledger::NOT_OFFERED)
    } else {
        None
    }
}

fn words_refusal(s: &App, n: &Words) -> Option<&'static str> {
    refusal(s, &n.item, n.m, n.text.text.trim())
}

pub(crate) fn send_words(s: &mut App) {
    let Some(n) = &s.ov.work.words else { return };
    if ledger::words_problem(n.m, &n.text.text).is_some() || words_refusal(s, n).is_some() || changed_while_held(s, n) || settled_while_open(s, n) {
        return;
    }
    let (item, m, words) = (n.item.clone(), n.m, n.text.text.trim().to_string());
    s.ov.work.words = None;
    send(s, &item, m, &words);
}

fn send(s: &mut App, item: &WorkKey, m: Move, words: &str) {
    if refusal(s, item, m, words).is_none() {
        post(s, item, m, words);
    }
}

fn post(s: &mut App, item: &WorkKey, m: Move, words: &str) {
    let Some(w) = s.ov.d.work.get(item) else { return };
    if s.client.is_none() {
        s.ov.work.notes.insert(item.clone(), (true, "Fixture mode: not sent".into()));
        return;
    }
    let (key, body) = s.ov.work.sends.sending(w, m, words);
    fly(s, item, m, key, body);
}

fn fly(s: &mut App, item: &WorkKey, m: Move, key: String, body: Value) {
    let Some(client) = s.client.clone() else { return };
    s.ov.work.acting.insert(item.clone());
    s.ov.work.notes.remove(item);
    let (tx, item) = (s.ov.work.tx.clone(), item.clone());
    std::thread::spawn(move || {
        let result = client.work_post(m, body, &key);
        let _ = tx.send((item, m, result));
    });
}

fn send_new(s: &mut App, item: &WorkKey, m: Move) {
    if s.ov.work.acting.contains(item) || !s.ov.d.work.contains_key(item) {
        return;
    }
    let Some(p) = s.ov.work.sends.forget(item, m) else { return };
    post(s, item, m, &p.words);
}

pub(crate) fn settle(st: &mut State, reviewed: &mut HashMap<WorkKey, crate::over::inbox::Sent>, d: &feed::derive::world::World, inbox: Option<&feed::decisions::Inbox>) {
    let moved: Vec<(WorkKey, WorkKey)> = reviewed.iter().filter(|(k, _)| !d.work.contains_key(*k)).filter_map(|(k, sent)| d.work.values().find(|w| w.id == k.id && w.project == sent.project).map(|w| (k.clone(), w.key()))).collect();
    for (old, new) in moved {
        if let Some(sent) = reviewed.remove(&old) {
            reviewed.entry(new).or_insert(sent);
        }
    }
    reviewed.retain(|key, sent| match d.work.get(key) {
        Some(w) if sent.submitted != w.submitted_at() || inbox.is_some_and(|i| feed::review::find_of_work(&i.decisions, w).is_some()) => false,
        Some(w) if phase(w) == CHECK => true,
        Some(_) => {
            st.verdicts.insert(key.clone(), (said(&sent.outcome), sent.submitted.clone()));
            false
        }
        None => false,
    });
    st.verdicts.retain(|key, (_, submitted)| d.work.get(key).is_some_and(|w| phase(w) != CHECK && w.submitted_at() == *submitted));
}

fn said(outcome: &str) -> &'static str {
    if outcome == feed::review::Verdict::Approve.outcome() { "You approved it." } else { "You sent it back with your note." }
}

pub fn reopened(s: &mut App) {
    let clock = s.clock;
    s.ov.work.sends.wake(clock);
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    let clock = s.clock;
    while let Ok((item, m, result)) = s.ov.work.rx.try_recv() {
        changed = true;
        s.ov.work.acting.remove(&item);
        crate::over::worksearch::reread(s, &item);
        let note = s.ov.work.sends.answered(&item, m, &result, clock);
        s.ov.work.notes.insert(item, note);
        if result.as_ref().map_or_else(|e| e.maybe_delivered, |_| true) {
            crate::ask_overview(s, crate::Ask::Refresh);
        }
    }
    for (item, m, _) in s.ov.work.sends.due(clock) {
        if !s.ov.work.acting.contains(&item)
            && let Some((key, body)) = s.ov.work.sends.resending(&item, m)
        {
            fly(s, &item, m, key, body);
            changed = true;
        }
    }
    if let Some(at) = s.ov.work.sends.next_due(clock) {
        agenthail_ui::wake::due_clock(at, clock);
    }
    changed
}

fn moves(s: &App, w: &crate::over::Work, k: &Kit) -> Option<El> {
    let offered = ledger::offered(w);
    let item = w.key();
    let verdict = s.ov.work.verdicts.get(&item).filter(|(_, submitted)| phase(w) != CHECK && w.submitted_at() == *submitted).map(|(said, _)| *said).or_else(|| crate::over::inbox::sent_for(&s.ov.inbox, w).map(said));
    let note = s.ov.work.notes.get(&item);
    if offered.is_empty() && note.is_none() && verdict.is_none() {
        return None;
    }
    let busy = s.ov.work.acting.contains(&item);
    let held = s.ov.work.sends.held(&item);
    let mut r = row().w_full().gap(8.0).items_center().flex_wrap();
    for m in offered {
        let id = item.clone();
        r = r.child(Button::new(m.label()).variant(ButtonVariant::Outline).control_size(ControlSize::Small).disabled(busy || held.is_some_and(|h| h != m || !s.ov.work.sends.asks_again(&item, m))).on_press(move |s: &mut App| start(s, &id, m)).build(k).key(format!("work-move-{m:?}")));
    }
    if let Some(m) = held.filter(|_| !busy) {
        let (id, words) = (item.clone(), s.ov.work.sends.held_words(&item, m).unwrap_or_default().to_string());
        if s.ov.work.sends.asks_again(&item, m) {
            r = r.child(Button::new("Ask again").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).help("Asks Agenthail about the same send").on_press(move |s: &mut App| send(s, &id, m, &words)).build(k).key("work-ask-again"));
        }
        let id = item.clone();
        r = r.child(Button::new("Send as new").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).help("Sends it again as a fresh request, so it can show up twice if the first one landed").on_press(move |s: &mut App| send_new(s, &id, m)).build(k).key("work-send-new"));
    }
    if let Some(v) = verdict {
        r = r.child(text(v.to_string()).font(k.text(META_MED)).color(strong(k)).key("work-verdict"));
    }
    if busy {
        r = r.child(text("Sending…".to_string()).font(k.text(META)).color(weak(k)));
    } else if let Some((failed, n)) = note {
        r = r.child(text(n.clone()).font(k.text(META)).color(if *failed { ui::needs_color(k) } else { base(k) }).wrap().shrink());
    }
    Some(r)
}

pub fn words_dialog(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some(n) = &s.ov.work.words else { return };
    let held = changed_while_held(s, n);
    let settled = settled_while_open(s, n);
    let refused = words_refusal(s, n);
    let problem = ledger::words_problem(n.m, &n.text.text).or(refused.filter(|r| *r != SENDING)).or(held.then_some(ledger::CHANGED_WORDS)).or(settled.then_some(ledger::SETTLED_WHILE_OPEN)).or(refused);
    let (title, label, placeholder, yes, about) = match n.m {
        Move::Park => ("Park", "Why it waits", "What should happen before anyone picks this up?", "Park", "It leaves the board until someone unparks it."),
        _ => ("Comment on", "Comment", "Your note for whoever works on this", "Add comment", "It goes on the item's timeline, where its workers read it."),
    };
    let input = text_input(&n.text, k.text(BODY))
        .key("work-words-input")
        .label(label)
        .w_full()
        .min_h(72.0)
        .color(strong(k))
        .placeholder(placeholder, weak(k))
        .on_edit(|s: &mut App| &mut s.ov.work.words.as_mut().expect("the dialog is open").text)
        .on_submit(|s: &mut App, _: &mut Tx| send_words(s));
    let field = col().w_full().px(10.0).py(8.0).radius(8.0).fill(k.c.surface_base).border(1.0, ui::rule(k)).child(input);
    let buttons = row()
        .w_full()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.ov.work.words = None).build(k).key("work-words-cancel"))
        .child(Button::new(yes).variant(ButtonVariant::Contrast).control_size(ControlSize::Small).disabled(problem.is_some()).on_press(send_words).build(k).key("work-words-send"));
    let mut body = col().w_full().gap(10.0).px(16.0).pb(16.0).child(field);
    if let Some(r) = refused.filter(|r| *r != SENDING) {
        body = body.child(text(r.to_string()).font(k.text(META)).color(ui::needs_color(k)).wrap().w_full());
    } else if held {
        body = body.child(text(ledger::CHANGED_WORDS.to_string()).font(k.text(META)).color(ui::needs_color(k)).wrap().w_full());
    } else if settled {
        body = body.child(text(ledger::SETTLED_WHILE_OPEN.to_string()).font(k.text(META)).color(ui::needs_color(k)).wrap().w_full());
    }
    let body = body.child(buttons);
    Dialog::new("work-words", format!("{title} {}", ui::short_title(&n.title, 48)))
        .description(about)
        .open(true)
        .fit()
        .width(460.0)
        .on_close(|s: &mut App| s.ov.work.words = None)
        .child(body)
        .build(k, layer);
}
