use rune_kit::{IconButton, IconButtonVariant};

use agenthail_ui::form;
use agenthail_ui::menu::{Menu, MenuItem};
use agenthail_ui::nav::Route;
use feed::decisions::Decision;
use feed::derive::Work;
use feed::derive::needs::Target;
use feed::derive::review_brief::{CHANGED, CHECKED, SEE};
use feed::derive::timeline as history;
use feed::worksearch::Unread;

use super::*;
use crate::over::overview::{lanes as project, parts};
use crate::shell::beside;

const ASKED_LINES: usize = 6;
const GOAL_LINES: usize = 8;
const SPARED: usize = 2;
const LATEST: usize = 3;
const LATEST_LINES: usize = 3;
const PEOPLE: usize = 4;
const BUTTON_PAD: f32 = 16.0;
const SECTION: f32 = 160.0;
const MENU: &str = "work-more";

struct Acts {
    shown: Vec<Move>,
    more: Vec<Move>,
}

impl Acts {
    fn of(w: &Work) -> Acts {
        let away = |m: &Move| match m {
            Move::Park => true,
            Move::Reopen => w.state == "done",
            Move::Comment => under_review(w),
            _ => false,
        };
        let (more, shown) = ledger::offered(w).into_iter().partition(away);
        Acts { shown, more }
    }
}

pub(super) fn page(s: &App, cx: &mut Cx<App>, read: &Work, w: &Work, main_kit: &Kit) -> El {
    let k = cx.kit();
    let key = w.key();
    let reviewing = under_review(w);
    let listed = crate::over::work_review(s, &key);
    let linked = pr_of(s, w, &listed.clone().unwrap_or_default(), pr(w).as_deref());
    let acts = Acts::of(read);
    let doubts = in_doubt(s, read, &k);
    let away = acts.shown.is_empty() || s.ov.work.sends.held(&key).is_some_and(|m| acts.more.contains(&m));
    let (above, beside) = if away { (doubts, Vec::new()) } else { (Vec::new(), doubts) };

    let mut rows = vec![beside::head(&list(&key), space::S8, head(s, w, reviewing && listed.is_none(), &k))];
    rows.extend(lines(s, w, listed.is_none(), &k));
    rows.extend(row_of(above).map(|r| r.key("work-sends")));
    if reviewing {
        rows.push(match &listed {
            Some(d) => review(s, w, d, &k),
            None => waiting(s, w, &k),
        });
    }
    rows.extend(holder(s, w, &k));
    if !reviewing {
        rows.extend(row_of(acts.shown.iter().map(|m| act(s, read, *m, ControlSize::Regular, &k)).chain(beside).collect()).map(|r| r.key("work-actions")));
    }
    let pull = pull_request(linked, commit(w).as_deref(), &k);
    if reviewing {
        rows.extend(pull);
        rows.extend(brief_rows(w, listed.is_some()).into_iter().map(|(title, body)| part(&format!("work-brief-{title}"), title, words(body, &k), &k)));
        rows.extend(checks(s, w, &k));
        rows.extend(goal(s, w, &k));
    } else {
        rows.extend(goal(s, w, &k));
        rows.extend(checks(s, w, &k));
        rows.extend(pull);
    }
    rows.extend(latest(s, w, &k));
    rows.extend(people(s, w, &k));

    let more = (!acts.more.is_empty()).then(|| more_button(&key, &k));
    let actions = row().gap(space::S4).items_center().children(ui::needs_button(s, &k)).children(more);
    framed(s, cx, &key, Some(&w.project), rows, true, Some(actions), main_kit)
}

fn list(key: &WorkKey) -> String {
    format!("work-{}-{}", key.ledger, key.id)
}

fn framed(s: &App, cx: &mut Cx<App>, key: &WorkKey, project: Option<&str>, rows: Vec<El>, headed: bool, actions: Option<El>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let rows = col().key("work-rows").w_full().max_w(parts::MAIN_MAX).gap(space::S24).children(rows).growth(rune::GrowthSpec::default()).virtualize(SECTION).virtual_overscan(8.0, 4.0);
    let page = col().w_full().px(form::gutter(space::S24)).pt(space::S8).pb(space::S48).child(rows);
    let (list, scroller) = (list(key), col().w_full().h_full().scroll(ScrollSpec { stick_bottom: false }));
    let body = if headed { beside::scrolls_rows(&list, Some(crate::shell::keep::Rows::Page("work-rows")), scroller, 0.0) } else { beside::scrolls_in::<App>(&list, Some(crate::shell::keep::Rows::Page("work-rows")), scroller, 0.0) }.child(page);
    let name = project.map(|p| s.ov.d.project_name(p)).unwrap_or_default();
    let open = project.map(str::to_string);
    let bar = crate::over::lanes::touch::bar(s, &name, move |s| all_work(s, open.as_deref()), &k);
    let page = Page::new(body).title(bar).actions(actions);
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, project, None, &k)), page, main_kit)
}

fn all_work(s: &mut App, project: Option<&str>) {
    if let Some(p) = project {
        crate::over::lanes::open(s, p, None);
    }
}

pub(super) fn missing(s: &App, cx: &mut Cx<App>, key: &WorkKey, main_kit: &Kit) -> El {
    let k = cx.kit();
    let project = s.ov.d.projects.iter().map(|p| p.key.as_str()).find(|p| *p == key.ledger || s.ov.d.record(p).is_some_and(|r| r.ledger_key == key.ledger));
    let says = |t: &str| text(t.to_string()).font(k.text(BODY)).color(theme::ink2()).wrap();
    let rows = match crate::over::worksearch::opening(s, key) {
        Some(Some(Unread::Gone(_))) => {
            let open = project.map(str::to_string);
            let all = open.map(|p| row().key("work-all-row").child(crate::ui::quiet_button(Button::new("All work"), &k).on_press(move |s: &mut App| all_work(s, Some(&p))).build(&k).key("work-all")));
            vec![says("This item isn't here any more.").key("work-gone")].into_iter().chain(all).collect()
        }
        Some(Some(Unread::Failed(why))) => {
            let again = key.clone();
            vec![says("Couldn't open this item.").key("work-unread"), says(why).key("work-why"), row().key("work-retry-row").child(crate::ui::quiet_button(Button::new("Retry"), &k).on_press(move |s: &mut App| crate::over::worksearch::read(s, &again)).build(&k).key("work-retry"))]
        }
        _ => vec![parts::skeleton_rows("work", 5, &k)],
    };
    framed(s, cx, key, project, rows, false, ui::needs_button(s, &k), main_kit)
}

fn row_of(parts: Vec<El>) -> Option<El> {
    (!parts.is_empty()).then(|| row().w_full().gap(space::S8).items_center().flex_wrap().children(parts))
}

fn card() -> El {
    col().w_full().gap(space::S16).padding(space::S16).radius(radius::CARD).fill(theme::raised())
}

fn words(t: impl Into<String>, k: &Kit) -> El {
    text(t.into()).font(k.text(BODY)).color(theme::ink()).wrap_anywhere()
}

fn part(key: &str, title: &str, body: El, k: &Kit) -> El {
    col().key(key.to_string()).w_full().gap(space::S12).child(text(title.to_string()).font(k.text(TITLE)).color(theme::ink()).wrap()).child(body)
}

fn labelled(label: &str, body: El, k: &Kit) -> El {
    col().w_full().gap(space::S4).child(text(label.to_string()).font(k.text(META)).color(theme::ink2()).wrap()).child(body)
}

fn lines_of(t: &str, style: rune::TextStyle, width: f32) -> usize {
    t.split('\n').map(|line| ui::fit_lines(line, style, width, usize::MAX).lines().count().max(1)).sum()
}

fn flip(s: &mut App, key: &str) {
    if !s.ov.work.open.remove(key) {
        s.ov.work.open.insert(key.to_string());
    }
}

fn opened(s: &App, key: &str) -> bool {
    s.ov.work.open.contains(key)
}

fn slot(id: &str, w: &Work) -> String {
    format!("{id}-{}-{}", w.ledger_key(), w.id)
}

fn folded(s: &App, id: &str, w: &Work, t: String, most: usize, k: &Kit) -> El {
    let key = slot(id, w);
    let width = ui::fit_width(s, &key);
    let long = width.is_some_and(|width| lines_of(&t, k.text(BODY), width) > most + SPARED);
    let open = opened(s, &key);
    let body = words(t, k);
    let body = if !open && (long || width.is_none()) { body.max_lines(most) } else { body };
    let button = long.then(|| {
        let key = key.clone();
        parts::text_button(if open { "Show less" } else { "Show all" }, format!("work-show-{id}"), k).ml(-space::S4).on_press(move |s: &mut App| flip(s, &key))
    });
    ui::measured(s, col().key(format!("fold-{id}")).w_full(), key.clone()).child(body).children(button.map(|b| row().child(b)))
}

fn head(s: &App, w: &Work, quiet: bool, k: &Kit) -> El {
    let facts: Vec<String> = [feed::derive::text::capital(&w.kind), w.priority.clone()].into_iter().filter(|p| !p.trim().is_empty()).collect();
    col()
        .key("work-head")
        .w_full()
        .gap(space::S8)
        .child(text(plain(&w.text)).font(k.text(TITLE)).color(theme::ink()).wrap_anywhere())
        .children((!facts.is_empty()).then(|| text(facts.join(" · ")).font(k.text(META)).color(theme::ink2())))
        .children(steps(s, w, quiet, k).map(|e| row().w_full().pt(space::S4).child(e)))
}

fn steps(s: &App, w: &Work, quiet: bool, k: &Kit) -> Option<El> {
    let at = feed::derive::phase::shown_step(&w.phase, &w.state)?;
    let mut step = ui::Step::of(s, w);
    step.yours &= !quiet;
    step.working &= !step.shipped;
    let width = ui::fit_width(s, "work-steps").unwrap_or(form::column() - form::beside_clock() - 2.0 * form::gutter(space::S24));
    let names = feed::derive::phase::PHASES.len();
    let fits = w.steps.names().enumerate().all(|(i, n)| rune::text::advance(n, k.text(if i == at { BODY_STRONG } else { META })) + space::S4 <= width / names as f32);
    let shown = if fits {
        ui::stepper(w, &step, k)
    } else {
        row().gap(space::S12).items_center().child(crate::over::work_row::phase_meter(Some(at), step.color(), k)).child(text(w.steps.name(at).to_string()).font(k.text(BODY_STRONG)).color(theme::ink()))
    };
    Some(ui::measured(s, col().key("work-steps").w_full(), "work-steps".into()).child(shown))
}

fn since(s: &App, at: &str) -> String {
    match s.ov.d.ago(at).as_str() {
        "" => String::new(),
        "now" => " just now".into(),
        ago => format!(" {ago} ago"),
    }
}

fn because(said: String, why: Option<String>) -> String {
    match why {
        Some(why) => format!("{said}: {why}"),
        None => said,
    }
}

fn standing(s: &App, w: &Work) -> Option<String> {
    let entry = |state: &str| history::latest_state(w, state);
    let after = |at: Option<&str>| at.map(|at| since(s, at)).unwrap_or_default();
    let reason = |t: Option<&feed::derive::Entry>| t.and_then(|t| history::reason(t.text.as_deref()?));
    match w.state.as_str() {
        "parked" => Some(because("Parked".into(), history::parked_for(w))),
        "closed" => Some(because(format!("Closed{}", after(entry("closed").map(|t| t.at.as_str()))), reason(entry("closed")))),
        "done" => Some(format!("Done{}", after(entry("done").map(|t| t.at.as_str())))),
        _ => history::sent_back(w).map(|t| because(format!("Sent back{}", since(s, &t.at)), reason(Some(t)))),
    }
}

fn lines(s: &App, w: &Work, unlisted: bool, k: &Kit) -> Vec<El> {
    let key = w.key();
    let line = |t: String, color: rune::Color| text(t).font(k.text(BODY)).color(color).wrap_anywhere();
    let mut out = Vec::new();
    if !under_review(w) {
        out.extend(standing(s, w).map(|t| line(t, theme::ink())));
        let wanted = s.ov.needs.iter().find(|n| matches!(&n.target, Target::Work(k) if *k == key)).map(|n| format!("Your move: {}", n.wanted()));
        let held = w.assignee.as_deref().map(str::trim).unwrap_or_default();
        let open = !matches!(w.state.as_str(), "done" | "closed" | "parked");
        out.extend(match wanted {
            Some(wanted) => Some(line(wanted, theme::you())),
            None if open && held == ledger::PERSON => Some(line("Your move: you have it".into(), theme::you())),
            None if open && held.is_empty() => Some(line("Nobody has it yet".into(), theme::ink2())),
            None => None,
        });
    }
    let stale = crate::over::worksearch::note(s, &key).filter(|_| !project::said_above(s));
    let moved = unlisted.then(|| crate::over::inbox::moved_for(&s.ov.inbox, w)).flatten();
    out.extend(stale.into_iter().chain(moved).map(|t| line(t, theme::ink2())));
    out.into_iter().enumerate().map(|(i, e)| e.key(format!("work-line-{i}"))).collect()
}

fn brief_rows(w: &Work, changed_shown: bool) -> Vec<(&'static str, String)> {
    feed::derive::review_brief::rows(w).into_iter().filter(|(t, _)| matches!(*t, SEE | CHECKED) || *t == CHANGED && !changed_shown).collect()
}

fn summary(w: &Work, k: &Kit) -> El {
    let steps = shown(w);
    let of = |o: Outcome| steps.iter().filter(|p| p.outcome() == o).count();
    if steps.is_empty() {
        return text("No checks were recorded.".to_string()).font(k.text(BODY)).color(theme::ink2()).wrap();
    }
    let counted = [(of(Outcome::Failed), "failed", theme::fail()), (of(Outcome::NotRun), "not run", theme::ink2()), (of(Outcome::Stale), "out of date", theme::ink2())];
    let part = |t: String, color| text(t).font(k.text(BODY)).color(color);
    row()
        .w_full()
        .gap(space::S4)
        .flex_wrap()
        .child(part(format!("{} of {} passed", of(Outcome::Passed), steps.len()), theme::ink()))
        .children(counted.into_iter().filter(|(n, ..)| *n > 0).map(|(n, word, color)| part(format!("· {n} {word}"), color)))
}

fn review(s: &App, w: &Work, d: &Decision, k: &Kit) -> El {
    let v = Verdict::of(s, d);
    let note = v.note.or_else(|| v.behind.then(|| "There's a newer version than the one shown here, so it can't be approved yet.".to_string()));
    let changed = feed::derive::review_brief::rows(w).into_iter().find(|(t, _)| *t == CHANGED || *t == "What was built");
    let raised = feed::derive::work::raised(w);
    let failed: Vec<El> = shown(w).into_iter().filter(|p| p.outcome() == Outcome::Failed).map(|p| words(format!("Failed: {}", plain(&p.title)), k).color(theme::fail())).collect();
    let ci = s.ov.d.failing_pr(w).map(|p| if p.number > 0 { format!("CI is failing on PR #{}", p.number) } else { "CI is failing on the pull request".into() });
    let checks = col().w_full().gap(space::S4).child(summary(w, k)).children(failed).children(ci.map(|t| words(t, k).color(theme::fail())));
    card()
        .key("work-your-move")
        .fill(theme::you_wash())
        .child(
            row()
                .w_full()
                .gap(space::S8)
                .items_center()
                .flex_wrap()
                .child(text("Your move".to_string()).font(k.text(BODY_STRONG)).color(theme::you()))
                .child(text(format!("sent{}", since(s, &w.submitted_at()))).font(k.text(META)).color(theme::ink2())),
        )
        .children((!w.acceptance.trim().is_empty()).then(|| labelled("What was asked", folded(s, "asked", w, plain(&w.acceptance), ASKED_LINES, k), k)))
        .children(changed.map(|(_, t)| labelled("What changed", folded(s, "changed", w, t, ASKED_LINES, k), k)))
        .child(if w.proof.is_empty() { checks } else { labelled("Checks", checks, k) })
        .children((!raised.is_empty()).then(|| labelled("Raised since it was sent", col().w_full().gap(space::S8).children(raised.into_iter().map(|t| words(t, k))), k)))
        .child(verdict_buttons(s, d, v.label, v.ready, k))
        .children(note.map(|n| crate::ui::answers::saying(s, &[&d.id()], &n, false, text(n.clone()).font(k.text(META)).color(theme::you()).wrap())))
        .child(text("Covers only what was sent. Newer work asks you again. This doesn't merge it.".to_string()).font(k.text(META)).color(theme::ink2()).wrap())
}

fn verdict_buttons(s: &App, d: &Decision, label: Option<&'static str>, ready: bool, k: &Kit) -> El {
    const CHANGES: &str = "Ask for changes";
    let approve = label.unwrap_or("Approve");
    let (da, dc) = (d.clone(), d.clone());
    let a = crate::ui::send_button(Button::new(approve).shortcut("A").on_press(move |s: &mut App| crate::over::inbox::review(s, &da, feed::review::Verdict::Approve, "")), ready, k).build(k).key("work-approve");
    let c = crate::ui::quiet_button(Button::new(CHANGES), k).control_size(ControlSize::Regular).shortcut("C").disabled(!ready).on_press(move |s: &mut App| crate::over::inbox::ask_changes(s, &dc)).build(k).key("work-changes");
    let room = ui::fit_width(s, "work-verdict-row").unwrap_or(form::column() - 2.0 * form::gutter(space::S24) - 2.0 * space::S16);
    let widest = [approve, CHANGES].iter().map(|t| rune::text::advance(t, k.ty.ui)).fold(0.0, f32::max) + 2.0 * BUTTON_PAD;
    let buttons = if 2.0 * widest + space::S8 <= room {
        row().w_full().gap(space::S8).child(a.grow(1.0).w(1.0)).child(c.grow(1.0).w(1.0))
    } else {
        col().w_full().gap(space::S8).child(a.w_full()).child(c.w_full())
    };
    ui::measured(s, col().key("work-verdict-row").w_full(), "work-verdict-row".into()).child(buttons)
}

fn waiting(s: &App, w: &Work, k: &Kit) -> El {
    let sent = crate::over::inbox::sent_for(&s.ov.inbox, w);
    let title = sent.map_or_else(|| "In review".to_string(), str::to_string);
    let note = feed::review::unlisted_note(s.ov.inbox.inbox.as_ref(), w, |id| s.ov.d.name_of(id));
    card()
        .key("work-in-review")
        .gap(space::S4)
        .child(text(title).font(k.text(BODY_STRONG)).color(theme::ink()))
        .children(sent.is_none().then(|| text(note).font(k.text(BODY)).color(theme::ink2()).wrap()))
        .child(col().w_full().pt(space::S4).child(summary(w, k)))
}

fn chat_row(s: &App, id: &str, key: Option<&str>, said: Option<&str>, k: &Kit) -> El {
    let x = s.ov.d.session(id).or_else(|| crate::session(s, id));
    let busy = x.is_some_and(|x| feed::derive::sessions::live(x, &s.ov.needs));
    let state = match x {
        Some(x) => x.status(false, s.ov.d.now).0,
        None => "Can't reach this chat".into(),
    };
    let under: Vec<String> = said.map(str::to_string).into_iter().chain([state]).filter(|t| !t.trim().is_empty()).collect();
    let about = col()
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .gap(space::S2)
        .child(text(s.ov.d.name_of(id)).font(k.text(BODY)).color(theme::ink()).wrap_anywhere())
        .child(text(under.join(" · ")).font(k.text(META)).color(theme::ink2()).wrap());
    let base = row()
        .w_full()
        .min_h(form::target(0.0))
        .gap(space::S12)
        .items_center()
        .px(space::S16)
        .py(space::S8)
        .radius(radius::CARD)
        .fill(theme::raised())
        .child(crate::marks::kind(x.map_or("", |x| x.surface.as_str()), k))
        .child(about)
        .children(x.and_then(|x| crate::marks::Mark::of(x, busy)).map(|m| crate::marks::glyph(m, k)));
    let key = key.map_or_else(|| format!("work-chat-{id}"), str::to_string);
    if x.is_none() {
        return base.key(format!("{key}-gone"));
    }
    let open = id.to_string();
    base.key(key).role("button").label(format!("Open {}", s.ov.d.name_of(id))).hover(theme::hover()).on_press(move |s: &mut App| crate::over::nav::go(s, Route::session(open.clone())))
}

fn held_by(w: &Work) -> Option<&str> {
    let held = w.assignee.as_deref().map(str::trim).filter(|a| !a.is_empty() && *a != ledger::PERSON)?;
    (!matches!(w.state.as_str(), "done" | "closed" | "parked")).then_some(held)
}

fn holder(s: &App, w: &Work, k: &Kit) -> Option<El> {
    held_by(w).map(|id| chat_row(s, id, Some("work-holder"), Some("Has it"), k))
}

fn people(s: &App, w: &Work, k: &Kit) -> Option<El> {
    let mut seen: HashSet<&str> = held_by(w).into_iter().chain([ledger::PERSON, "agenthail", "agenthail-cli"]).collect();
    let others: Vec<&str> = w.timeline.iter().rev().filter(|t| matches!(t.kind.as_str(), "log" | "comment" | "state" | "brief")).map(|t| t.actor.as_str()).filter(|a| !a.trim().is_empty() && seen.insert(a)).take(PEOPLE).collect();
    (!others.is_empty()).then(|| part("work-people", "Also worked on it", col().w_full().gap(space::S8).children(others.into_iter().map(|id| chat_row(s, id, None, None, k))), k))
}

fn act(s: &App, w: &Work, m: Move, size: ControlSize, k: &Kit) -> El {
    let id = w.key();
    let blocked = blocked(s, &id, m);
    crate::ui::quiet_button(Button::new(m.label()), k).control_size(size).disabled(blocked).on_press(move |s: &mut App| start(s, &id, m)).build(k).key(format!("work-move-{m:?}"))
}

fn pull_request(linked: Option<feed::catalog::Pr>, commit: Option<&str>, k: &Kit) -> Option<El> {
    let commit = commit.map(|sha| format!("Commit {sha}"));
    let Some(p) = linked else {
        return commit.map(|c| text(c).font(k.text(META.features(TABULAR))).color(theme::ink2()));
    };
    let checks = feed::derive::work::checks_word(&p);
    let color = match checks {
        Some(c) if c.contains("failing") => theme::fail(),
        Some("merged" | "CI passed") => theme::pass(),
        _ => theme::ink2(),
    };
    let label = if p.number > 0 { format!("PR #{}", p.number) } else { "Pull request".into() };
    let about = col()
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .gap(space::S2)
        .child(text(label.clone()).font(k.text(BODY)).color(theme::ink()))
        .children(checks.map(|c| text(feed::derive::text::capital(c)).font(k.text(META)).color(color).wrap()))
        .children(commit.map(|c| text(c).font(k.text(META.features(TABULAR))).color(theme::ink2())));
    let url = p.url.clone();
    Some(
        row()
            .key("work-pr")
            .role("button")
            .label(format!("Open {label}"))
            .w_full()
            .min_h(form::target(0.0))
            .gap(space::S12)
            .items_center()
            .px(space::S16)
            .py(space::S8)
            .radius(radius::CARD)
            .fill(theme::raised())
            .hover(theme::hover())
            .on_press(move |_: &mut App| crate::open_link(&url))
            .child(icon(&icons::GITHUB, k.text_size(14.0)).color(theme::ink2()))
            .child(about),
    )
}

fn check(s: &App, w: &Work, i: usize, step: &Step, k: &Kit) -> El {
    let outcome = step.outcome();
    let key = slot(&format!("check-{}", if step.id.is_empty() { i.to_string() } else { step.id.clone() }), w);
    let passed = outcome == Outcome::Passed;
    let open = !passed || opened(s, &key);
    let (glyph, color, word) = match outcome {
        Outcome::Passed => (&icons::CIRCLE_CHECK, theme::pass(), "Passed"),
        Outcome::Failed => (&icons::CIRCLE_X, theme::fail(), "Failed"),
        Outcome::NotRun => (&icons::DASH, theme::ink2(), "Not run"),
        Outcome::Stale => (&icons::DASH, theme::ink2(), "Out of date"),
    };
    let said = |label: &str, t: &str| (!t.trim().is_empty()).then(|| text(format!("{label}: {}", plain(t))).font(k.text(META)).color(theme::ink2()).wrap_anywhere());
    let about = col()
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .gap(space::S4)
        .child(text(plain(&step.title)).font(k.text(BODY)).color(theme::ink()).wrap_anywhere())
        .children(open.then(|| text(word.to_string()).font(k.text(META)).color(color)))
        .children(open.then(|| said("Expected", &step.expected)).flatten())
        .children(open.then(|| said("Seen", &step.observed)).flatten());
    let base = row()
        .key(format!("proof-{i}"))
        .w_full()
        .min_h(form::target(0.0))
        .gap(space::S12)
        .items_start()
        .py(space::S12)
        .child(row().pt(space::S2).child(icon(glyph, k.text_size(14.0)).color(color)))
        .child(about);
    let base = if i == 0 { base } else { base.border_sides([1.0, 0.0, 0.0, 0.0], theme::line()) };
    if !passed {
        return base;
    }
    base.role("button").label(format!("Passed: {}", plain(&step.title))).on_press(move |s: &mut App| flip(s, &key))
}

fn checks(s: &App, w: &Work, k: &Kit) -> Option<El> {
    let mut steps = shown(w);
    if steps.is_empty() {
        return None;
    }
    steps.sort_by_key(|p| match p.outcome() {
        Outcome::Failed => 0,
        Outcome::NotRun => 1,
        Outcome::Stale => 2,
        Outcome::Passed => 3,
    });
    let rows = col().key("work-proof").w_full().children(steps.iter().enumerate().map(|(i, p)| check(s, w, i, p, k)));
    Some(part("work-checks", "Checks", col().w_full().gap(space::S4).children((!under_review(w)).then(|| summary(w, k))).child(rows), k))
}

fn goal(s: &App, w: &Work, k: &Kit) -> Option<El> {
    (!w.description.trim().is_empty()).then(|| part("work-goal", "Goal", folded(s, "goal", w, plain(&w.description), GOAL_LINES, k), k))
}

fn happened(step: &history::Step) -> String {
    let t = step.entry;
    let reason = || t.text.as_deref().and_then(history::reason);
    match (t.kind.as_str(), t.state.as_deref()) {
        ("state", Some("in_progress")) if step.moved_back => because("Sent back".into(), reason()),
        ("state", Some("closed")) => because("Closed".into(), reason()),
        _ => step.what.clone(),
    }
}

fn latest(s: &App, w: &Work, k: &Kit) -> Option<El> {
    let all = history::timeline(w, usize::MAX);
    let key = slot("history", w);
    let open = opened(s, &key);
    let most = if open { all.len() } else { LATEST };
    let said: Vec<String> = all.iter().take(most).map(happened).collect();
    let cut = all.len() > LATEST || all.iter().take(LATEST).any(|t| happened(t).chars().count() > CLIP);
    let last = said.len().checked_sub(1)?;
    let rows = col().w_full().children(all.iter().zip(&said).enumerate().map(|(i, (step, said))| {
        let body = whole(text(if open { said.clone() } else { clip(said, CLIP) }).font(k.text(META)).color(theme::ink2()));
        entry(s, step, theme::ink(), i == last, if open { body } else { body.max_lines(LATEST_LINES) }, k)
    }));
    let label = if open { "Show less".to_string() } else if all.len() > LATEST { format!("Show all {}", all.len()) } else { "Show all".to_string() };
    let button = cut.then(|| row().child(parts::text_button(&label, "work-show-history".into(), k).ml(-space::S4).on_press(move |s: &mut App| flip(s, &key))));
    Some(part("work-history", "History", col().w_full().child(rows).children(button), k))
}

fn more_button(key: &WorkKey, k: &Kit) -> El {
    let key = key.clone();
    IconButton::new(&agenthail_ui::icons::MORE)
        .variant(IconButtonVariant::Ghost)
        .label("More actions")
        .on_press(move |s: &mut App| s.ov.work.menu = if s.ov.work.menu.as_ref() == Some(&key) { None } else { Some(key.clone()) })
        .build(k)
        .key(format!("{MENU}-trigger"))
}

fn menu_acts(s: &App) -> Option<(WorkKey, Vec<Move>)> {
    let key = s.ov.work.menu.as_ref().filter(|key| form::touch() && s.route().and_then(|at| at.work_key()).as_ref() == Some(*key))?;
    let more = Acts::of(s.ov.d.work.get(key)?).more;
    (!more.is_empty()).then(|| (key.clone(), more))
}

pub fn menu_open(s: &App) -> bool {
    menu_acts(s).is_some()
}

pub fn menu(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some((key, acts)) = menu_acts(s) else { return };
    let mut m = Menu::new(MENU).title("Actions").open(true).min_width(200.0).on_close(|s: &mut App| s.ov.work.menu = None);
    for act in acts {
        let id = key.clone();
        m = m.item(MenuItem::new(act.label()).key(format!("work-menu-{act:?}")).disabled(blocked(s, &key, act)).on_select(move |s: &mut App| {
            s.ov.work.menu = None;
            start(s, &id, act);
        }));
    }
    m.build(k, layer);
}
