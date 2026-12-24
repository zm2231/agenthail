use std::collections::HashMap;

use agenthail_ui::nav::{Event, Link, Nav, ProjectView, Route, State as Tab, TabId, Want};
use agenthail_ui::rows::Part;
use agenthail_ui::theme::{META, ink, ink2};
use feed::derive::needs::Target;
use agenthail_ui::menu::{Menu, MenuItem};
use rune::{Color, El, Tx, el, row, text};
use rune_kit::shell::{DockEdge, TabDragState, TabItem, TabItemStatus, TabOrientation, TabOverflow, TabStrip, TearOutSpec};
use rune_kit::{Kit, MenuEntry};
use rune_theme_opencode::icons;
use serde_json::{Value, json};

use super::chat_pane;
use super::window::{self, MAIN};
use crate::App;

pub const REOPEN_SECS: f64 = 6.0;
const SCHEME: &str = "agenthail";
const STRIP: &str = "session-tabs";
const LIST: &str = "tab-list";
const TAB_MIN: f32 = 96.0;
const TAB_MAX: f32 = 224.0;
const TAB_GAP: f32 = 6.0;
const TAB_RADIUS: f32 = 6.0;
const LIST_WIDTH: f32 = 40.0;

/// What the window remembers about tabs whatever pane they're in.
#[derive(Default)]
pub struct State {
    names: HashMap<String, (Option<String>, Option<String>)>,
    last_on: Option<bool>,
}

/// One pane's row of tabs.
#[derive(Default)]
pub struct Strip {
    pub width: Option<f32>,
    pub listing: bool,
    pub list_sub: bool,
    shown_at: Option<(TabId, u32, usize)>,
    used: Vec<TabId>,
    pub closed: Option<(Route, String, f64)>,
    closed_titles: Vec<(Route, String)>,
    pub menu: Option<(TabId, rune::PointerPress)>,
    pub drag: TabDragState,
}

pub fn on() -> bool {
    crate::look::tabs().on
}

fn in_main(s: &App) -> bool {
    s.windows.current() == MAIN
}

pub fn strip_on(s: &App) -> bool {
    on() && in_main(s) && !agenthail_ui::form::touch()
}

pub fn shown(s: &App) -> bool {
    strip_on(s) && (s.chat().nav.tabs().len() > 1 || s.chat().strip.closed.is_some())
}

pub fn seen(s: &mut App) {
    let id = s.chat().nav.ids()[s.chat().nav.active()];
    let live: Vec<TabId> = s.chat().nav.ids().to_vec();
    s.chat_mut().strip.used.retain(|u| *u != id && live.contains(u));
    s.chat_mut().strip.used.push(id);
    if s.chat().strip.menu.as_ref().is_some_and(|(m, _)| !live.contains(m)) {
        s.chat_mut().strip.menu = None;
    }
}

pub fn rekeyed(s: &mut App, from: &str, to: &str) {
    let moved = Route::session(from);
    let strip = &mut s.chat_mut().strip;
    for route in strip.closed.iter_mut().map(|(r, _, _)| r).chain(strip.closed_titles.iter_mut().map(|(r, _)| r)) {
        if *route == moved {
            *route = Route::session(to);
        }
    }
}

fn needs_you(s: &App, id: &str) -> bool {
    s.ov.needs.iter().any(|n| n.target == Target::Session(id.to_string()))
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

fn note_closed(s: &mut App, until: f64) {
    let Some((last, _)) = s.chat().strip.closed_titles.first().cloned() else {
        s.chat_mut().strip.closed = None;
        return;
    };
    let titles: Vec<String> = s.chat().strip.closed_titles.iter().map(|(_, t)| t.clone()).collect();
    s.chat_mut().strip.closed = Some((last, closed_words(&titles), until));
}

fn closed_words(titles: &[String]) -> String {
    match titles {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn measured(s: &mut App, width: f32) {
    if s.chat().strip.width.is_none_or(|w| (w - width).abs() > 0.5) {
        s.chat_mut().strip.width = Some(width);
    }
}

fn overflows(s: &App, k: &Kit) -> bool {
    let n = s.chat().nav.tabs().len() as f32;
    s.chat().strip.width.is_some_and(|w| n * k.text_size(TAB_MIN).max(TAB_MIN) + (n - 1.0) * TAB_GAP > w)
}

pub fn reveal(s: &mut App, tx: &mut Tx) {
    if !shown(s) {
        s.chat_mut().strip.shown_at = None;
        return;
    }
    let Some(width) = s.chat().strip.width else { return };
    let id = s.chat().nav.ids()[s.chat().nav.active()];
    let at = (id, width.round() as u32, s.chat().nav.tabs().len());
    if s.chat().strip.shown_at != Some(at) {
        s.chat_mut().strip.shown_at = Some(at);
        tx.scroll_into_view_in(format!("{}-scroll", s.chat().key(STRIP)), format!("t-{}", key(id)));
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

pub fn tab_title(s: &App, tab: &Tab) -> String {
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
    active: bool,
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

/// The tabs over one pane among several, there even for a single tab.
pub fn pane_strip(s: &App, k: &Kit) -> Option<El> {
    strip_on(s).then(|| tabs_part(s, k).el())
}

pub fn strip(s: &App, k: &Kit) -> Option<El> {
    strip_part(s, k).map(|p| p.el())
}

pub fn strip_part<'a>(s: &'a App, k: &'a Kit) -> Option<Part<'a>> {
    (shown(s) && !crate::shell::splits::drawing(s)).then(|| tabs_part(s, k))
}

fn tabs_part<'a>(s: &'a App, k: &'a Kit) -> Part<'a> {
    let closed = s.chat().strip.closed.as_ref().map(|(_, t, _)| t.clone());
    let active_id = s.chat().nav.ids()[s.chat().nav.active()];
    let tabs: Vec<Shown> = s
        .chat()
        .nav
        .tabs()
        .iter()
        .zip(s.chat().nav.ids())
        .map(|(tab, id)| Shown { id: *id, title: tab_title(s, tab), look: look(s, tab), status: status(s, tab), marked: s.chat().strip.menu.as_ref().is_some_and(|(m, _)| m == id), active: *id == active_id })
        .collect();
    let active = key(active_id);
    let overflowing = overflows(s, k);
    let width = s.chat().strip.width.map(f32::to_bits);
    let drag = s.chat().strip.drag.clone();
    let dragging = (drag != TabDragState::default()).then(|| format!("{drag:?}"));
    let v = agenthail_ui::rows::hash(&(&tabs, &active, &closed, overflowing, width, s.chat().strip.listing, dragging));
    let pane = s.chat().id;
    let (named, listed) = (s.chat().key(STRIP), s.chat().key("tab-strip"));
    Part::row(listed, v, move || {
        let (pressed, hover) = (k.c.pressed, k.c.hover);
        let mut plain = k.clone();
        plain.c.pressed = Color::TRANSPARENT;
        plain.c.hover = Color::TRANSPARENT;
        let count = tabs.len();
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
                Look::Icon(n) => item.icon(look_icon(*n)),
            };
            let wash = if t.active { pressed } else if t.marked { hover } else { Color::TRANSPARENT };
            item.status(status).marked(t.marked).decorate(move |el, _| el.radius(TAB_RADIUS).fill(wash).hover(if wash == Color::TRANSPARENT { hover } else { wash }).on_secondary_press(move |s: &mut App, at, _: &mut Tx| {
                chat_pane::activate(s, pane);
                s.chat_mut().strip.menu = Some((id, at));
            }))
        });
        let mut strip = TabStrip::<App>::new(named, TabOrientation::Horizontal)
            .tabs(items)
            .active(Some(active.as_str()))
            .label("Tabs")
            .viewport_width(width.map(f32::from_bits))
            .overflow(TabOverflow::ShrinkThenScroll { min_width: TAB_MIN, max_width: TAB_MAX, pinned_width: 36.0, fade_width: 24.0 })
            .gap(TAB_GAP)
            .overflow_chevrons(false)
            .fill(Color::TRANSPARENT)
            .busy_indicator(|k| crate::marks::glyph(crate::marks::Mark::Working, k))
            .on_select(move |s: &mut App, key, tx| {
                if let Some(id) = id_of(key) {
                    chat_pane::act(pane, move |s, _| activate(s, id))(s, tx);
                }
            })
            .drag_state(&drag, move |s: &mut App| match s.chats.get(pane) {
                Some(_) => &mut s.chats.get_mut(pane).expect("the pane is there").strip.drag,
                None => &mut s.chats.current_mut().strip.drag,
            })
            .tear_out(crate::shell::splits::possible(s).then(|| TearOutSpec { lone: crate::shell::splits::on(s), ..TearOutSpec::default() }))
            .on_reorder(move |s: &mut App, moved, _| {
                chat_pane::within(s, pane, |s| crate::over::nav::send(s, Event::MoveTab(moved.from, moved.to)));
            })
            .on_tear_move(move |s: &mut App, tab, _| {
                if let Some(id) = id_of(&tab.id) {
                    chat_pane::within(s, pane, |s| crate::shell::splits::hovers(s, id, tab.torn.then_some(tab.window_point)));
                }
            })
            .on_tear_out(move |s: &mut App, tab, _| {
                if let Some(id) = id_of(&tab.id) {
                    chat_pane::within(s, pane, |s| crate::shell::splits::lands(s, id, tab.window_point));
                }
            })
            .on_close(move |s: &mut App, key, _| {
                if let Some(id) = id_of(key) {
                    chat_pane::within(s, pane, |s| close(s, id));
                }
            });
        if overflowing {
            strip = strip.trailing_action(list_button(s, count, k)).trailing_width(k.text_size(LIST_WIDTH));
        }
        let strip = strip.build(&plain).grow(1.0).min_w(0.0).on_layout(move |s: &mut App, r: [f32; 4]| {
            chat_pane::within(s, pane, |s| measured(s, r[2]));
        });
        let mut bar = row().w_full().items_center().gap(BAR_GAP).child(strip);
        if let Some(n) = notice(s, k) {
            bar = bar.child(n);
        }
        bar
    })
}

fn look_icon(n: u8) -> &'static rune::Icon {
    match n {
        1 => &agenthail_ui::icons::PENCIL,
        2 => &agenthail_ui::icons::MESSAGE,
        3 => &icons::EXTENSIONS,
        4 => &icons::CHECKLIST,
        _ => &agenthail_ui::icons::HOME,
    }
}

fn list_button(s: &App, count: usize, k: &Kit) -> El {
    let pane = s.chat().id;
    let button = row()
        .key(s.chat().key("tab-list-button"))
        .h(k.text_size(24.0))
        .min_w(k.text_size(28.0))
        .px(6.0)
        .gap(2.0)
        .center()
        .radius(TAB_RADIUS)
        .role("button")
        .label(format!("All {count} tabs"))
        .focusable(true)
        .hover(k.c.hover)
        .on_press(chat_pane::act(pane, |s, _| s.chat_mut().strip.listing = !s.chat().strip.listing))
        .child(text(count.to_string()).font(k.text(META)).color(ink2()))
        .child(rune::icon(&agenthail_ui::icons::CHEVRON_DOWN, k.text_size(10.0)).color(ink2()));
    rune_kit::Menu::new(s.chat().key(LIST)).trigger(button).build_trigger(k)
}

const BAR_GAP: f32 = 8.0;
const NOTICE_PAD: f32 = 8.0;
const NOTICE_GAP: f32 = 4.0;

pub fn notice_room(s: &App, k: &Kit) -> f32 {
    let Some((_, names, _)) = &s.chat().strip.closed else { return 0.0 };
    let width = |t: &str| rune::text::advance(t, k.text(META));
    BAR_GAP + 2.0 * NOTICE_PAD + width(&format!("Closed {names} ·")) + NOTICE_GAP + width("Reopen")
}

fn notice(s: &App, k: &Kit) -> Option<El> {
    let (_, names, _) = s.chat().strip.closed.as_ref()?;
    let keeps = 2.0 * NOTICE_PAD + NOTICE_GAP + rune::text::advance("Reopen", k.text(META));
    let why = format!("Reopen {names}");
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
    if let Some(i) = s.chat().nav.index_of(id) {
        crate::over::nav::send(s, Event::ActivateTab(i));
    }
}

pub fn close(s: &mut App, id: TabId) {
    if let Some(shut) = shut(s, id) {
        offer_back(s, vec![shut]);
    }
}

/// Closes a tab whose page is over, without offering it back. A pane left with nothing closes.
pub fn drop_tab(s: &mut App, id: TabId) {
    let Some(i) = s.chat().nav.index_of(id) else { return };
    if s.chat().nav.tabs().len() == 1 && crate::shell::splits::on(s) {
        let pane = s.chat().id;
        crate::shell::splits::close(s, pane);
    } else {
        crate::over::nav::send(s, Event::CloseTab(i));
    }
}

fn shut(s: &mut App, id: TabId) -> Option<(Route, String)> {
    let i = s.chat().nav.index_of(id)?;
    let route = saved_route(&s.chat().nav.tabs()[i]);
    let title = route_title(s, &route);
    let form = matches!(route, Route::NewSession { .. });
    let alone = s.chat().nav.tabs().len() == 1;
    if alone && crate::shell::splits::on(s) {
        if form {
            super::new_session::left(s);
        }
        let pane = s.chat().id;
        crate::shell::splits::close(s, pane);
        return None;
    }
    crate::over::nav::send(s, Event::CloseTab(i));
    if form {
        super::new_session::left(s);
    }
    (!form && !(alone && route == Route::Home)).then_some((route, title))
}

fn offer_back(s: &mut App, mut shut: Vec<(Route, String)>) {
    if shut.is_empty() {
        return;
    }
    shut.reverse();
    if s.chat().strip.closed.is_some() {
        shut.append(&mut s.chat_mut().strip.closed_titles);
    }
    s.chat_mut().strip.closed_titles = shut;
    note_closed(s, s.clock + REOPEN_SECS);
}

pub fn close_others(s: &mut App, id: TabId) {
    let others: Vec<TabId> = s.chat().nav.ids().iter().copied().filter(|x| *x != id).collect();
    activate(s, id);
    let shut: Vec<(Route, String)> = others.into_iter().filter_map(|other| shut(s, other)).collect();
    offer_back(s, shut);
}

pub fn step(s: &mut App, offset: isize) {
    if !strip_on(s) {
        return;
    }
    let n = s.chat().nav.tabs().len() as isize;
    let next = ((s.chat().nav.active() as isize + offset) % n + n) % n;
    crate::over::nav::send(s, Event::ActivateTab(next as usize));
}

pub fn reopen(s: &mut App) {
    if let Some((route, _, _)) = s.chat_mut().strip.closed.take() {
        s.chat_mut().strip.closed_titles.retain(|(r, _)| *r != route);
        if !s.chat().strip.closed_titles.is_empty() {
            note_closed(s, s.clock + REOPEN_SECS);
        }
        crate::over::nav::send(s, Event::NewTab(route));
    }
}

pub fn to_window(s: &mut App, id: TabId) {
    let Some(Route::Session { id: session }) = s.chat().nav.index_of(id).and_then(|i| shown_route(&s.chat().nav.tabs()[i]).cloned()) else { return };
    let _ = shut(s, id);
    window::show(s, &session);
}

pub fn closes_tab(s: &App) -> bool {
    strip_on(s) && (s.chat().nav.tabs().len() > 1 || s.route() != Some(&Route::Home) || crate::shell::splits::on(s))
}

pub fn close_active(s: &mut App) {
    let id = s.chat().nav.ids()[s.chat().nav.active()];
    close(s, id);
}

pub fn expire(s: &mut App) -> bool {
    let clock = s.clock;
    if s.chat_mut().strip.closed.take_if(|(_, _, until)| agenthail_ui::wake::due_clock(*until, clock)).is_some() {
        s.chat_mut().strip.closed_titles.clear();
        return true;
    }
    false
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    crate::shell::splits::overlays(s, layer, k);
    if s.chat().strip.listing && shown(s) && in_main(s) {
        list(s, layer, k);
    }
    let Some((id, at)) = s.chat().strip.menu.clone().filter(|_| in_main(s)) else { return };
    let Some(i) = s.chat().nav.index_of(id) else { return };
    let many = s.chat().nav.tabs().len() > 1;
    let session = matches!(shown_route(&s.chat().nav.tabs()[i]), Some(Route::Session { .. }));
    let menu = Menu::new("tab-menu")
        .open(true)
        .at(at.x, at.y)
        .min_width(200.0)
        .on_close(|s: &mut App| s.chat_mut().strip.menu = None)
        .item(MenuItem::new("Open in New Window").disabled(!session).on_select(move |s: &mut App| {
            s.chat_mut().strip.menu = None;
            to_window(s, id);
        }))
        .separator()
        .item(MenuItem::new("Close Tab").on_select(move |s: &mut App| {
            s.chat_mut().strip.menu = None;
            close(s, id);
        }))
        .item(MenuItem::new("Close Other Tabs").disabled(!many).on_select(move |s: &mut App| {
            s.chat_mut().strip.menu = None;
            close_others(s, id);
        }));
    let menu = if crate::shell::splits::possible(s) {
        menu.separator().item(MenuItem::new("Split Right").on_select(move |s: &mut App| split_with(s, id, DockEdge::Right))).item(MenuItem::new("Split Down").on_select(move |s: &mut App| split_with(s, id, DockEdge::Bottom)))
    } else {
        menu
    };
    menu.build(k, layer);
}

/// Puts a tab in its own pane beside this one, or a second look at it when it's the only one here.
fn split_with(s: &mut App, id: TabId, edge: DockEdge) {
    let pane = s.chat().id;
    s.chat_mut().strip.menu = None;
    if s.chat().nav.tabs().len() > 1 {
        crate::shell::splits::move_tab(s, pane, id, pane, edge);
    } else {
        crate::shell::splits::split(s, edge);
    }
}

pub fn pane_title(s: &App, pane: chat_pane::Id) -> String {
    s.chats.get(pane).map(|p| tab_title(s, p.nav.state())).unwrap_or_default()
}

fn tab_lead(s: &App, tab: &Tab, k: &Kit) -> El {
    let side = k.text_size(16.0);
    let mark = match look(s, tab) {
        Look::Kind(surface) => crate::marks::kind(&surface, k),
        Look::Avatar(name) => crate::over::ui::avatar(&name, k),
        Look::Icon(n) => rune::icon(look_icon(n), k.text_size(14.0)).color(ink2()),
    };
    let dot = match status(s, tab) {
        2 => Some(agenthail_ui::theme::you()),
        1 => Some(agenthail_ui::theme::working()),
        _ => None,
    };
    let d = k.text_size(6.0);
    row().size(side, side).center().child(mark).children(dot.map(|c| el().absolute(side - d / 2.0, -d / 2.0).size(d, d).radius(d / 2.0).fill(c)))
}

fn tab_words(s: &App, tab: &Tab, active: bool) -> String {
    let state = match status(s, tab) {
        2 => ", needs you",
        1 => ", working",
        _ => "",
    };
    format!("{}{state}{}", tab_title(s, tab), if active { ", current tab" } else { "" })
}

fn list(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let active = s.chat().nav.active();
    let mut menu = rune_kit::Menu::new(s.chat().key(LIST)).open(true).min_width(260.0).max_width(420.0).placement(rune_kit::Placement::BottomEnd).on_close(|s: &mut App| s.chat_mut().strip.listing = false);
    let mut closing = Vec::new();
    for (i, (tab, id)) in s.chat().nav.tabs().iter().zip(s.chat().nav.ids()).enumerate() {
        let id = *id;
        let title = tab_title(s, tab);
        menu = menu.item(
            rune_kit::MenuItem::new(title.clone())
                .key(format!("tab-list-{id}"))
                .lead(tab_lead(s, tab, k))
                .a11y_label(tab_words(s, tab, i == active))
                .selected(i == active)
                .on_select(move |s: &mut App| {
                    s.chat_mut().strip.listing = false;
                    activate(s, id);
                }),
        );
        closing.push(MenuEntry::item(rune_kit::MenuItem::new(title.clone()).key(format!("tab-list-close-{id}")).a11y_label(format!("Close {title}")).on_select(move |s: &mut App| {
            s.chat_mut().strip.listing = false;
            close(s, id);
        })));
    }
    let sub = s.chat().strip.list_sub;
    menu = menu.separator().item(rune_kit::MenuItem::new("Close a Tab").key("tab-list-close").submenu(closing, sub).on_submenu(|s: &mut App, on| s.chat_mut().strip.list_sub = on));
    menu.build_overlay(k, layer);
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

fn nav_json(s: &App, nav: &Nav) -> Value {
    let tabs: Vec<Value> = nav.tabs().iter().map(|t| route_json(s, &saved_route(t))).collect();
    json!({ "tabs": tabs, "active": nav.active() })
}

fn nav_of(s: &mut App, saved: &Value) -> Option<Nav> {
    let routes: Vec<(Route, Option<&str>)> = saved["tabs"].as_array()?.iter().filter_map(|t| route_of(t).map(|r| (r, t["title"].as_str()))).collect();
    for (route, title) in &routes {
        if let (Route::Session { id }, Some(title)) = (route, title) {
            s.tabs.names.insert(id.clone(), (None, Some(title.to_string())));
        }
    }
    let active = saved["active"].as_u64().unwrap_or(0) as usize;
    Some(Nav::restore(routes.into_iter().map(|(r, _)| r).collect(), active))
}

pub fn saved(s: &App) -> Value {
    let panes = crate::ui::window::main_panes(s);
    let Some(shown) = panes.get(panes.active()) else { return Value::Null };
    let mut saved = nav_json(s, &shown.nav);
    if let Some(mut arranged) = crate::shell::splits::saved(panes) {
        arranged["tabs"] = panes.iter().map(|p| (p.id.to_string(), nav_json(s, &p.nav))).collect::<serde_json::Map<String, Value>>().into();
        saved["panes"] = arranged;
    }
    if let Some(on) = crate::look::tabs_setting().map(|t| t.on).or(s.tabs.last_on) {
        saved["on"] = Value::Bool(on);
    }
    saved
}

pub fn load(s: &mut App, saved: &Value, older: &Value) {
    if let Some(nav) = nav_of(s, saved) {
        let navs = saved["panes"]["tabs"].as_object().into_iter().flatten().filter_map(|(id, v)| Some((id.parse().ok()?, nav_of(s, v)?))).collect();
        if !crate::shell::splits::load(s, &saved["panes"], navs) {
            s.chat_mut().nav = nav;
        }
        s.tabs.last_on = saved["on"].as_bool();
        return;
    }
    let Some((tabs, active)) = feed::tabs::read_session_tabs(older) else { return };
    for t in &tabs {
        s.tabs.names.insert(t.id.clone(), (t.alias.clone(), t.name.clone()));
    }
    s.chat_mut().nav = Nav::restore(tabs.into_iter().map(|t| Route::session(t.id)).collect(), active.unwrap_or(0));
    s.tabs.last_on = older["on"].as_bool();
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
