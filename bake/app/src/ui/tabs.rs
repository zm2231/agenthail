use feed::derive::needs::Target;
use feed::tabs::{self, Tabs};
use rune::{El, Tx, row, text};
use rune_kit::shell::{TabItem, TabItemStatus, TabOrientation, TabStrip};
use rune_kit::{Kit, Menu, MenuItem};

use super::window::{self, MAIN};
use crate::theme::{META, ink, ink2};
use crate::over::rows::Part;
use crate::{App, Screen};

pub const REOPEN_SECS: f64 = 6.0;
pub const ARCHIVED_SECS: f64 = 10.0;

#[derive(Clone)]
pub struct Archived {
    pub id: String,
    pub title: String,
    pub until: f64,
    pub unarchiving: bool,
    pub failed: bool,
    pub unsure: bool,
}

pub struct State {
    pub tabs: Tabs,
    pub capacity: usize,
    start: f32,
    end: f32,
    right: f32,
    framed: (f32, f32),
    owed: bool,
    pub closed: Option<(String, String, f64)>,
    closed_titles: Vec<(String, String)>,
    displaced: Vec<tabs::Displaced>,
    making_room: bool,
    started: Vec<String>,
    moving: Vec<(String, String, bool)>,
    pub archived: Option<Archived>,
    pub menu: Option<(String, rune::PointerPress)>,
    restoring: bool,
    unlisted: bool,
    last_on: Option<bool>,
}

impl Default for State {
    fn default() -> State {
        State { tabs: Tabs::default(), capacity: usize::MAX, start: 0.0, end: 0.0, right: 0.0, framed: (0.0, 0.0), owed: false, closed: None, closed_titles: Vec::new(), displaced: Vec::new(), making_room: false, started: Vec::new(), moving: Vec::new(), archived: None, menu: None, restoring: false, unlisted: false, last_on: None }
    }
}

pub fn on() -> bool {
    crate::look::tabs().on
}

fn in_main(s: &App) -> bool {
    s.windows.current() == MAIN
}

fn on_tab_screen(s: &App) -> bool {
    matches!(s.screen, Screen::Session | Screen::NewSession)
}

fn showing(s: &App, id: &str) -> bool {
    match s.screen {
        Screen::Session => s.selected.as_deref() == Some(id),
        Screen::NewSession => id == tabs::NEW_SESSION,
        _ => false,
    }
}

fn title(s: &App, id: &str, label: &str) -> String {
    match crate::session(s, id) {
        Some(x) => tabs::title(x.alias.as_deref(), Some(&x.name), id, label),
        None => s.tabs.tabs.tabs().iter().find(|t| t.id == id).map(|t| tabs::title(t.alias.as_deref(), t.name.as_deref(), id, label)).unwrap_or_else(|| tabs::title(None, None, id, label)),
    }
}

fn needs_you(s: &App, id: &str) -> bool {
    s.ov.needs.iter().any(|n| n.target == Target::Session(id.to_string()))
}

fn holds(s: &App, id: &str) -> bool {
    if id == tabs::NEW_SESSION {
        return s.new_session.as_ref().is_some_and(|x| !x.untouched());
    }
    s.tabs.started.iter().any(|x| x == id) || !s.drafts.get(id).trim().is_empty() || needs_you(s, id) || crate::session(s, id).is_some_and(|x| x.pinned())
}

fn name(s: &mut App, id: &str) {
    let (alias, name) = match crate::session(s, id) {
        Some(x) => (x.alias.clone(), Some(x.name.clone())),
        None => return,
    };
    s.tabs.tabs.name(id, alias.as_deref(), name.as_deref());
}

pub fn shown(s: &mut App, id: &str) {
    if !in_main(s) {
        return;
    }
    if !on() {
        if id != tabs::NEW_SESSION && !holds(s, tabs::NEW_SESSION) {
            s.new_session = None;
        }
        return;
    }
    leave_new_session(s, id);
    let added = !s.tabs.tabs.contains(id);
    s.tabs.tabs.open(id);
    s.tabs.displaced.retain(|d| d.tab.id != id);
    name(s, id);
    if added {
        s.tabs.making_room = id == tabs::NEW_SESSION;
        s.tabs.owed |= s.tabs.capacity == usize::MAX;
        fit(s);
    }
}

pub fn add(s: &mut App, id: &str) {
    if !in_main(s) || !on() || s.tabs.tabs.contains(id) {
        return;
    }
    s.tabs.tabs.add_behind(id);
    s.tabs.displaced.retain(|d| d.tab.id != id);
    s.tabs.started.push(id.to_string());
    name(s, id);
    s.tabs.owed |= s.tabs.capacity == usize::MAX;
    fit(s);
}

fn fit(s: &mut App) {
    let capacity = s.tabs.capacity;
    let named: Vec<(String, String)> = s.tabs.tabs.tabs().iter().map(|t| (t.id.clone(), title(s, &t.id, "alias"))).collect();
    let before = s.tabs.tabs.clone();
    let mut tabs = std::mem::take(&mut s.tabs.tabs);
    let shut = tabs.fit(capacity, |id| holds(s, id));
    s.tabs.tabs = tabs;
    if s.tabs.making_room && capacity != usize::MAX {
        s.tabs.making_room = false;
        if s.tabs.tabs.contains(tabs::NEW_SESSION) {
            s.tabs.displaced = before.displaced(&shut, tabs::NEW_SESSION);
        }
    }
    forget_new_session(s);
    if shut.is_empty() {
        return;
    }
    let mut titles: Vec<(String, String)> = shut.iter().rev().filter_map(|id| named.iter().find(|(n, _)| n == id).cloned()).collect();
    if s.tabs.closed.is_some() {
        titles.extend(s.tabs.closed_titles.iter().cloned());
    }
    s.tabs.closed_titles = titles;
    note_closed(s, s.clock + REOPEN_SECS);
}

fn note_closed(s: &mut App, until: f64) {
    let Some((last, _)) = s.tabs.closed_titles.first() else {
        s.tabs.closed = None;
        return;
    };
    let titles: Vec<String> = s.tabs.closed_titles.iter().map(|(_, t)| t.clone()).collect();
    s.tabs.closed = Some((last.clone(), closed_words(&titles), until));
}

fn closed_words(titles: &[String]) -> String {
    match titles {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

pub fn unmeasured(s: &mut App) {
    (s.tabs.capacity, s.tabs.start, s.tabs.end, s.tabs.right) = (usize::MAX, 0.0, 0.0, 0.0);
}

pub fn trailing_at(s: &mut App, r: [f32; 4]) {
    (s.tabs.end, s.tabs.right) = (r[0], r[0] + r[2]);
    refit(s);
}

fn refit(s: &mut App) {
    let (start, end) = (s.tabs.start, s.tabs.end);
    if start <= 0.0 || end <= 0.0 {
        return;
    }
    let frame = (start, s.tabs.right);
    let moved = frame != s.tabs.framed;
    s.tabs.framed = frame;
    s.tabs.capacity = tabs::capacity(end - start - BAR_GAP);
    if std::mem::take(&mut s.tabs.owed) | moved {
        fit(s);
    }
}

fn leave_new_session(s: &mut App, next: &str) {
    if next != tabs::NEW_SESSION && s.tabs.tabs.active() == Some(tabs::NEW_SESSION) && !holds(s, tabs::NEW_SESSION) {
        s.tabs.tabs.close(tabs::NEW_SESSION);
        forget_new_session(s);
    }
}

fn show(s: &mut App, id: &str) {
    if id == tabs::NEW_SESSION {
        super::new_session::show(s);
    } else {
        crate::over::open_session(s, id);
    }
}

pub fn activate(s: &mut App, id: &str) {
    leave_new_session(s, id);
    s.tabs.tabs.activate(id);
    show(s, id);
}

fn show_active(s: &mut App) {
    match s.tabs.tabs.active().map(str::to_string) {
        Some(id) => show(s, &id),
        None => crate::over::go(s, Screen::Now),
    }
}

fn forget_new_session(s: &mut App) {
    if s.tabs.tabs.contains(tabs::NEW_SESSION) {
        return;
    }
    s.new_session = None;
    s.tabs.making_room = false;
    let all: Vec<tabs::Displaced> = std::mem::take(&mut s.tabs.displaced).into_iter().filter(|d| !s.tabs.tabs.contains(&d.tab.id)).collect();
    if all.is_empty() {
        return;
    }
    let room = s.tabs.capacity.saturating_sub(s.tabs.tabs.tabs().len());
    let (left, back) = all.split_at(all.len().saturating_sub(room));
    s.tabs.tabs.restore(back);
    s.tabs.closed_titles.retain(|(id, _)| !all.iter().any(|d| d.tab.id == *id));
    if !left.is_empty() {
        let named = left.iter().rev().map(|d| {
            let t = match crate::session(s, &d.tab.id) {
                Some(x) => tabs::title(x.alias.as_deref(), Some(&x.name), &d.tab.id, "alias"),
                None => tabs::title(d.tab.alias.as_deref(), d.tab.name.as_deref(), &d.tab.id, "alias"),
            };
            (d.tab.id.clone(), t)
        });
        let mut titles: Vec<(String, String)> = named.collect();
        titles.append(&mut s.tabs.closed_titles);
        s.tabs.closed_titles = titles;
        note_closed(s, s.clock + REOPEN_SECS);
    } else if let Some(until) = s.tabs.closed.as_ref().map(|(_, _, until)| *until) {
        note_closed(s, until);
    }
}

pub fn close(s: &mut App, id: &str) {
    if id == tabs::NEW_SESSION && super::new_session::keep_started(s) {
        return;
    }
    let showing = showing(s, id);
    let from = super::new_session::opened_from(s).filter(|_| id == tabs::NEW_SESSION && showing);
    s.tabs.tabs.close(id);
    forget_new_session(s);
    match from {
        Some(page) => crate::over::go(s, page),
        None if showing => show_active(s),
        None => {}
    }
}

pub fn close_others(s: &mut App, id: &str) {
    s.tabs.displaced.clear();
    s.tabs.tabs.close_others(id);
    forget_new_session(s);
    if on_tab_screen(s) && !showing(s, id) {
        show_active(s);
    }
}

pub fn replace(s: &mut App, old: &str, new: &str) {
    if in_main(s) && on() && s.tabs.tabs.contains(old) {
        s.tabs.displaced.clear();
        s.tabs.tabs.replace(old, new);
        s.tabs.started.push(new.to_string());
        name(s, new);
    }
}

pub fn step(s: &mut App, offset: isize) {
    if !in_main(s) {
        return;
    }
    if let Some(next) = s.tabs.tabs.neighbour(offset).map(str::to_string) {
        activate(s, &next);
    }
}

pub fn reopen(s: &mut App) {
    if let Some((id, _, _)) = s.tabs.closed.take() {
        show(s, &id);
    }
}

pub fn to_window(s: &mut App, id: &str) {
    close(s, id);
    window::show(s, id);
}

pub fn active_tab(s: &App) -> Option<&str> {
    (in_main(s) && on() && on_tab_screen(s)).then(|| s.tabs.tabs.active()).flatten()
}

pub fn rekeyed(s: &mut App, old: &str, new: &str) {
    if !s.sessions.iter().any(|x| x.id == new) && !s.tabs.moving.iter().any(|(o, n, _)| o == old && n == new) {
        s.tabs.moving.push((old.to_string(), new.to_string(), false));
    }
}

pub fn listed_moves(s: &mut App, rekeyed: &std::collections::HashMap<String, String>) {
    for (old, new, known) in &mut s.tabs.moving {
        *known = feed::composer::current(rekeyed, old) == new.as_str();
    }
}

pub fn settles(s: &App) -> bool {
    s.tabs.moving.iter().any(|(_, _, known)| *known)
}

pub fn reconcile(s: &mut App, settled: bool) {
    if s.tabs.unlisted {
        return;
    }
    let rekeyed = s.rekeyed.clone();
    let mut moving = std::mem::take(&mut s.tabs.moving);
    let listed = |id: &str| s.sessions.iter().any(|x| x.id == id);
    moving.retain(|(old, new, known)| !(settled && *known && !listed(old)) && !listed(new));
    s.tabs.moving = moving.clone();
    let moving = |id: &str| moving.iter().any(|(_, x, _)| x == id);
    let showing = (in_main(s) && s.screen == Screen::Session).then(|| s.selected.clone()).flatten();
    let now = |id: &String| feed::composer::current(&rekeyed, id).to_string();
    let mut started: Vec<String> = std::mem::take(&mut s.tabs.started).iter().map(now).collect();
    started.retain(|id| crate::session(s, id).is_none() && s.tabs.tabs.tabs().iter().any(|t| now(&t.id) == *id));
    s.tabs.started = started;
    if let Some(a) = s.tabs.archived.as_mut() {
        a.id = now(&a.id);
    }
    let mut displaced = std::mem::take(&mut s.tabs.displaced);
    for d in &mut displaced {
        d.tab.id = now(&d.tab.id);
        d.after = d.after.iter().map(now).collect();
        d.used_before = d.used_before.iter().map(now).collect();
        d.used_after = d.used_after.as_ref().map(|after| after.iter().map(now).collect());
    }
    displaced.retain(|d| moving(&d.tab.id) || crate::session(s, &d.tab.id).is_some_and(|x| !x.archived));
    s.tabs.displaced = displaced;
    let gone = |id: &str| {
        let id = feed::composer::current(&rekeyed, id);
        !moving(id) && crate::session(s, id).is_none_or(|x| x.archived)
    };
    let left: Vec<(String, String)> = s.tabs.closed_titles.iter().filter(|(id, _)| !gone(id)).map(|(id, t)| (now(id), t.clone())).collect();
    if left != s.tabs.closed_titles {
        s.tabs.closed_titles = left;
        if let Some(until) = s.tabs.closed.as_ref().map(|(_, _, until)| *until) {
            note_closed(s, until);
        }
    }
    let mut tabs = std::mem::take(&mut s.tabs.tabs);
    let dropped = tabs.reconcile(|id| feed::composer::current(&rekeyed, id).to_string(), |id| {
        id == tabs::NEW_SESSION || showing.as_deref() == Some(id) || moving(id) || s.tabs.started.iter().any(|x| x == id) || crate::session(s, id).is_some_and(|x| !x.archived)
    });
    s.tabs.tabs = tabs;
    let ids: Vec<String> = s.tabs.tabs.tabs().iter().map(|t| t.id.clone()).collect();
    for id in ids {
        name(s, &id);
    }
    let dropped: Vec<String> = dropped.iter().map(|id| feed::composer::current(&rekeyed, id).to_string()).collect();
    if let Some(id) = dropped.iter().find(|id| crate::session(s, id).is_some_and(|x| x.archived)) {
        let t = title(s, id, "alias");
        s.tabs.archived = Some(Archived { id: id.clone(), title: t, until: s.clock + ARCHIVED_SECS, unarchiving: false, failed: false, unsure: false });
    }
    if s.screen == Screen::Session && s.selected.as_ref().is_some_and(|sel| dropped.contains(sel)) {
        show_active(s);
    }
}

pub fn unarchive(s: &mut App) {
    let Some(id) = s.tabs.archived.as_ref().filter(|a| !a.unarchiving).map(|a| a.id.clone()) else { return };
    if crate::ui::session_menu::changing(s, &id) {
        return;
    }
    let Some(a) = s.tabs.archived.as_mut() else { return };
    (a.unarchiving, a.failed, a.unsure) = (true, false, false);
    crate::ui::session_menu::run(s, &id, feed::menu::Act::Reopen);
    if !crate::ui::session_menu::changing(s, &id) {
        reopened(s, &id, Err(false));
    }
}

pub fn reopened(s: &mut App, id: &str, result: Result<(), bool>) {
    let now = feed::composer::current(&s.rekeyed, id).to_string();
    let Some(a) = s.tabs.archived.as_mut().filter(|a| feed::composer::current(&s.rekeyed, &a.id) == now) else { return };
    match result {
        Ok(()) => {
            s.tabs.archived = None;
            crate::over::open_session(s, &now);
        }
        Err(unsure) => (a.unarchiving, a.failed, a.unsure) = (false, true, unsure),
    }
}

fn reopens(s: &App, a: &Archived) -> bool {
    crate::ui::gone::shown(s, &a.id).is_none_or(|x| x.capabilities.lifecycle.resume)
}

pub fn expire(s: &mut App) -> bool {
    let clock = s.clock;
    let before = (s.tabs.closed.is_some(), s.tabs.archived.clone().map(|a| (a.unarchiving, a.failed, a.unsure)));
    if let Some(a) = s.tabs.archived.clone().filter(|a| (a.unarchiving || a.failed) && !crate::ui::session_menu::changing(s, &a.id))
        && crate::session(s, &a.id).is_some_and(|x| !x.archived && (x.open || !a.failed))
    {
        s.tabs.archived = None;
        crate::over::open_session(s, &a.id);
    }
    if s.tabs.closed.take_if(|(_, _, until)| crate::wake::due_clock(*until, clock)).is_some() {
        s.tabs.closed_titles.clear();
    }
    s.tabs.archived.take_if(|a| !a.unarchiving && !a.failed && crate::wake::due_clock(a.until, clock));
    before != (s.tabs.closed.is_some(), s.tabs.archived.clone().map(|a| (a.unarchiving, a.failed, a.unsure)))
}

pub fn strip(s: &App, k: &Kit, sizes: bool) -> Option<El> {
    strip_part(s, k, sizes).map(|p| p.el())
}

#[derive(Hash)]
struct Shown {
    id: String,
    title: String,
    project: String,
    status: u8,
    marked: bool,
}

pub fn strip_part<'a>(s: &'a App, k: &'a Kit, sizes: bool) -> Option<Part<'a>> {
    if !in_main(s) || !on() {
        return None;
    }
    let closed = s.tabs.closed.as_ref().map(|(_, t, _)| t.clone());
    let archived = s.tabs.archived.as_ref().map(|a| (a.title.clone(), a.failed, a.unsure, a.unarchiving, reopens(s, a)));
    if s.tabs.tabs.tabs().is_empty() {
        if closed.is_none() && archived.is_none() {
            return None;
        }
        return Some(Part::row("tab-notices", crate::over::rows::hash(&(&closed, &archived)), move || row().shrink().min_w(0.0).children(notice(s, k))));
    }
    let label = crate::look::tabs().label;
    let shown: Vec<Shown> = s
        .tabs
        .tabs
        .tabs()
        .iter()
        .map(|t| Shown {
            id: t.id.clone(),
            title: title(s, &t.id, &label),
            project: crate::session(s, &t.id).map(|x| x.project_name()).unwrap_or_default(),
            status: if needs_you(s, &t.id) {
                2
            } else if s.ov.d.session(&t.id).is_some_and(feed::derive::sessions::busy) {
                1
            } else {
                0
            },
            marked: s.tabs.menu.as_ref().is_some_and(|(m, _)| *m == t.id),
        })
        .collect();
    let active = s.tabs.tabs.active().filter(|_| on_tab_screen(s)).map(str::to_string);
    let v = crate::over::rows::hash(&(sizes, &shown, &active, &closed, &archived));
    Some(Part::row("tab-strip", v, move || {
        let items = shown.into_iter().map(|t| {
            let status = match t.status {
                2 => Some(TabItemStatus::Attention),
                1 => Some(TabItemStatus::Busy),
                _ => None,
            };
            let id = t.id.clone();
            let item = TabItem::new(t.id, t.title);
            let item = if id == tabs::NEW_SESSION { item.icon(&crate::icons::PENCIL) } else { item.avatar(crate::over::ui::avatar(&t.project, k)) };
            item
                .status(status)
                .marked(t.marked)
                .decorate(move |el, _| el.on_secondary_press(move |s: &mut App, at, _: &mut Tx| s.tabs.menu = Some((id.clone(), at))))
        });
        let strip = TabStrip::<App>::new("session-tabs", TabOrientation::Horizontal)
            .tabs(items)
            .active(active.as_deref())
            .label("Sessions")
            .busy_indicator(|k| crate::marks::glyph(crate::marks::Mark::Working, k))
            .on_select(|s: &mut App, id, _| activate(s, id))
            .on_close(|s: &mut App, id, _| close(s, id))
            .build(k)
            .grow(1.0)
            .min_w(0.0);
        let strip = if sizes {
            strip.on_layout(|s: &mut App, r: [f32; 4]| {
                s.tabs.start = r[0];
                refit(s);
            })
        } else {
            strip
        };
        let mut bar = row().w_full().items_center().gap(BAR_GAP).child(strip);
        if let Some(n) = notice(s, k) {
            bar = bar.child(n);
        }
        bar
    }))
}

const BAR_GAP: f32 = 8.0;
const NOTICE_PAD: f32 = 8.0;
const NOTICE_GAP: f32 = 4.0;

#[derive(Clone, Copy, PartialEq)]
enum Notice {
    Archived,
    Closed,
}

fn notices(s: &App) -> Vec<Notice> {
    let mut out = Vec::new();
    if s.tabs.archived.is_some() {
        out.push(Notice::Archived);
    }
    if s.tabs.closed.is_some() {
        out.push(Notice::Closed);
    }
    out
}

fn notice_words(s: &App, n: Notice) -> Option<(String, &'static str)> {
    if n == Notice::Closed {
        let (_, t, _) = s.tabs.closed.as_ref()?;
        return Some((format!("Closed {t} ·"), "Reopen"));
    }
    let a = s.tabs.archived.as_ref()?;
    Some(match (a.failed, a.unarchiving) {
        (true, _) if a.unsure => (format!("{} may not have reopened ·", a.title), "Try Again"),
        (true, _) => (format!("{} didn't reopen ·", a.title), "Try Again"),
        (false, true) => (format!("Reopening {}…", a.title), ""),
        (false, false) => (format!("{} was archived ·", a.title), if reopens(s, a) { "Reopen" } else { "Unarchive" }),
    })
}

pub fn notice_room(s: &App, k: &Kit) -> f32 {
    let width = |t: &str| rune::text::advance(t, k.text(META));
    let shown = notices(s);
    let words: f32 = shown
        .iter()
        .filter_map(|n| notice_words(s, *n))
        .map(|(said, action)| 2.0 * NOTICE_PAD + width(&said) + if action.is_empty() { 0.0 } else { NOTICE_GAP + width(action) })
        .sum();
    if shown.is_empty() {
        return 0.0;
    }
    let beside = if s.tabs.tabs.tabs().is_empty() { 0.0 } else { BAR_GAP };
    beside + words + BAR_GAP * (shown.len() - 1) as f32
}

fn notice(s: &App, k: &Kit) -> Option<El> {
    let shown: Vec<El> = notices(s).into_iter().filter_map(|n| one_notice(s, n, k)).collect();
    match shown.len() {
        0 => None,
        1 => shown.into_iter().next(),
        _ => Some(row().shrink().min_w(0.0).gap(BAR_GAP).items_center().children(shown)),
    }
}

fn one_notice(s: &App, which: Notice, k: &Kit) -> Option<El> {
    let (said, action) = notice_words(s, which)?;
    let keeps = if action.is_empty() { 0.0 } else { 2.0 * NOTICE_PAD + NOTICE_GAP + rune::text::advance(action, k.text(META)) };
    let n = row()
        .key(if which == Notice::Closed { "tab-reopen" } else { "tab-archived" })
        .shrink()
        .min_w(keeps)
        .gap(NOTICE_GAP)
        .px(NOTICE_PAD)
        .py(3.0)
        .radius(10.0)
        .fill(k.c.surface_raised)
        .child(text(said).font(k.text(META)).color(ink2()).truncate().shrink().min_w(0.0));
    if which == Notice::Closed {
        let names = s.tabs.closed.as_ref().map(|(_, names, _)| names.as_str()).unwrap_or_default();
        let why = if s.tabs.closed_titles.len() > 1 {
            format!("Closed {names}. Agenthail closed the least recently used tabs to make room")
        } else {
            format!("Closed {names}. Agenthail closed the least recently used tab to make room")
        };
        return Some(n.child(text(action.to_string()).font(k.text(META)).color(ink())).help(why).on_press(|s: &mut App| reopen(s)));
    }
    if action.is_empty() {
        return Some(n);
    }
    Some(n.child(text(action.to_string()).font(k.text(META)).color(ink())).on_press(|s: &mut App| {
        if let Some(a) = s.tabs.archived.as_mut() {
            a.unarchiving = false;
        }
        unarchive(s);
    }))
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some((id, at)) = s.tabs.menu.clone().filter(|_| in_main(s)) else { return };
    let many = s.tabs.tabs.tabs().len() > 1;
    let composing = id == tabs::NEW_SESSION;
    let (a, b, c) = (id.clone(), id.clone(), id);
    let menu = Menu::new("tab-menu")
        .open(true)
        .at(at.x, at.y)
        .min_width(200.0)
        .on_close(|s: &mut App| s.tabs.menu = None)
        .item(MenuItem::new("Open in New Window").disabled(composing).on_select(move |s: &mut App| {
            s.tabs.menu = None;
            to_window(s, &a);
        }))
        .separator()
        .item(MenuItem::new("Close Tab").on_select(move |s: &mut App| {
            s.tabs.menu = None;
            close(s, &b);
        }))
        .item(MenuItem::new("Close Other Tabs").disabled(!many).on_select(move |s: &mut App| {
            s.tabs.menu = None;
            close_others(s, &c);
        }));
    let _ = menu.build(k, layer);
}

pub fn saved(s: &App) -> serde_json::Value {
    let mut tabs = s.tabs.tabs.clone();
    tabs.close(tabs::NEW_SESSION);
    tabs.restore(&s.tabs.displaced);
    let mut saved = tabs.to_json();
    if let Some(on) = crate::look::tabs_setting().map(|t| t.on).or(s.tabs.last_on) {
        saved["on"] = serde_json::Value::Bool(on);
    }
    saved
}

pub fn load(s: &mut App, v: &serde_json::Value) {
    if let Some(tabs) = Tabs::from_json(v) {
        s.tabs.tabs = tabs;
    }
    s.tabs.last_on = v["on"].as_bool();
}

pub fn setting(s: &App, known: Option<tabs::Setting>) -> Option<tabs::Setting> {
    known.or_else(|| s.tabs.last_on.filter(|_| s.ov.live.kept()).map(|on| tabs::Setting { on, ..tabs::Setting::default() }))
}

pub fn show_restored(s: &mut App) {
    s.tabs.restoring = s.tabs.tabs.active().is_some_and(|id| id != tabs::NEW_SESSION);
    s.tabs.unlisted = !s.tabs.tabs.tabs().is_empty();
}

pub fn listed(s: &mut App) {
    s.tabs.unlisted = false;
}

pub fn settle_restore(s: &mut App, setting: Option<tabs::Setting>) -> bool {
    if s.screen != Screen::Now {
        s.tabs.restoring = false;
    }
    let shown = !s.tabs.unlisted || s.tabs.tabs.active().is_some_and(|id| s.sessions.iter().any(|x| x.id == id));
    let Some(setting) = setting.filter(|_| s.tabs.restoring && shown) else { return false };
    s.tabs.restoring = false;
    let Some(id) = s.tabs.tabs.active().filter(|_| setting.on && in_main(s)).map(str::to_string) else { return false };
    let looked = (s.ov.looked_now.clone(), s.ov.looked.clone());
    show(s, &id);
    (s.ov.looked_now, s.ov.looked) = looked;
    true
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
