use std::collections::HashMap;

use agenthail_ui::nav::{Event, Link, Nav, ProjectView, Route, State as Tab, TabId, Want};
use agenthail_ui::rows::Part;
use agenthail_ui::theme::{META, ink, ink2};
use feed::derive::needs::Target;
use rune::{El, Tx, row, text};
use rune_kit::shell::{TabItem, TabItemStatus, TabOrientation, TabStrip};
use rune_kit::{Kit, Menu, MenuItem};
use rune_theme_opencode::icons;
use serde_json::{Value, json};

use super::window::{self, MAIN};
use crate::App;

pub const REOPEN_SECS: f64 = 6.0;
const SCHEME: &str = "agenthail";

#[derive(Default)]
pub struct State {
    pub capacity: Option<usize>,
    used: Vec<TabId>,
    pub closed: Option<(Route, String, f64)>,
    closed_titles: Vec<(Route, String)>,
    pub menu: Option<(TabId, rune::PointerPress)>,
    names: HashMap<String, (Option<String>, Option<String>)>,
    last_on: Option<bool>,
}

pub fn on() -> bool {
    crate::look::tabs().on
}

fn in_main(s: &App) -> bool {
    s.windows.current() == MAIN
}

pub fn strip_on(s: &App) -> bool {
    on() && in_main(s)
}

pub fn shown(s: &App) -> bool {
    strip_on(s) && (s.nav.tabs().len() > 1 || s.tabs.closed.is_some())
}

pub fn seen(s: &mut App) {
    let id = s.nav.ids()[s.nav.active()];
    let live: Vec<TabId> = s.nav.ids().to_vec();
    s.tabs.used.retain(|u| *u != id && live.contains(u));
    s.tabs.used.push(id);
    if s.tabs.menu.as_ref().is_some_and(|(m, _)| !live.contains(m)) {
        s.tabs.menu = None;
    }
}

pub fn rekeyed(s: &mut App, from: &str, to: &str) {
    let moved = Route::session(from);
    for (route, _) in s.tabs.closed.iter_mut().map(|(r, t, _)| (r, t)).chain(s.tabs.closed_titles.iter_mut().map(|(r, t)| (r, t))) {
        if *route == moved {
            *route = Route::session(to);
        }
    }
}

pub fn opened(s: &mut App) {
    fit(s);
}

fn needs_you(s: &App, id: &str) -> bool {
    s.ov.needs.iter().any(|n| n.target == Target::Session(id.to_string()))
}

fn holds(s: &App, tab: &Tab) -> bool {
    match shown_route(tab) {
        Some(Route::NewSession { .. }) => s.new_session.as_ref().is_some_and(|x| !x.untouched()),
        Some(Route::Session { id }) => !s.drafts.get(id).trim().is_empty() || needs_you(s, id) || crate::session(s, id).is_some_and(|x| x.pinned()),
        Some(_) => false,
        None => true,
    }
}

fn shown_route(tab: &Tab) -> Option<&Route> {
    match tab {
        Tab::Showing { route, .. } | Tab::Gone { route, .. } => Some(route),
        Tab::Resolving { .. } => None,
    }
}

fn saved_route(tab: &Tab) -> Route {
    match tab {
        Tab::Showing { route, .. } | Tab::Gone { route, .. } => route.clone(),
        Tab::Resolving { want, .. } => want.route(),
    }
}

fn fit(s: &mut App) {
    let Some(capacity) = s.tabs.capacity.filter(|_| strip_on(s)) else { return };
    let mut shut: Vec<(Route, String)> = Vec::new();
    while s.nav.tabs().len() > capacity.max(1) {
        let ids = s.nav.ids().to_vec();
        let active = ids[s.nav.active()];
        let previous = s.tabs.used.iter().rev().find(|u| **u != active).copied();
        let unused = ids.iter().copied().filter(|id| !s.tabs.used.contains(id));
        let order: Vec<TabId> = unused.chain(s.tabs.used.iter().copied().filter(|u| ids.contains(u))).collect();
        let Some(oldest) = order.into_iter().find(|id| *id != active && Some(*id) != previous && s.nav.index_of(*id).is_some_and(|i| !holds(s, &s.nav.tabs()[i]))) else { break };
        let Some(i) = s.nav.index_of(oldest) else { break };
        let route = saved_route(&s.nav.tabs()[i]);
        shut.push((route.clone(), route_title(s, &route)));
        crate::over::nav::send(s, Event::CloseTab(i));
    }
    if shut.is_empty() {
        return;
    }
    shut.reverse();
    if s.tabs.closed.is_some() {
        shut.extend(s.tabs.closed_titles.drain(..));
    }
    s.tabs.closed_titles = shut;
    note_closed(s, s.clock + REOPEN_SECS);
}

fn note_closed(s: &mut App, until: f64) {
    let Some((last, _)) = s.tabs.closed_titles.first().cloned() else {
        s.tabs.closed = None;
        return;
    };
    let titles: Vec<String> = s.tabs.closed_titles.iter().map(|(_, t)| t.clone()).collect();
    s.tabs.closed = Some((last, closed_words(&titles), until));
}

fn closed_words(titles: &[String]) -> String {
    match titles {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn measured(s: &mut App, width: f32) {
    let capacity = Some(feed::tabs::capacity(width));
    if s.tabs.capacity != capacity {
        s.tabs.capacity = capacity;
        fit(s);
    }
}

fn session_title(s: &App, id: &str, label: &str) -> String {
    match crate::session(s, id) {
        Some(x) => feed::tabs::title(x.alias.as_deref(), Some(&x.name), id, label),
        None => {
            let (alias, name) = s.tabs.names.get(id).cloned().unwrap_or_default();
            feed::tabs::title(alias.as_deref(), name.as_deref(), id, label)
        }
    }
}

fn project_name(s: &App, key: &str) -> String {
    s.ov.d.project(key).map(|p| p.name.clone()).unwrap_or_else(|| key.rsplit('/').next().unwrap_or(key).to_string())
}

pub fn route_title(s: &App, route: &Route) -> String {
    let label = crate::look::tabs().label;
    match route {
        Route::Home => "Home".into(),
        Route::Project { key, view } => {
            let name = project_name(s, key);
            match view {
                ProjectView::Overview => name,
                ProjectView::Decisions => format!("{name} · Decisions"),
                ProjectView::Work => format!("{name} · Work"),
                ProjectView::Page(slot) => format!("{name} · {}", crate::over::extensions::label(s, &crate::over::nav::entry_of(slot))),
            }
        }
        Route::Session { id } => session_title(s, id, &label),
        Route::Work { key } => s.ov.d.work.get(key).map(|w| crate::over::ui::short_title(&crate::over::plain(&w.text), 40)).unwrap_or_else(|| key.id.clone()),
        Route::Sessions { .. } => "Chats".into(),
        Route::Apps => "Apps".into(),
        Route::Page { slot } => crate::over::extensions::label(s, &crate::over::nav::entry_of(slot)),
        Route::NewSession { .. } => "New Chat".into(),
    }
}

fn tab_title(s: &App, tab: &Tab) -> String {
    match tab {
        Tab::Resolving { want: Want::Session { reference, .. }, .. } => format!("Opening {reference}…"),
        Tab::Resolving { .. } => "Opening…".into(),
        Tab::Showing { route, .. } | Tab::Gone { route, .. } => route_title(s, route),
    }
}

#[derive(Hash)]
struct Shown {
    id: TabId,
    title: String,
    look: Look,
    status: u8,
    marked: bool,
}

#[derive(Hash)]
enum Look {
    Kind(String),
    Avatar(String),
    Icon(u8),
}

fn look(s: &App, tab: &Tab) -> Look {
    match shown_route(tab) {
        Some(route) if route.page().is_some() => Look::Icon(3),
        Some(Route::Session { id }) => Look::Kind(crate::session(s, id).map(|x| x.surface.clone()).unwrap_or_default()),
        Some(Route::Project { key, .. }) => Look::Avatar(project_name(s, key)),
        Some(Route::NewSession { .. }) => Look::Icon(1),
        Some(Route::Sessions { .. }) => Look::Icon(2),
        Some(Route::Apps | Route::Page { .. }) => Look::Icon(3),
        Some(Route::Work { .. }) => Look::Icon(4),
        Some(Route::Home) | None => Look::Icon(0),
    }
}

fn status(s: &App, tab: &Tab) -> u8 {
    match shown_route(tab) {
        Some(Route::Session { id }) if needs_you(s, id) => 2,
        Some(Route::Session { id }) if s.ov.d.session(id).is_some_and(feed::derive::sessions::busy) => 1,
        _ => 0,
    }
}

fn key(id: TabId) -> String {
    format!("tab-{id}")
}

fn id_of(key: &str) -> Option<TabId> {
    key.strip_prefix("tab-")?.parse().ok()
}

pub fn strip(s: &App, k: &Kit) -> Option<El> {
    strip_part(s, k).map(|p| p.el())
}

pub fn strip_part<'a>(s: &'a App, k: &'a Kit) -> Option<Part<'a>> {
    if !shown(s) {
        return None;
    }
    let closed = s.tabs.closed.as_ref().map(|(_, t, _)| t.clone());
    let tabs: Vec<Shown> = s
        .nav
        .tabs()
        .iter()
        .zip(s.nav.ids())
        .map(|(tab, id)| Shown { id: *id, title: tab_title(s, tab), look: look(s, tab), status: status(s, tab), marked: s.tabs.menu.as_ref().is_some_and(|(m, _)| m == id) })
        .collect();
    let active = key(s.nav.ids()[s.nav.active()]);
    let v = agenthail_ui::rows::hash(&(&tabs, &active, &closed));
    Some(Part::row("tab-strip", v, move || {
        let items = tabs.into_iter().map(|t| {
            let status = match t.status {
                2 => Some(TabItemStatus::Attention),
                1 => Some(TabItemStatus::Busy),
                _ => None,
            };
            let id = t.id;
            let item = TabItem::new(key(t.id), t.title);
            let item = match &t.look {
                Look::Kind(surface) => item.avatar(crate::marks::kind(surface, k)),
                Look::Avatar(name) => item.avatar(crate::over::ui::avatar(name, k)),
                Look::Icon(1) => item.icon(&agenthail_ui::icons::PENCIL),
                Look::Icon(2) => item.icon(&agenthail_ui::icons::MESSAGE),
                Look::Icon(3) => item.icon(&icons::EXTENSIONS),
                Look::Icon(4) => item.icon(&icons::CHECKLIST),
                Look::Icon(_) => item.icon(&agenthail_ui::icons::HOME),
            };
            item.status(status).marked(t.marked).decorate(move |el, _| el.on_secondary_press(move |s: &mut App, at, _: &mut Tx| s.tabs.menu = Some((id, at))))
        });
        let strip = TabStrip::<App>::new("session-tabs", TabOrientation::Horizontal)
            .tabs(items)
            .active(Some(active.as_str()))
            .label("Tabs")
            .busy_indicator(|k| crate::marks::glyph(crate::marks::Mark::Working, k))
            .on_select(|s: &mut App, key, _| {
                if let Some(id) = id_of(key) {
                    activate(s, id);
                }
            })
            .on_close(|s: &mut App, key, _| {
                if let Some(id) = id_of(key) {
                    close(s, id);
                }
            })
            .build(k)
            .grow(1.0)
            .min_w(0.0)
            .on_layout(|s: &mut App, r: [f32; 4]| measured(s, r[2]));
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

pub fn notice_room(s: &App, k: &Kit) -> f32 {
    let Some((_, names, _)) = &s.tabs.closed else { return 0.0 };
    let width = |t: &str| rune::text::advance(t, k.text(META));
    BAR_GAP + 2.0 * NOTICE_PAD + width(&format!("Closed {names} ·")) + NOTICE_GAP + width("Reopen")
}

fn notice(s: &App, k: &Kit) -> Option<El> {
    let (_, names, _) = s.tabs.closed.as_ref()?;
    let keeps = 2.0 * NOTICE_PAD + NOTICE_GAP + rune::text::advance("Reopen", k.text(META));
    let why = if s.tabs.closed_titles.len() > 1 {
        format!("Closed {names}. Agenthail closed the least recently used tabs to make room")
    } else {
        format!("Closed {names}. Agenthail closed the least recently used tab to make room")
    };
    Some(
        row()
            .key("tab-reopen")
            .shrink()
            .min_w(keeps)
            .gap(NOTICE_GAP)
            .px(NOTICE_PAD)
            .py(3.0)
            .radius(10.0)
            .fill(k.c.surface_raised)
            .child(text(format!("Closed {names} ·")).font(k.text(META)).color(ink2()).truncate().shrink().min_w(0.0))
            .child(text("Reopen".to_string()).font(k.text(META)).color(ink()))
            .help(why)
            .on_press(|s: &mut App| reopen(s)),
    )
}

pub fn activate(s: &mut App, id: TabId) {
    if let Some(i) = s.nav.index_of(id) {
        crate::over::nav::send(s, Event::ActivateTab(i));
    }
}

pub fn close(s: &mut App, id: TabId) {
    let Some(i) = s.nav.index_of(id) else { return };
    let form = matches!(shown_route(&s.nav.tabs()[i]), Some(Route::NewSession { .. }));
    crate::over::nav::send(s, Event::CloseTab(i));
    if form {
        super::new_session::left(s);
    }
}

pub fn close_others(s: &mut App, id: TabId) {
    let others: Vec<TabId> = s.nav.ids().iter().copied().filter(|x| *x != id).collect();
    activate(s, id);
    for other in others {
        close(s, other);
    }
}

pub fn step(s: &mut App, offset: isize) {
    if !strip_on(s) {
        return;
    }
    let n = s.nav.tabs().len() as isize;
    let next = ((s.nav.active() as isize + offset) % n + n) % n;
    crate::over::nav::send(s, Event::ActivateTab(next as usize));
}

pub fn reopen(s: &mut App) {
    if let Some((route, _, _)) = s.tabs.closed.take() {
        s.tabs.closed_titles.retain(|(r, _)| *r != route);
        if !s.tabs.closed_titles.is_empty() {
            note_closed(s, s.clock + REOPEN_SECS);
        }
        crate::over::nav::send(s, Event::NewTab(route));
    }
}

pub fn to_window(s: &mut App, id: TabId) {
    let Some(Route::Session { id: session }) = s.nav.index_of(id).and_then(|i| shown_route(&s.nav.tabs()[i]).cloned()) else { return };
    close(s, id);
    window::show(s, &session);
}

pub fn closes_tab(s: &App) -> bool {
    strip_on(s) && (s.nav.tabs().len() > 1 || s.route() != Some(&Route::Home))
}

pub fn close_active(s: &mut App) {
    let id = s.nav.ids()[s.nav.active()];
    close(s, id);
}

pub fn expire(s: &mut App) -> bool {
    let clock = s.clock;
    if s.tabs.closed.take_if(|(_, _, until)| agenthail_ui::wake::due_clock(*until, clock)).is_some() {
        s.tabs.closed_titles.clear();
        return true;
    }
    false
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some((id, at)) = s.tabs.menu.clone().filter(|_| in_main(s)) else { return };
    let Some(i) = s.nav.index_of(id) else { return };
    let many = s.nav.tabs().len() > 1;
    let session = matches!(shown_route(&s.nav.tabs()[i]), Some(Route::Session { .. }));
    let menu = Menu::new("tab-menu")
        .open(true)
        .at(at.x, at.y)
        .min_width(200.0)
        .on_close(|s: &mut App| s.tabs.menu = None)
        .item(MenuItem::new("Open in New Window").disabled(!session).on_select(move |s: &mut App| {
            s.tabs.menu = None;
            to_window(s, id);
        }))
        .separator()
        .item(MenuItem::new("Close Tab").on_select(move |s: &mut App| {
            s.tabs.menu = None;
            close(s, id);
        }))
        .item(MenuItem::new("Close Other Tabs").disabled(!many).on_select(move |s: &mut App| {
            s.tabs.menu = None;
            close_others(s, id);
        }));
    let _ = menu.build(k, layer);
}

fn route_json(s: &App, route: &Route) -> Value {
    let title = route_title(s, route);
    match route.url(SCHEME) {
        Some(url) => json!({ "url": url, "title": title }),
        None => json!({ "sessions": true, "title": title }),
    }
}

fn route_of(v: &Value) -> Option<Route> {
    if v["sessions"] == true {
        return Some(Route::Sessions { filter: Default::default(), project: None });
    }
    match Link::parse(v["url"].as_str()?, SCHEME)? {
        Link::Route(route) => Some(route),
        Link::Session { reference, .. } => Some(Route::session(reference)),
        Link::Lead(key) => Some(Route::project(key)),
    }
}

pub fn saved(s: &App) -> Value {
    let nav = crate::ui::window::main_nav(s);
    let tabs: Vec<Value> = nav.tabs().iter().map(|t| route_json(s, &saved_route(t))).collect();
    let mut saved = json!({ "tabs": tabs, "active": nav.active() });
    if let Some(on) = crate::look::tabs_setting().map(|t| t.on).or(s.tabs.last_on) {
        saved["on"] = Value::Bool(on);
    }
    saved
}

pub fn load(s: &mut App, saved: &Value, older: &Value) {
    if let Some(tabs) = saved["tabs"].as_array() {
        let routes: Vec<(Route, Option<&str>)> = tabs.iter().filter_map(|t| route_of(t).map(|r| (r, t["title"].as_str()))).collect();
        for (route, title) in &routes {
            if let (Route::Session { id }, Some(title)) = (route, title) {
                s.tabs.names.insert(id.clone(), (None, Some(title.to_string())));
            }
        }
        let active = saved["active"].as_u64().unwrap_or(0) as usize;
        s.nav = Nav::restore(routes.into_iter().map(|(r, _)| r).collect(), active);
        s.tabs.last_on = saved["on"].as_bool();
        return;
    }
    let Some((tabs, active)) = feed::tabs::read_session_tabs(older) else { return };
    for t in &tabs {
        s.tabs.names.insert(t.id.clone(), (t.alias.clone(), t.name.clone()));
    }
    s.nav = Nav::restore(tabs.into_iter().map(|t| Route::session(t.id)).collect(), active.unwrap_or(0));
    s.tabs.last_on = older["on"].as_bool();
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
