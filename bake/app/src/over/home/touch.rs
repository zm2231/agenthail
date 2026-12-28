use std::cell::Cell;
use std::cmp::Reverse;
use std::rc::Rc;

use rune::{El, GrowthSpec, ScrollSource, ScrollSpec, Tx, col, el, icon, row};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use agenthail_ui::form::{self, Form};
use agenthail_ui::nav::Route;
use agenthail_ui::theme::{self, BODY, BODY_STRONG, META, TITLE, radius, space};
use feed::catalog::{Session, parse_time};
use feed::decisions::{Decision, Own};

use super::{MORE_MOVES, Move, PROJECTS, QUIET, SHOWN_MOVES, YOUR_MOVE, listed, looking, more_button, no_projects, nothing, notes, problem, toggle};
use crate::App;
use crate::marks::{self, Mark};
use crate::over::decision_card::{self, MAX_W};
use crate::over::overview::{catchup, parts};
use crate::over::ui;
use crate::over::{Happened, Need, Project};
use crate::shell::beside;

const LIST: &str = "home-page";
const ROWS: &str = "home-rows";
const OPEN: &str = "home-open";
const WORKING: &str = "home-working";
const SHOWN_WORKING: usize = 3;
const QUESTION_LINES: usize = 3;
const PROJECT_CHARS: usize = 18;
const ROW: f32 = 60.0;
const SETTLES: u8 = 6;
const TOP: f32 = space::S8;

#[derive(Clone, Debug, PartialEq)]
pub enum Opened {
    Arriving { scrolled: Rc<Cell<bool>> },
    Settled(Option<String>, Option<Showing>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Showing {
    decision: String,
    asked: Option<String>,
    said: Option<String>,
    /// What the page says above it, which can come later and push it down.
    above: Vec<String>,
    /// The person scrolled since it said that, so the page stays where they put it.
    scrolled: Rc<Cell<bool>>,
}

impl Default for Opened {
    fn default() -> Self {
        Opened::Arriving { scrolled: Rc::default() }
    }
}

pub fn navigated(s: &mut App, back: bool) {
    if !back && s.route() == Some(&Route::Home) {
        s.ov.home = Opened::default();
    }
}

fn all_heard(s: &App) -> bool {
    listed(s) && s.ov.own() != Own::Looking && s.ov.inbox.inbox.as_ref().is_none_or(|found| !found.pending)
}

fn opened(s: &App, moves: &[Move]) -> Option<String> {
    match (&s.ov.home, moves) {
        (Opened::Settled(id, _), _) => id.clone(),
        (Opened::Arriving { scrolled }, [only @ Move::Decision(_)]) if all_heard(s) && !scrolled.get() => Some(only.id()),
        (Opened::Arriving { .. }, _) => None,
    }
}

fn settles(s: &App, e: El) -> El {
    if crate::shell::swipe::peeking(s) {
        return e;
    }
    e.on_layout_tx(|s: &mut App, _: [f32; 4], tx: &mut Tx| {
        if matches!(s.ov.home, Opened::Arriving { .. }) && all_heard(s) {
            s.ov.home = Opened::Settled(opened(s, &super::moves(s)), None);
        } else {
            tx.live_only();
        }
    })
}

fn watched(s: &App, scroller: El) -> El {
    if let Opened::Settled(_, Some(showing)) = &s.ov.home {
        let scrolled = showing.scrolled.clone();
        return scroller.chain_scroll_offset(move |at| scrolled.set(scrolled.get() || at.source == ScrollSource::Direct));
    }
    let Opened::Arriving { scrolled } = &s.ov.home else { return scroller };
    if crate::shell::swipe::peeking(s) {
        return scroller;
    }
    let scrolled = scrolled.clone();
    scroller.chain_scroll_offset(move |at| scrolled.set(scrolled.get() || at.offset[1] > 1.0)).on_touch(|s: &mut App, _, _| {
        if matches!(s.ov.home, Opened::Arriving { .. }) {
            s.ov.home = Opened::Settled(None, None);
        }
        false
    })
}

fn slot(mark: El, k: &Kit) -> El {
    row().w(marks::tile(k)).shrink_by(0.0).justify_center().child(mark)
}

fn chevron(glyph: &'static rune::Icon, k: &Kit) -> El {
    icon(glyph, k.text_size(14.0)).color(theme::ink3()).shrink_by(0.0)
}

fn pressable(key: String) -> El {
    row().key(key).w_full().min_h(form::target(0.0)).py(space::S8).gap(space::S12).items_center().radius(radius::CONTROL).hover(theme::hover())
}

fn heading(title: &str, key: &str, first: bool, k: &Kit) -> El {
    row().key(key.to_string()).w_full().min_h(form::target(0.0)).pt(if first { 0.0 } else { space::S16 }).gap(space::S8).items_center().child(parts::words(title, TITLE, theme::ink(), k))
}

fn facts(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|p| !p.trim().is_empty()).collect::<Vec<_>>().join(" · ")
}

fn question(key: String, title: String, meta: String, glyph: &'static rune::Icon, k: &Kit) -> El {
    let lines = QUESTION_LINES + parts::title_lines(k) - 2;
    let about = col().grow(1.0).w(1.0).min_w(0.0).gap(space::S2).child(parts::words(title, BODY_STRONG, theme::ink(), k).wrap().max_lines(lines)).child(parts::words(meta, META, theme::ink3(), k).truncate());
    pressable(key).child(slot(marks::glyph(Mark::YourMove, k), k)).child(about).child(chevron(glyph, k))
}

fn decision_row(s: &App, d: &Decision, k: &Kit) -> El {
    let who = feed::derive::on_host(&ui::short_title(&decision_card::who(&s.ov.d, d), 28), &s.ov.d.shown_host(d));
    let meta = facts([who, decision_card::project_name(&s.ov.d, d), s.ov.d.ago(&d.since)]);
    let id = d.id();
    question(format!("home-ask-{id}"), decision_card::title_of(&s.ov.d, d), meta, &icons::CHEVRON_DOWN, k).on_press(move |s: &mut App| s.ov.home = Opened::Settled(Some(id.clone()), None))
}

fn need_row(s: &App, n: &Need, k: &Kit) -> El {
    let title = Some(crate::over::preview(&n.title)).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| n.who.clone());
    let meta = facts([n.wanted(), n.who.trim().to_string(), n.project.clone(), s.ov.d.ago(&n.at)]);
    let target = n.target.clone();
    question(format!("home-need-{}", agenthail_ui::rows::target_id(&n.target)), title, meta, &icons::CHEVRON_RIGHT, k).on_press(move |s: &mut App, tx: &mut Tx| crate::over::open_need(s, &target, tx))
}

fn clear_from([x, _, w, _]: [f32; 4], top: f32) -> f32 {
    if x + w > form::shape().size.0 - form::beside_clock() { form::clock_bottom().max(top) } else { top }
}

fn clear_to(top: f32, tall: f32) -> f32 {
    let shape = form::shape();
    (top + tall).min(shape.size.1 - shape.keyboard)
}

fn reveal_top(tx: &mut Tx) {
    tx.read_layout(LIST, |_: &mut App, view, tx| {
        let Some([_, top, _, tall]) = view else { return };
        let room = beside::room(LIST);
        tx.read_layout(OPEN, move |_: &mut App, card, tx| {
            let Some(card) = card else { return };
            let from = clear_from(card, top + room);
            if card[1] < from || card[1] > clear_to(top, tall) - form::TARGET {
                tx.scroll_key_to(OPEN, from - top + TOP);
            }
        });
    });
}

fn reveal_note(left: u8, tx: &mut Tx) {
    let typed = tx.focused().filter(|_| tx.text_focused()).map(str::to_string);
    show_note(left, typed, tx);
}

fn show_note(left: u8, typed: Option<String>, tx: &mut Tx) {
    if left == 0 {
        return;
    }
    let (view, field) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
    let seen = view.clone();
    tx.read_layout(LIST, move |_: &mut App, rect, _| seen.set(rect));
    if let Some(typed) = typed.clone() {
        let seen = field.clone();
        tx.read_layout(typed, move |_: &mut App, rect, _| seen.set(rect));
    }
    tx.read_layout(OPEN, move |_: &mut App, card, tx| {
        let (Some([_, top, _, tall]), Some([_, y, _, h])) = (view.get(), card) else { return };
        let (end, to) = (h - space::S8, clear_to(top, tall));
        let under_line = top + beside::room(LIST);
        let from = if form::beside_clock() > 0.0 { form::clock_bottom().max(under_line) } else { under_line };
        let crowded = field.get().is_some_and(|field: [f32; 4]| y + end - field[1] + space::S16 > to - from);
        if crowded {
            tx.blur();
        }
        if y + end > to {
            tx.scroll_key_to(OPEN, to - end - top);
        }
        show_note(left - 1, typed.filter(|_| !crowded), tx);
    });
}

/// What's said over the cards of what the lists couldn't be read of.
fn above(s: &App) -> Vec<String> {
    if crate::ui::connect::unreached(s) { Vec::new() } else { super::trouble(s).into_iter().chain(super::said_beside(s)).collect() }
}

fn follows(s: &App, d: &Decision) -> El {
    let now = Showing { decision: d.id(), asked: decision_card::asked(s, d).map(str::to_string), said: crate::over::inbox::note_of(&s.ov.inbox, d), above: above(s), scrolled: Rc::default() };
    let end = el().key(format!("home-showing-{}-{}-{}", now.asked.as_deref().unwrap_or_default(), now.said.as_deref().unwrap_or_default(), now.above.join(" "))).w_full();
    if crate::shell::swipe::peeking(s) {
        return end;
    }
    end.on_mount(move |s: &mut App, tx: &mut Tx| {
        let Opened::Settled(_, showing) = &mut s.ov.home else { return };
        let was = showing.take().filter(|was| was.decision == now.decision);
        // One that says the same as before goes on as it was.
        let same = was.as_ref().filter(|was| was.said == now.said).map(|was| was.scrolled.clone());
        let left = same.as_ref().is_some_and(|scrolled| scrolled.get());
        *showing = Some(Showing { scrolled: same.unwrap_or_default(), ..now.clone() });
        match was {
            Some(was) if was.asked != now.asked => reveal_top(tx),
            Some(was) if now.said.is_some() && (was.said != now.said || was.above != now.above && !left) => reveal_note(SETTLES, tx),
            _ => {}
        }
    })
}

fn move_row(s: &App, m: &Move, open: Option<&str>, k: &Kit, main_kit: &Kit) -> El {
    let is_open = open == Some(m.id().as_str());
    let shown = match m {
        Move::Decision(d) if is_open => col().w_full().child(col().key(OPEN).w_full().child(decision_card::card(s, d, None, k, main_kit))).child(follows(s, d)),
        Move::Decision(d) => decision_row(s, d, k),
        Move::Need(n) => need_row(s, n, k),
    };
    col().key(format!("home-move-{}", m.id())).w_full().shrink_by(0.0).pb(if is_open { space::S16 } else { 0.0 }).child(shown)
}

fn move_heading(s: &App, open: bool, k: &Kit) -> El {
    let count = crate::over::needs_count(s).map(|n| parts::words(n.to_string(), META, theme::you(), k).key("home-move-count"));
    let close = open.then(|| parts::text_button("Close", "home-close".into(), k).min_w(form::TARGET).justify_center().on_press(|s: &mut App| s.ov.home = Opened::Settled(None, None)));
    settles(s, heading("Your move", YOUR_MOVE, true, k).children(count).child(ui::spacer()).children(close))
}

fn loading_row(key: String, wide: f32, k: &Kit) -> El {
    let bar = |part: f32, h: f32| row().w_full().child(el().h(k.text_size(h)).w(1.0).grow(part).radius(radius::PILL).fill(theme::raised())).child(el().w(0.0).grow(1.0 - part));
    let about = col().grow(1.0).w(1.0).min_w(0.0).gap(space::S8).child(bar(wide, space::S16)).child(bar(wide * 0.6, space::S12));
    row().key(key).w_full().min_h(form::target(0.0)).py(space::S8).gap(space::S12).items_center().child(slot(parts::dot(k.text_size(7.0), theme::raised()), k)).child(about).a11y_hidden()
}

fn loading_rows(tag: &'static str, k: &Kit) -> impl Iterator<Item = El> {
    [0.9, 0.7, 0.8].into_iter().enumerate().map(move |(i, wide)| loading_row(format!("{tag}-loading-{i}"), wide, k))
}

fn your_move(s: &App, moves: &[Move], k: &Kit, main_kit: &Kit) -> Vec<El> {
    if looking(s, moves) {
        return std::iter::once(heading("Your move", "home-move-looking", true, k)).chain(loading_rows("home-move", k)).collect();
    }
    let away = crate::ui::connect::unreached(s);
    let said: Vec<El> = if away { Vec::new() } else { problem(s, k).into_iter().chain(notes(s, k)).collect() };
    let said = (!said.is_empty()).then(|| col().key("home-notes").w_full().gap(space::S4).pb(space::S8).children(said));
    if moves.is_empty() {
        let first = match (away, s.ov.own()) {
            (false, Own::Failed) => heading("Your move", "home-move-unread", true, k),
            (away, _) => settles(s, parts::words(if away { "Nothing needed you when last seen." } else { nothing(s) }, BODY, theme::ink2(), k).wrap().py(space::S8).key("home-nothing")),
        };
        return std::iter::once(first).chain(said).collect();
    }
    let open = opened(s, moves).filter(|id| moves.iter().any(|m| m.id() == *id));
    let all = s.ov.open_lanes.contains(MORE_MOVES);
    let shown = |(i, m): &(usize, &Move)| all || *i < SHOWN_MOVES || open.as_deref() == Some(m.id().as_str());
    let shown: Vec<&Move> = moves.iter().enumerate().filter(shown).map(|(_, m)| m).collect();
    let hidden = moves.len() - shown.len();
    let mut out = vec![move_heading(s, open.is_some(), k)];
    out.extend(said);
    out.extend(shown.into_iter().map(|m| move_row(s, m, open.as_deref(), k, main_kit)));
    if all && moves.len() > SHOWN_MOVES || hidden > 0 {
        let label = if all { "Show fewer".to_string() } else { format!("Show {hidden} more") };
        out.push(more_button("home-more-moves", label, MORE_MOVES, k));
    }
    out
}

pub fn running(s: &App) -> Vec<&Session> {
    let needy = feed::derive::needs::needy(&s.ov.needs, None);
    let mut list: Vec<&Session> = s.ov.d.sessions.iter().filter(|x| feed::derive::sessions::counted_working(x, &needy)).collect();
    let began = |x: &Session| x.activity.as_ref().and_then(|a| parse_time(&a.turn_started_at).or_else(|| parse_time(&a.busy_since)));
    list.sort_by_cached_key(|x| (Reverse(began(x)), Reverse(parse_time(&x.registered_at)), x.id.clone()));
    list
}

fn working_row(s: &App, x: &Session, away: bool, k: &Kit) -> El {
    let title = s.ov.d.long_title(x);
    let doing = facts([x.project.as_ref().map(|_| ui::short_title(&x.project_name(), PROJECT_CHARS)).unwrap_or_default(), crate::over::preview(&x.display.detail)]);
    let key = format!("home-chat-{}", x.id);
    let shows = (&title, &doing, away, k.text_size(1.0).to_bits());
    agenthail_ui::rows::memo(key.clone(), shows, || {
        let id = x.id.clone();
        let mark = if away { parts::dot(k.text_size(7.0), theme::ink3()) } else { marks::glyph(Mark::Working, k) };
        let second = if doing.is_empty() { "Working".to_string() } else { doing.clone() };
        let about = col().grow(1.0).w(1.0).min_w(0.0).gap(space::S2).child(parts::words(title.clone(), BODY, theme::ink(), k).truncate()).child(parts::words(second, META, theme::ink3(), k).truncate());
        pressable(key).child(slot(mark, k)).child(about).child(chevron(&icons::CHEVRON_RIGHT, k)).on_press(move |s: &mut App| crate::over::nav::go(s, Route::session(id.clone())))
    })
}

fn working(s: &App, k: &Kit) -> Vec<El> {
    let list = running(s);
    if list.is_empty() || !crate::ui::connect::catalog_shown(s) {
        return Vec::new();
    }
    let away = crate::ui::connect::unreached(s);
    let mut out = vec![heading(if away { "Working when last seen" } else { "Working" }, WORKING, false, k)];
    out.extend(list.iter().take(SHOWN_WORKING).map(|x| working_row(s, x, away, k)));
    if list.len() > SHOWN_WORKING {
        out.push(parts::text_button(&format!("All {} working chats", list.len()), "home-all-working".into(), k).on_press(|s: &mut App| {
            s.ov.list.status = Some("working".into());
            crate::over::nav::go(s, crate::over::sessions::route());
        }));
    }
    out
}

fn sidebar_beside(s: &App) -> bool {
    match (form::shape().fold, form::now()) {
        (Some(_), form) => form != Form::Compact,
        (None, form) => form == Form::Wide && s.ov.sidebar.is_open(),
    }
}

fn news(s: &App, p: &Project) -> Option<(String, String)> {
    let lines = s.ov.d.digest(p, s.ov.d.window(s.ov.looked.get(&p.key).map(String::as_str)));
    let last = lines.into_iter().filter(|l| l.kind != Happened::Waiting).max_by_key(|l| parse_time(&l.at))?;
    Some((format!("{} \u{201c}{}\u{201d}", catchup::verb(&last), ui::short_title(&last.text, 90)), last.at))
}

fn project_row(s: &App, p: &Project, by_news: bool, k: &Kit) -> Option<El> {
    let news = news(s, p);
    if by_news && news.is_none() {
        return None;
    }
    let (said, at) = news.map_or((None, p.last_active.clone()), |(said, at)| (Some(said), at));
    let ago = if at.is_empty() { String::new() } else { s.ov.d.ago(&at) };
    let key = format!("home-project-{}", p.key);
    let shows = (&p.key, &p.name, &said, &ago, by_news, k.text_size(1.0).to_bits());
    Some(agenthail_ui::rows::memo(key.clone(), shows, || {
        let open = p.key.clone();
        let (first, second, end) = if by_news { (said.clone().unwrap_or_default(), Some(facts([p.name.clone(), ago.clone()])), None) } else { (p.name.clone(), said.clone(), Some(ago.clone())) };
        let about = col()
            .grow(1.0)
            .w(1.0)
            .min_w(0.0)
            .gap(space::S2)
            .child(parts::words(first, if by_news { BODY } else { BODY_STRONG }, theme::ink(), k).truncate())
            .children(second.map(|t| parts::words(t, META, theme::ink3(), k).truncate()));
        pressable(key)
            .child(slot(marks::monogram(&p.name, k), k))
            .child(about)
            .children(end.filter(|t| !t.is_empty()).map(|t| parts::words(t, META, theme::ink3(), k).shrink_by(0.0)))
            .child(chevron(&icons::CHEVRON_RIGHT, k))
            .on_press(move |s: &mut App| crate::over::nav::go(s, Route::project(&open)))
    }))
}

fn projects(s: &App, active: &[&Project], quiet: &[&Project], k: &Kit) -> Vec<El> {
    if !listed(s) {
        return std::iter::once(heading("Projects", PROJECTS, false, k)).chain(loading_rows("home-projects", k)).collect();
    }
    if active.is_empty() && quiet.is_empty() {
        return vec![no_projects(k).pt(space::S8)];
    }
    let by_news = sidebar_beside(s);
    let mut rows: Vec<El> = active.iter().filter_map(|p| project_row(s, p, by_news, k)).collect();
    if by_news {
        if !rows.is_empty() {
            rows.insert(0, heading("What happened", PROJECTS, false, k));
        }
        return rows;
    }
    rows.insert(0, heading("Projects", PROJECTS, false, k));
    if !quiet.is_empty() {
        let open = s.ov.open_lanes.contains(QUIET);
        rows.push(
            pressable("home-quiet".into())
                .on_press(|s: &mut App| toggle(s, QUIET))
                .child(slot(icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(theme::ink3()), k))
                .child(parts::words(format!("Quiet projects ({})", quiet.len()), META, theme::ink2(), k)),
        );
        if open {
            rows.extend(quiet.iter().filter_map(|p| project_row(s, p, false, k)));
        }
    }
    rows
}

pub fn title(s: &App, k: &Kit) -> El {
    crate::over::nav::lead(s, k, parts::words("Home", TITLE, theme::ink(), k).truncate().shrink().min_w(0.0).pl(space::S4).key("home-title"))
}

pub fn body(s: &App, k: &Kit, main_kit: &Kit) -> El {
    let moves = super::moves(s);
    let (active, quiet) = super::active(s);
    let bare = listed(s) && s.ov.d.projects.is_empty() && moves.is_empty() && s.ov.own() == Own::Heard && running(s).is_empty();
    let mut rows = if bare { Vec::new() } else { your_move(s, &moves, k, main_kit) };
    let beside_clock = if moves.is_empty() { 3 } else { 2 };
    rows.extend(working(s, k));
    rows.extend(projects(s, &active, &quiet, k));
    let rest = rows.split_off(rows.len().min(beside_clock));
    let list = col().key(ROWS).w_full().child(beside::head(LIST, TOP, col().key("home-first").w_full().children(rows))).children(rest).growth(GrowthSpec::default()).virtualize(ROW);
    let page = col().w_full().max_w(MAX_W + 2.0 * space::S32).px(form::gutter(space::S32)).pt(TOP).pb(space::S32 + form::foot()).child(list);
    let scroller = beside::scrolls_rows(LIST, Some(crate::shell::keep::Rows::Page(ROWS)), col().w_full().h_full().items_center().scroll(ScrollSpec { stick_bottom: false }), 0.0);
    watched(s, scroller).child(page)
}
