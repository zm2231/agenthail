use agenthail_ui::nav::{Effect, Event, Facts, GoneWhy, Link, Panel, ProjectFacts, Route, SlotId, State, Want, step};
use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, KitCx};

use crate::ui::chat_pane;
use crate::App;
use crate::ui::{bindings, window};
use agenthail_ui::theme::{BODY_STRONG, ink2};

pub fn facts(s: &App) -> Facts {
    let projects = s.ov.d.projects.iter().map(|p| (p.key.clone(), ProjectFacts { archived: false, lead: p.lead.as_ref().map(|l| feed::composer::current(&s.rekeyed, l).to_string()) })).collect();
    let sessions = s.sessions.iter().map(|x| (x.id.clone(), x.alias.clone())).collect();
    Facts { listed: crate::listed(s), projects, sessions, removed: Default::default(), slots: super::extensions::slots(s) }
}

pub fn session_of(nav: &agenthail_ui::nav::Nav) -> Option<&str> {
    session_in(nav.state())
}

fn session_in(tab: &State) -> Option<&str> {
    match tab {
        State::Showing { route: Route::Session { id }, .. } | State::Gone { route: Route::Session { id }, why: GoneWhy::SessionRemoved, .. } => Some(id),
        _ => None,
    }
}

pub fn open_sessions(nav: &agenthail_ui::nav::Nav) -> impl Iterator<Item = &str> {
    nav.tabs().iter().filter_map(session_in)
}

pub fn open_page(s: &mut App, entry: &str) {
    if let Some(slot) = slot_of(entry) {
        go(s, Route::Page { slot });
    }
}

pub fn slot_of(entry: &str) -> Option<SlotId> {
    let mut parts = entry.splitn(3, '/');
    let (host, ext, name) = (parts.next()?, parts.next()?, parts.next()?);
    Some(SlotId { host: host.to_string(), ext: ext.to_string(), name: name.to_string() })
}

pub fn entry_of(slot: &SlotId) -> String {
    format!("{}/{}/{}", slot.host, slot.ext, slot.name)
}

fn current(s: &App, route: Route) -> Route {
    match route {
        Route::Session { id } => Route::session(feed::composer::current(&s.rekeyed, &id)),
        route => route,
    }
}

/// Moves to the tab in another pane that already has `route` open.
fn goes_to_pane(s: &mut App, route: &Route) -> bool {
    if !crate::ui::tabs::strip_on(s) || s.route() == Some(route) {
        return false;
    }
    let here = s.chat().id;
    let there = s.chats.iter().filter(|p| p.id != here).find_map(|p| Some((p.id, p.nav.tabs().iter().position(|t| t.route() == Some(route))?)));
    let Some((pane, tab)) = there else { return false };
    if !s.windows.is_unasked() {
        chat_pane::activate(s, pane);
    }
    chat_pane::within(s, pane, |s| {
        if s.chat().nav.active() == tab { arrive(s, route) } else { send(s, Event::ActivateTab(tab)) }
    });
    true
}

fn has_tab(s: &App, route: &Route) -> bool {
    crate::ui::tabs::strip_on(s) && s.chats.iter().any(|p| p.nav.tabs().iter().any(|t| t.route() == Some(route)))
}

fn shown_elsewhere(s: &App, route: &Route) -> Option<usize> {
    if !crate::ui::tabs::strip_on(s) {
        return None;
    }
    s.chat().nav.tabs().iter().position(|t| t.route() == Some(route)).filter(|i| *i != s.chat().nav.active())
}

pub fn keep_listed(s: &mut App, id: &str) {
    if s.ov.d.session(id).is_none()
        && let Some(row) = s.ov.list.listing.as_ref().and_then(|l| l.rows.get(id)).cloned()
    {
        super::search::pin_read(s, row);
    }
}

pub fn send(s: &mut App, ev: Event) {
    let (was, back) = (s.route().cloned(), matches!(ev, Event::Back));
    if let Event::Go(Route::Session { id }) | Event::Replace(Route::Session { id }) | Event::NewTab(Route::Session { id }) | Event::OpenBehind(Route::Session { id }) = &ev {
        keep_listed(s, id);
    }
    let tabbed = crate::ui::tabs::strip_on(s);
    let ev = match ev {
        Event::Go(route) => {
            let route = current(s, route);
            left_overlays(s);
            match shown_elsewhere(s, &route) {
                Some(i) => Event::ActivateTab(i),
                None if goes_to_pane(s, &route) => return,
                None => Event::Go(route),
            }
        }
        Event::ProjectRow(key) => {
            left_overlays(s);
            match shown_elsewhere(s, &Route::project(key.clone())) {
                Some(i) => Event::ActivateTab(i),
                None if goes_to_pane(s, &Route::project(key.clone())) => return,
                None => Event::ProjectRow(key),
            }
        }
        Event::Replace(route) => Event::Replace(current(s, route)),
        Event::NewTab(route) if !tabbed => return send(s, Event::Go(route)),
        Event::NewTab(route) => {
            left_overlays(s);
            Event::NewTab(current(s, route))
        }
        Event::OpenBehind(_) if !tabbed => return,
        Event::OpenBehind(route) => Event::OpenBehind(current(s, route)),
        Event::Link { link, now } => match facts(s).landing(&link) {
            Some(route) if has_tab(s, &route) => {
                let panel = matches!(link, Link::Session { panel: Some(Panel::Decisions), .. });
                send(s, Event::Go(route.clone()));
                if let (true, Route::Session { id }) = (panel, &route) {
                    decisions_for(s, id);
                }
                return;
            }
            _ => Event::Link { link, now },
        },
        ev => ev,
    };
    take(s, ev, was, back);
}

/// Opens a page in this pane, even one another pane already has. For a pane that has to move on from what it shows.
pub fn go_here(s: &mut App, route: Route) {
    let was = s.route().cloned();
    let route = current(s, route);
    let ev = shown_elsewhere(s, &route).map_or(Event::Go(route), Event::ActivateTab);
    take(s, ev, was, false);
}

fn take(s: &mut App, ev: Event, was: Option<Route>, back: bool) {
    let went = matches!(ev, Event::Go(_) | Event::ProjectRow(_));
    let facts = facts(s);
    for fx in step(&mut s.chat_mut().nav, &facts, ev) {
        run(s, fx);
    }
    if went {
        crate::shell::narrow::picked(s);
    }
    if s.route() != was.as_ref() {
        crate::shell::keep::navigating(back);
        super::home::navigated(s, back);
    }
    crate::ui::tabs::seen(s);
}

pub fn restored(s: &mut App) {
    if let Some(route) = s.route().cloned() {
        arrive(s, &route);
    }
    crate::switch_composer(s);
    crate::ui::tabs::seen(s);
}

pub fn opens_tabs(el: El, route: Route) -> El {
    let other = route.clone();
    el.on_press_with(rune::Mods::CMD, move |s: &mut App| send(s, Event::NewTab(route.clone()))).on_middle_press(move |s: &mut App| send(s, Event::NewTab(other.clone())))
}

pub fn go(s: &mut App, route: Route) {
    if s.route() == Some(&route) {
        arrive(s, &route);
        crate::shell::narrow::picked(s);
        return;
    }
    send(s, Event::Go(route));
}

fn run(s: &mut App, fx: Effect) {
    match fx {
        Effect::Leave(route) => leave(s, &route),
        Effect::Arrive(route) => arrive(s, &route),
        Effect::SwitchComposer { .. } => crate::switch_composer(s),
        Effect::MountPage(_) => super::extensions::arrived(s),
        Effect::UnmountPage(_) => {}
        Effect::SelectPanel { session, panel: Panel::Decisions } => decisions_for(s, &session),
        Effect::Resolve(want) => crate::link::resolve(s, want),
        Effect::WakeAt(at) => s.chat_mut().nav_due = Some(s.chat().nav_due.map_or(at, |due| due.min(at))),
        Effect::Persist => super::layout::save(s),
    }
}

fn left_overlays(s: &mut App) {
    super::close_palette(s);
    s.ov.inbox.menu = None;
    crate::ui::session_menu::close(s);
    if s.windows.current() == window::MAIN {
        s.ov.notice = None;
    }
}

fn leave(s: &mut App, route: &Route) {
    left_overlays(s);
    if matches!(route, Route::NewSession { .. }) {
        crate::ui::new_session::left(s);
    }
    let Ok(at) = crate::quiet::wall(s).format(&time::format_description::well_known::Rfc3339) else { return };
    match route {
        Route::Home => {
            s.ov.looked_now = Some(at);
            s.ov.arrange();
        }
        Route::Project { key, .. } => {
            s.ov.looked.insert(key.clone(), at);
        }
        _ => {}
    }
}

fn arrive(s: &mut App, route: &Route) {
    match route {
        Route::Project { key, .. } => {
            crate::fetch_ledger(s, key);
            if let Some(lead) = super::lead_of(s, key) {
                let lead = feed::composer::current(&s.rekeyed, &lead).to_string();
                crate::load_pane(s, &lead);
                crate::fetch_requests(s, &lead);
            }
        }
        Route::Session { id } => {
            if !s.windows.is_unasked() {
                chat_pane::activate(s, s.chat().id);
            }
            crate::select(s, id);
        }
        Route::Work { key } => super::worksearch::reread(s, key),
        Route::NewSession { .. } => crate::ui::new_session::arrived(s),
        Route::Apps | Route::Page { .. } | Route::Home | Route::Sessions { .. } => {}
    }
    if matches!(route, Route::Apps) || route.page().is_some() {
        super::extensions::arrived(s);
    }
}

pub fn catalog(s: &mut App) {
    let notice = s.ov.notice.clone();
    for w in window::ids(s) {
        window::within(s, w, |s| chat_pane::each(s, |s| send(s, Event::Catalog)));
    }
    if s.ov.notice.is_none() {
        s.ov.notice = notice;
    }
}

pub fn refresh(s: &mut App) {
    match s.route().cloned() {
        Some(route @ (Route::Project { .. } | Route::Apps | Route::Page { .. })) => arrive(s, &route),
        Some(Route::Session { id }) => crate::load_pane(s, &id),
        _ => {}
    }
}

pub fn due(s: &mut App) -> bool {
    let Some(at) = s.chat().nav_due.filter(|at| agenthail_ui::wake::due_clock(*at, s.clock)) else { return false };
    s.chat_mut().nav_due = None;
    let waiting: Vec<_> = s.chat().nav.tabs().iter().filter_map(|t| match t {
        State::Resolving { attempt, due, .. } => Some((*attempt, *due)),
        _ => None,
    }).collect();
    let mut changed = false;
    for (attempt, due) in waiting {
        if due <= at.max(s.clock) {
            send(s, Event::Due { attempt, now: s.clock });
            changed = true;
        } else {
            s.chat_mut().nav_due = Some(s.chat().nav_due.map_or(due, |d| d.min(due)));
        }
    }
    changed
}

pub fn back(s: &mut App) -> bool {
    if !can_back(s) {
        return false;
    }
    send(s, Event::Back);
    true
}

pub fn forward(s: &mut App) -> bool {
    if !can_forward(s) {
        return false;
    }
    send(s, Event::Forward);
    true
}

fn main(s: &App) -> bool {
    s.windows.current() == window::MAIN
}

pub fn can_back(s: &App) -> bool {
    main(s) && crate::shell::swipe::nav(s).state().can_back(&facts(s))
}

pub fn can_forward(s: &App) -> bool {
    main(s) && crate::shell::swipe::nav(s).state().can_forward(&facts(s))
}

pub fn rekeyed(s: &mut App, from: &str, to: &str) {
    let ev = Event::Rekeyed { from: from.to_string(), to: to.to_string() };
    let facts = facts(s);
    for fx in step(&mut s.chat_mut().nav, &facts, ev) {
        run(s, fx);
    }
    crate::ui::tabs::seen(s);
    crate::ui::tabs::rekeyed(s, from, to);
}

/// Shows a chat's questions if it's the one in use. Otherwise they're what its panel opens on.
pub fn decisions_for(s: &mut App, session: &str) {
    let in_use = s.chats.get(s.chats.active()).and_then(|p| session_of(&p.nav));
    if in_use == Some(session) {
        show_decisions(s);
    } else {
        crate::ui::panel_views::remember(s, session, crate::ui::panel_decisions::DECISIONS);
    }
}

pub fn show_decisions(s: &mut App) {
    crate::ui::panel::select(s, crate::ui::panel_decisions::DECISIONS);
    s.ov.inspector.set_open(true);
}

pub fn ledgers_moved(s: &mut App, moved: &std::collections::HashMap<String, String>) {
    for w in window::ids(s) {
        window::within(s, w, |s| chat_pane::each(s, |s| {
            let before = s.route().cloned();
            for (from, to) in moved {
                send(s, Event::LedgerMoved { from: from.clone(), to: to.clone() });
            }
            if let Some(route) = s.route().cloned().filter(|r| Some(r) != before.as_ref()) {
                arrive(s, &route);
            }
        }));
    }
}

fn arrow(icon: &'static rune::Icon, label: &str, command: &str, enabled: bool) -> IconButton {
    let keys = bindings::shortcut(command).map(|c| crate::hotkey::keycaps(&c));
    IconButton::new(icon)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .label(label.to_string())
        .help(match keys {
            Some(keys) => format!("{label} ({keys})"),
            None => label.to_string(),
        })
        .disabled(!enabled)
}

const ARROW_GAP: f32 = 2.0;
pub const GAP: f32 = 12.0;
const TOOLBAR_GAP: f32 = 4.0;

const MEASURED: &str = "nav-arrows-width";

fn shows_arrows(s: &App) -> bool {
    main(s) && !agenthail_ui::form::one_page() && (can_back(s) || !agenthail_ui::form::touch())
}

pub fn width(s: &App) -> f32 {
    if !shows_arrows(s) {
        return 0.0;
    }
    super::ui::fit_width(s, MEASURED).map_or(0.0, |w| w + GAP)
}

pub fn arrows(s: &App, k: &Kit) -> Option<El> {
    if !shows_arrows(s) || crate::shell::splits::drawing(s) {
        return None;
    }
    let back = arrow(&agenthail_ui::icons::CHEVRON_LEFT, "Back", "goBack", can_back(s)).on_press(|s: &mut App| {
        back(s);
    });
    let forward = arrow(&agenthail_ui::icons::CHEVRON_RIGHT, "Forward", "goForward", can_forward(s)).on_press(|s: &mut App| {
        forward(s);
    });
    let forward = (!agenthail_ui::form::touch()).then(|| forward.build(k).key("nav-forward"));
    Some(row().key("nav-arrows").gap(ARROW_GAP).items_center().child(back.build(k).key("nav-back")).children(forward).on_layout(|s: &mut App, r: [f32; 4]| super::ui::keep_width(s, MEASURED, r[2])))
}

pub fn lead(s: &App, k: &Kit, content: El) -> El {
    match arrows(s, k) {
        Some(arrows) => row().gap(GAP).items_center().shrink().min_w(0.0).child(arrows).child(content),
        None => content,
    }
}

pub fn lead_wide(s: &App, k: &Kit, content: El) -> El {
    match arrows(s, k) {
        Some(arrows) => row().w_full().gap(GAP).items_center().child(arrows).child(row().grow(1.0).shrink().min_w(0.0).child(content)),
        None => content,
    }
}

pub fn title(s: &App, k: &Kit, content: El) -> El {
    if let Some(strip) = crate::ui::tabs::strip(s, k) {
        return lead_wide(s, k, strip);
    }
    match arrows(s, k) {
        Some(arrows) => row().gap(TOOLBAR_GAP).center_y().shrink().min_w(0.0).child(arrows).child(content),
        None => content,
    }
}

pub fn on_button(s: &mut App, button: rune::PointerButton) -> bool {
    match button {
        rune::PointerButton::Back => back(s),
        rune::PointerButton::Forward => forward(s),
        _ => false,
    }
}

fn gone_words(route: &Route, why: GoneWhy) -> String {
    match why {
        GoneWhy::ProjectMissing => "This project isn't in Agenthail.".into(),
        GoneWhy::ProjectArchived => "This project was archived.".into(),
        GoneWhy::SessionRemoved => "This chat was removed.".into(),
        GoneWhy::SlotMissing => "This app isn't installed anymore.".into(),
        GoneWhy::NoLead => "This project has no lead.".into(),
        GoneWhy::NotFound => match route {
            Route::Session { id } => format!("Agenthail couldn't find the chat {id}."),
            _ => "Agenthail couldn't find what this link names.".into(),
        },
    }
}

fn want_words(want: &Want) -> String {
    match want {
        Want::Lead { project } => format!("Looking for the lead of {project}…"),
        Want::Session { reference, .. } => format!("Looking for {reference}…"),
    }
}

pub fn elsewhere(s: &App, cx: &mut rune::Cx<App>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let said = match crate::shell::swipe::nav(s).state() {
        State::Gone { route, why, .. } => gone_words(route, *why),
        State::Resolving { want, .. } => want_words(want),
        State::Showing { .. } => String::new(),
    };
    let body = col()
        .key("nav-gone")
        .w_full()
        .grow(1.0)
        .items_center()
        .justify_center()
        .gap(12.0)
        .child(text(said).font(k.text(BODY_STRONG)).color(ink2()).wrap())
        .child(Button::new("Go to Home").variant(ButtonVariant::Ghost).build(&k).key("gone-now").on_press(|s: &mut App| go(s, Route::Home)))
        .child(el().h(80.0));
    let sidebar = crate::shell::sidebar::sidebar(s, None, None, &k);
    let page = agenthail_ui::page::Page::new(body).title(title(s, &k, super::ui::crumb(&[("Agenthail", true)], &k)));
    super::ui::frame(cx, s, Some(sidebar), page, main_kit)
}
