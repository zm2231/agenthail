use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::Receiver;

use rune::{Cx, El, ScrollSpec, TextEdit, Tx, col, el, icon, row, text, text_input};
use agenthail_ui::dialog::Dialog;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, KitCx};
use rune_theme_opencode::icons;
use serde_json::Value;

use feed::catalog::RespondError;
use feed::ledger::{self, Move};

use feed::derive::phase::{CHECK, phase};
use feed::derive::proof::{Outcome, ProofCounts, Step, shown};
use feed::derive::work::{commit, pr, unchecked};
use feed::wake::Sender;

use crate::over::work_row::TABULAR;
use agenthail_ui::theme::{self, BODY, BODY_STRONG, CAPTION, META, PAGE, READ, TITLE, radius, space};
use crate::over::{WorkKey, plain, short_id};
use crate::over::ui::{self, strong, weak};
use agenthail_ui::page::Page;
use crate::App;
use agenthail_ui::wake::channel;

mod touch;
pub use touch::{menu, menu_open};

const MAIN_MAX: f32 = 760.0;
const SIDE: f32 = 280.0;
const TWO_COLUMNS_FROM: f32 = 1000.0;
const MEASURED: &str = "work-page-width";
const TIMELINE_MAX: usize = 20;
const CLIP: usize = 180;

fn whole(words: El) -> El {
    words.wrap()
}

fn heading(t: &str, note: Option<String>, k: &Kit) -> El {
    row()
        .w_full()
        .gap(space::S8)
        .items_center()
        .flex_wrap()
        .child(text(t.to_string()).font(k.text(TITLE)).color(theme::ink()))
        .children(note.map(|n| text(n).font(k.text(META)).color(theme::ink2()).wrap().shrink().min_w(0.0)))
}

fn section(t: &str, note: Option<String>, body: El, k: &Kit) -> El {
    col().w_full().gap(space::S12).child(heading(t, note, k)).child(body)
}

fn proof_row(i: usize, step: &Step, k: &Kit) -> El {
    let outcome = step.outcome();
    let (glyph, color) = match outcome {
        Outcome::Passed => (&icons::CIRCLE_CHECK, theme::pass()),
        Outcome::Failed => (&icons::CIRCLE_X, theme::fail()),
        Outcome::NotRun | Outcome::Stale => (&icons::DASH, theme::ink3()),
    };
    let observed = if step.observed.is_empty() { "Nothing observed yet.".to_string() } else { plain(&step.observed) };
    let revision: String = step.revision.chars().take(9).collect();
    let r = row()
        .key(format!("proof-{i}"))
        .w_full()
        .gap(space::S12)
        .items_start()
        .py(space::S12)
        .child(row().pt(space::S2).child(icon(glyph, k.text_size(14.0)).color(color)))
        .child(
            col()
                .grow(1.0)
                .w(1.0)
                .min_w(0.0)
                .gap(space::S4)
                .child(
                    row()
                        .w_full()
                        .gap(space::S8)
                        .items_center()
                        .child(text(plain(&step.title)).font(k.text(BODY_STRONG)).color(theme::ink()).wrap().grow(1.0).w(1.0).min_w(0.0))
                        .children((!revision.is_empty()).then(|| text(revision).font(k.text(CAPTION)).color(theme::ink3())))
                        .child(text(outcome.label().to_string()).font(k.text(CAPTION)).color(color)),
                )
                .child(whole(text(format!("Expected: {}", plain(&step.expected))).font(k.text(META)).color(theme::ink2())))
                .child(whole(text(format!("Observed: {observed}")).font(k.text(META)).color(if step.observed.is_empty() { theme::ink3() } else { theme::ink2() }))),
        );
    if i == 0 { r } else { r.border_sides([1.0, 0.0, 0.0, 0.0], theme::line()) }
}

fn meta_line(s: &App, w: &crate::over::Work) -> String {
    let holder = w.assignee.as_deref().map(|a| s.ov.d.name_of(a));
    [Some(short_id(&w.id)), Some(w.priority.clone()), Some(w.kind.clone()), holder].into_iter().flatten().filter(|p| !p.trim().is_empty()).collect::<Vec<_>>().join(" · ")
}

fn under_review(w: &crate::over::Work) -> bool {
    phase(w) == CHECK && !matches!(w.state.as_str(), "done" | "closed" | "parked")
}

fn standing(s: &App, w: &crate::over::Work) -> (String, bool) {
    match s.ov.d.whose_move(w).as_str() {
        _ if w.state == "parked" => ("Parked. It's off the board until someone unparks it.".into(), false),
        _ if w.state == "closed" => ("Closed without shipping. Reopen it to put it back on the board.".into(), false),
        _ if w.state == "done" => ("Done. Nothing waits on you.".into(), false),
        "You" => ("Your move. You hold it.".into(), true),
        whose => (format!("{whose}'s move. Nothing waits on you yet."), false),
    }
}

fn not_found(s: &App, cx: &mut Cx<App>, key: &WorkKey, main_kit: &Kit) -> El {
    if agenthail_ui::form::touch() {
        return touch::missing(s, cx, key, main_kit);
    }
    let k = cx.kit();
    let note = col().key("work-note").w_full().padding(space::S24).children(crate::over::worksearch::note(s, key).map(|n| text(n).font(k.text(BODY)).color(weak(&k)).wrap()));
    let page = Page { title: crate::over::nav::arrows(s, &k), actions: ui::needs_button(s, &k), body: note, detail: None };
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, main_kit)
}

pub fn view(s: &App, cx: &mut Cx<App>, key: &WorkKey, _layer: &mut Vec<El>, main_kit: &Kit) -> El {
    let Some(w) = s.ov.d.work.get(key) else { return not_found(s, cx, key, main_kit) };
    let k = cx.kit();
    let read = w;
    let decided;
    let w = match crate::over::inbox::sent_for(&s.ov.inbox, w).and_then(feed::review::from_outcome).filter(|_| under_review(w)) {
        Some(verdict) => {
            decided = feed::review::decided(w, verdict, &time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default());
            &decided
        }
        None => w,
    };
    if agenthail_ui::form::touch() {
        return touch::page(s, cx, read, w, main_kit);
    }
    let project = s.ov.d.project_name(&w.project);
    let reviewing = under_review(w);
    let commit = commit(w);
    let revision = commit.clone().map(|c| c.chars().take(9).collect::<String>()).unwrap_or_else(|| "the latest revision".into());
    let listed = crate::over::work_review(s, key);
    let review = listed.clone().unwrap_or_default();
    let linked = pr_of(s, w, &review, pr(w).as_deref());

    let notes: Vec<String> = crate::over::worksearch::note(s, key).into_iter().chain(listed.is_none().then(|| crate::over::inbox::moved_for(&s.ov.inbox, w)).flatten()).collect();
    let header = col()
        .w_full()
        .gap(space::S8)
        .child(whole(text(plain(&w.text)).font(k.text(PAGE)).color(theme::ink())))
        .child(text(meta_line(s, w)).font(k.text(META)).color(theme::ink2()).wrap())
        .child(row().w_full().pt(space::S8).child(ui::stepper(s, w, &ui::Step::of(s, w), &k)))
        .children((!reviewing).then(|| standing(s, w)).map(|(n, yours)| text(n).font(k.text(META)).color(if yours { theme::you() } else { theme::ink2() }).wrap()))
        .children(notes.into_iter().map(|n| text(n).font(k.text(META)).color(theme::you()).wrap()));

    let goal = if w.description.trim().is_empty() {
        text("No description was recorded for this item.".to_string()).font(k.text(META)).color(theme::ink3())
    } else {
        whole(text(plain(&w.description)).font(k.text(READ)).color(theme::ink())).max_w(680.0)
    };

    let main = col()
        .w_full()
        .min_w(0.0)
        .gap(space::S32)
        .children(reviewing.then(|| your_move(s, w, listed.as_ref(), &revision, linked.clone(), &k)))
        .children(reviewing.then(|| brief(w, &k)).flatten())
        .child(section("Goal", None, goal, &k))
        .child(proof(w, &k))
        .child(section("Timeline", None, timeline(s, w, TIMELINE_MAX, &k), &k));

    let side = col()
        .key("work-side")
        .w_full()
        .gap(space::S32)
        .child(agents(s, w, &k))
        .children(also_held(s, w, &k))
        .child(pull_request(linked, commit.as_deref(), &k))
        .children(moves(s, read, &k).map(|m| section("Actions", None, m, &k)));

    let two = ui::fit_width(s, MEASURED).is_some_and(|x| x >= TWO_COLUMNS_FROM);
    let columns = if two {
        row().w_full().gap(space::S32).items_start().child(main.grow(1.0).w(1.0).max_w(MAIN_MAX)).child(side.w(SIDE))
    } else {
        col().w_full().gap(space::S32).child(main).child(side)
    };
    let page = col().w_full().max_w(MAIN_MAX + space::S32 + SIDE + space::S32 * 2.0).gap(space::S32).px(space::S32).pt(space::S24).pb(space::S48).child(header).child(columns);
    let body = col()
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .on_layout({
            let pane = s.chat().id;
            move |s: &mut App, r: [f32; 4]| {
                ui::keep_width(s, pane, MEASURED, r[2]);
            }
        });
    let body = crate::shell::beside::scrolls(&format!("work-{}-{}", key.ledger, key.id), body, 0.0).child(page);

    let pkey = w.project.clone();
    let parts: &[(&str, bool)] = &[(&project, false), ("Work", false), (&ui::short_title(&plain(&w.text), 34), true)];
    let crumb = row()
        .gap(space::S12)
        .items_center()
        .shrink()
        .min_w(0.0)
        .child(crate::marks::monogram(&project, &k))
        .child(row().shrink().min_w(0.0).items_center().on_press(move |s: &mut App| crate::over::lanes::open(s, &pkey, None)).child(ui::crumb(parts, &k)));
    let page = Page::new(body).title(crate::over::nav::title(s, &k, crumb)).actions(ui::needs_button(s, &k));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, Some(&w.project), None, &k)), page, main_kit)
}

fn your_move(s: &App, w: &crate::over::Work, listed: Option<&feed::decisions::Decision>, revision: &str, linked: Option<feed::catalog::Pr>, k: &Kit) -> El {
    let held = listed.is_none().then(|| s.ov.inbox.inbox.as_ref().and_then(|i| feed::review::lead_of(&i.lead_handling, w))).flatten();
    let sent = listed.is_none().then(|| crate::over::inbox::sent_for(&s.ov.inbox, w)).flatten();
    let heading = match (held, sent) {
        (Some(h), _) => format!("With {}", s.ov.d.name_of(&h.held_by)),
        (None, Some(outcome)) => outcome.to_string(),
        (None, None) if listed.is_some() => "Your move".into(),
        (None, None) => "In review".into(),
    };
    let yours = listed.is_some() && held.is_none() && sent.is_none();
    let submitted = match s.ov.d.ago(&w.submitted_at()).as_str() {
        "" => String::new(),
        "now" => "submitted just now".into(),
        ago => format!("submitted {ago} ago"),
    };
    let mut links = row().gap(space::S4).items_center();
    if let Some(p) = linked {
        let label = if p.number > 0 { format!("Open PR #{}", p.number) } else { "Open PR".into() };
        links = links.child(Button::new(label).variant(ButtonVariant::Ghost).icon(&icons::GITHUB).on_press(move |_: &mut App| crate::open_link(&p.url)).build(k).key("work-open-pr"));
    }
    col()
        .key("work-your-move")
        .w_full()
        .gap(space::S12)
        .padding(space::S16)
        .radius(radius::CARD)
        .fill(if yours { theme::you_wash() } else { theme::raised() })
        .child(row().gap(space::S8).items_center().child(text(heading).font(k.text(BODY_STRONG)).color(if yours { theme::you() } else { theme::ink2() })).child(text(submitted).font(k.text(META)).color(theme::ink3())))
        .child(text("Does this revision do what was agreed?".to_string()).font(k.text(TITLE)).color(theme::ink()))
        .children((!w.acceptance.trim().is_empty()).then(|| {
            col()
                .w_full()
                .gap(space::S4)
                .pl(space::S12)
                .border_sides([0.0, 0.0, 0.0, 2.0], theme::ink3())
                .child(text("What was asked".to_string()).font(k.text(META)).color(theme::ink2()))
                .child(whole(text(plain(&w.acceptance)).font(k.text(BODY)).color(theme::ink())))
        }))
        .child(verdict_row(s, w, listed, revision, k))
        .child(links.w_full().child(ui::spacer()).child(Button::new("Next waiting").variant(ButtonVariant::Ghost).icon(&icons::ARROW_RIGHT).build(k).key("work-next").on_press(crate::over::next_need)).child(ui::ghost_keys(&["⌘", "J"], k)))
        .child(text(format!("Approval covers {revision} only. A new commit asks again. Merging is a separate step.")).font(k.text(META)).color(theme::ink3()).wrap())
}

fn brief(w: &crate::over::Work, k: &Kit) -> Option<El> {
    let rows: Vec<_> = feed::derive::review_brief::rows(w).into_iter().filter(|(t, _)| *t != "What was asked" || w.acceptance.trim().is_empty()).collect();
    if rows.is_empty() {
        return None;
    }
    let mut c = col().w_full().gap(space::S12);
    for (t, b) in &rows {
        c = c.child(col().w_full().gap(space::S2).child(text(t.to_string()).font(k.text(META)).color(theme::ink2())).child(whole(text(b.clone()).font(k.text(BODY)).color(theme::ink()))));
    }
    Some(section("Review brief", Some("read this before the proof".into()), c, k))
}

fn proof(w: &crate::over::Work, k: &Kit) -> El {
    let steps = shown(w);
    let counts = ProofCounts::of(&w.proof);
    let note = match counts.line() {
        Some(line) => line,
        None if steps.is_empty() => "No checks recorded on this item".to_string(),
        None => "Every recorded check is from before it was sent back or changed hands".to_string(),
    };
    let mut rows = col().w_full().key("work-proof");
    for (i, p) in steps.iter().enumerate() {
        rows = rows.child(proof_row(i, p, k));
    }
    let gaps: Vec<String> = steps.iter().filter_map(|p| p.gap()).chain(unchecked(w).iter().map(|u| format!("Raised after it was submitted: {u}"))).collect();
    let mut not_checked = col().w_full().gap(space::S4).pt(space::S8).child(text("Not checked".to_string()).font(k.text(BODY_STRONG)).color(theme::ink()));
    for g in &gaps {
        not_checked = not_checked.child(text(g.clone()).font(k.text(META)).color(theme::ink2()).wrap());
    }
    if gaps.is_empty() {
        not_checked = not_checked.child(text(if steps.is_empty() { "Nothing was recorded as checked." } else { "Every recorded check passed." }.to_string()).font(k.text(META)).color(theme::ink3()));
    }
    section("Proof", Some(note), col().w_full().child(rows).child(not_checked), k)
}

const AGENTS_SHOWN: usize = 4;

fn agents(s: &App, w: &crate::over::Work, k: &Kit) -> El {
    let mut people: Vec<(String, String)> = Vec::new();
    let mut seen = BTreeSet::new();
    for t in w.timeline.iter().rev() {
        let n = s.ov.d.name_of(&t.actor);
        if seen.insert(n.clone()) {
            people.push((n, t.actor.clone()));
        }
        if people.len() == AGENTS_SHOWN {
            break;
        }
    }
    let holder = w.assignee.as_ref().map(|a| s.ov.d.name_of(a));
    let mut c = col().w_full().gap(space::S4);
    if people.is_empty() {
        c = c.child(text("No one has worked on it yet.".to_string()).font(k.text(META)).color(theme::ink3()));
    }
    for (i, (n, actor)) in people.iter().enumerate() {
        let role = if Some(n) == holder.as_ref() { "Holds it" } else if i == 0 { "Last to act" } else { "Worked on it" };
        let session = s.ov.d.session(actor);
        let mark = session.and_then(|x| crate::marks::Mark::of(x, feed::derive::sessions::live(x, &s.ov.needs)));
        c = c.child(
            row()
                .w_full()
                .gap(space::S8)
                .items_center()
                .py(space::S4)
                .child(crate::marks::kind(session.map_or("", |x| x.surface.as_str()), k))
                .child(text(n.clone()).font(k.text(BODY)).color(theme::ink()).truncate().shrink().min_w(0.0))
                .children(mark.map(|m| crate::marks::glyph(m, k)))
                .child(ui::spacer())
                .child(text(role.to_string()).font(k.text(META)).color(theme::ink3())),
        );
    }
    section("Agents", None, c, k)
}

fn pull_request(linked: Option<feed::catalog::Pr>, commit: Option<&str>, k: &Kit) -> El {
    let mut c = col().w_full().gap(space::S4);
    match linked {
        Some(p) => {
            let checks = feed::derive::work::checks_word(&p);
            let failing = checks.is_some_and(|c| c.contains("failing"));
            let label = if p.number > 0 { format!("PR #{}", p.number) } else { "Pull request".into() };
            let url = p.url.clone();
            c = c.child(
                row()
                    .key("work-pr")
                    .w_full()
                    .gap(space::S8)
                    .items_center()
                    .py(space::S4)
                    .radius(radius::CONTROL)
                    .hover(theme::hover())
                    .on_press(move |_: &mut App| crate::open_link(&url))
                    .child(icon(&icons::GITHUB, k.text_size(14.0)).color(theme::ink2()))
                    .child(text(label).font(k.text(BODY)).color(theme::ink()))
                    .child(ui::spacer())
                    .children(checks.map(|w| text(w.to_string()).font(k.text(META)).color(if failing { theme::fail() } else if w == "merged" || w == "CI passed" { theme::pass() } else { theme::ink3() }))),
            );
            if !p.title.trim().is_empty() {
                c = c.child(text(p.title.clone()).font(k.text(META)).color(theme::ink2()).wrap());
            }
        }
        None => c = c.child(text("No pull request yet.".to_string()).font(k.text(META)).color(theme::ink3())),
    }
    if let Some(sha) = commit {
        c = c.child(text(format!("Commit {sha}")).font(k.text(META.features(TABULAR))).color(theme::ink3()));
    }
    section("Pull request", None, c, k)
}

fn also_held(s: &App, w: &crate::over::Work, k: &Kit) -> Option<El> {
    let holder = s.ov.d.session(w.assignee.as_deref()?)?;
    let others = s.ov.d.also_holds(holder, &w.key());
    if others.is_empty() {
        return None;
    }
    let mut c = col().w_full().gap(space::S2);
    for o in others {
        let open = o.key();
        c = c.child(
            row()
                .key(format!("also-{}-{}", o.ledger_key(), o.id))
                .w_full()
                .gap(space::S8)
                .items_center()
                .px(space::S8)
                .py(space::S4)
                .radius(radius::CONTROL)
                .hover(theme::hover())
                .on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::work(open.clone())))
                .child(text(plain(&o.text)).font(k.text(BODY)).color(theme::ink()).truncate().grow(1.0).min_w(0.0))
                .child(text(ui::mini_shown(o).1).font(k.text(META)).color(theme::ink3())),
        );
    }
    Some(section(&format!("{} also holds", s.ov.d.title(holder)), None, c, k))
}

pub fn pr_of(s: &App, w: &crate::over::Work, review: &feed::decisions::Decision, number: Option<&str>) -> Option<feed::catalog::Pr> {
    s.ov.d.work_pr(w, &review.prs, number)
}

struct Verdict {
    ready: bool,
    behind: bool,
    label: Option<&'static str>,
    note: Option<String>,
}

impl Verdict {
    fn of(s: &App, d: &feed::decisions::Decision) -> Verdict {
        let st = &s.ov.inbox;
        let current = crate::over::inbox::loaded_current(s, d);
        let label = if st.acting.contains(&d.id()) { Some(SENDING) } else { st.unconfirmed.contains(&d.hold_key()).then_some("Sent, not confirmed") };
        let note = crate::over::inbox::outdated(st, d).then(feed::review::needs_newer_note).or_else(|| crate::over::inbox::note_of(st, d));
        Verdict { ready: crate::over::inbox::reviewable(st, d) && current, behind: !current, label, note }
    }
}

fn verdict_row(s: &App, w: &crate::over::Work, d: Option<&feed::decisions::Decision>, revision: &str, k: &Kit) -> El {
    let missing = d.is_none();
    let fallback = feed::decisions::Decision::default();
    let d = d.unwrap_or(&fallback);
    let Verdict { ready, label, note, .. } = Verdict::of(s, d);
    let approve = label.map_or_else(|| format!("Approve outcome for {revision}"), str::to_string);
    let (da, dc) = (d.clone(), d.clone());
    let mut r = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(crate::ui::send_button(Button::new(approve).shortcut("A").on_press(move |s: &mut App| crate::over::inbox::review(s, &da, feed::review::Verdict::Approve, "")), ready, k).build(k).key("work-approve"))
        .child(ui::ghost_keys(&["A"], k))
        .child(crate::ui::quiet_button(Button::new("Ask for changes"), k).control_size(ControlSize::Regular).shortcut("C").disabled(!ready).on_press(move |s: &mut App| crate::over::inbox::ask_changes(s, &dc)).build(k).key("work-changes"))
        .child(ui::ghost_keys(&["C"], k));
    let note = if missing {
        Some(feed::review::unlisted_note(s.ov.inbox.inbox.as_ref(), w, |id| s.ov.d.name_of(id)))
    } else {
        note
    };
    if let Some(n) = note {
        let line = text(n.clone()).font(k.text(META)).color(if missing { theme::ink2() } else { theme::you() }).wrap().shrink().min_w(0.0);
        r = r.child(crate::ui::answers::saying_in_row(s, &[&d.id()], &n, line));
    }
    r
}

fn clip(t: &str, n: usize) -> String {
    if t.chars().count() > n { format!("{}…", t.chars().take(n).collect::<String>()) } else { t.to_string() }
}

fn entry(s: &App, step: &feed::derive::timeline::Step, back: rune::Color, last: bool, said: El, k: &Kit) -> El {
    let t = step.entry;
    let dot = el().size(7.0, 7.0).radius(3.5).fill(if step.moved_back { back } else if t.kind == "state" { theme::ink() } else { theme::ink3() });
    let rail = col().w(7.0).h_full().items_center().child(dot.mt(space::S4)).child(el().w(1.0).grow(1.0).fill(if last { rune::Color::TRANSPARENT } else { theme::line() }));
    row()
        .w_full()
        .gap(space::S12)
        .items_stretch()
        .child(rail)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(space::S2)
                .pb(space::S12)
                .child(row().gap(space::S8).items_center().child(text(s.ov.d.name_of(&t.actor)).font(k.text(BODY_STRONG)).color(theme::ink()).truncate().shrink()).child(text(s.ov.d.ago(&t.at)).font(k.text(CAPTION.features(TABULAR))).color(theme::ink3())))
                .child(said),
        )
}

fn timeline(s: &App, w: &crate::over::Work, max: usize, k: &Kit) -> El {
    let mut c = col().w_full().gap(0.0);
    let steps = feed::derive::timeline::timeline(w, max);
    let n = steps.len();
    if n == 0 {
        return text("Nothing has happened on it yet.".to_string()).font(k.text(META)).color(theme::ink3());
    }
    for (i, step) in steps.iter().enumerate() {
        let said = whole(text(clip(&step.what, CLIP)).font(k.text(META)).color(theme::ink2())).max_lines(3);
        c = c.child(entry(s, step, theme::fail(), i + 1 == n, said, k));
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
    pub menu: Option<WorkKey>,
    open: HashSet<String>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { tx, rx, acting: HashSet::new(), notes: HashMap::new(), verdicts: HashMap::new(), sends: ledger::Sends::default(), words: None, menu: None, open: HashSet::new() }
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
    let mut text = TextEdit::new(sends.kept_words(key, m).unwrap_or_default().to_string()).with_return_inserts_newline(agenthail_ui::form::touch());
    text.focused = true;
    let title = plain(&w.text);
    s.chat_mut().composer.focused = false;
    s.ov.work.words = Some(Words { item: key.clone(), title, m, text, held });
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
    if s.hosts.client().is_none() {
        s.ov.work.notes.insert(item.clone(), (true, "Fixture mode: not sent".into()));
        return;
    }
    let (key, body) = s.ov.work.sends.sending(w, m, words);
    fly(s, item, m, key, body);
}

fn fly(s: &mut App, item: &WorkKey, m: Move, key: String, body: Value) {
    let Some(client) = s.hosts.client().cloned() else { return };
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
        Some(w) if under_review(w) => true,
        Some(_) => {
            st.verdicts.insert(key.clone(), (said(&sent.outcome), sent.submitted.clone()));
            false
        }
        None => false,
    });
    st.verdicts.retain(|key, (_, submitted)| d.work.get(key).is_some_and(|w| !under_review(w) && w.submitted_at() == *submitted));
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

fn blocked(s: &App, item: &WorkKey, m: Move) -> bool {
    s.ov.work.acting.contains(item) || s.ov.work.sends.held(item).is_some_and(|h| h != m || !s.ov.work.sends.asks_again(item, m))
}

fn in_doubt(s: &App, w: &crate::over::Work, k: &Kit) -> Vec<El> {
    let item = w.key();
    let mut out = Vec::new();
    let verdict = s.ov.work.verdicts.get(&item).filter(|(_, submitted)| !under_review(w) && w.submitted_at() == *submitted).map(|(said, _)| *said).or_else(|| crate::over::inbox::sent_for(&s.ov.inbox, w).map(said));
    let note = s.ov.work.notes.get(&item);
    let busy = s.ov.work.acting.contains(&item);
    if let Some(m) = s.ov.work.sends.held(&item).filter(|_| !busy) {
        let (id, words) = (item.clone(), s.ov.work.sends.held_words(&item, m).unwrap_or_default().to_string());
        if s.ov.work.sends.asks_again(&item, m) {
            out.push(Button::new("Ask again").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).help("Asks Agenthail about the same send").on_press(move |s: &mut App| send(s, &id, m, &words)).build(k).key("work-ask-again"));
        }
        let id = item.clone();
        out.push(Button::new("Send as new").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).help("Sends it again as a fresh request, so it can show up twice if the first one landed").on_press(move |s: &mut App| send_new(s, &id, m)).build(k).key("work-send-new"));
    }
    if let Some(v) = verdict {
        out.push(text(v.to_string()).font(k.text(BODY_STRONG)).color(theme::ink()).key("work-verdict"));
    }
    if busy {
        out.push(text(SENDING.to_string()).font(k.text(META)).color(theme::ink3()));
    } else if let Some((failed, n)) = note {
        out.push(text(n.clone()).font(k.text(META)).color(if *failed { theme::fail() } else { theme::ink2() }).wrap().shrink());
    }
    out
}

fn moves(s: &App, w: &crate::over::Work, k: &Kit) -> Option<El> {
    let (offered, doubts) = (ledger::offered(w), in_doubt(s, w, k));
    if offered.is_empty() && doubts.is_empty() {
        return None;
    }
    let item = w.key();
    let buttons = offered.into_iter().map(|m| {
        let id = item.clone();
        crate::ui::quiet_button(Button::new(m.label()), k).control_size(ControlSize::Small).disabled(blocked(s, &item, m)).on_press(move |s: &mut App| start(s, &id, m)).build(k).key(format!("work-move-{m:?}"))
    });
    Some(row().w_full().gap(8.0).items_center().flex_wrap().children(buttons).children(doubts))
}

pub(crate) fn box_on(title: &str, about: &str, body: El, k: &Kit) -> El {
    let line = |t: &str, color| text(t.to_string()).font(k.text(BODY)).color(color);
    col().w_full().gap(space::S8).child(col().w_full().px(space::S16).gap(space::S4).child(line(title, theme::ink()).truncate()).child(line(about, theme::ink2()).wrap())).child(body)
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
    let dialog = if agenthail_ui::form::touch() {
        Dialog::new("work-words", if n.m == Move::Park { "Park" } else { "Comment" }).child(box_on(&n.title, about, body, k))
    } else {
        Dialog::new("work-words", format!("{title} {}", ui::short_title(&n.title, 48))).description(about).child(body)
    };
    dialog
        .open(true)
        .width(460.0)
        .on_close(|s: &mut App| s.ov.work.words = None)
        .build(k, layer);
}
