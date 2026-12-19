use std::collections::HashMap;

use feed::catalog::Session;
use rune::{El, Icon, ScrollSpec, col, el, icon, row, text};
use rune_kit::Kit;

use crate::icons;
use crate::theme::{self, BODY_BOLD, META, META_BOLD, SPRING, faint, muted};
use crate::views::{Key, Place, State};
use crate::{App, Screen};

pub const OVERVIEW: &str = "overview";
pub const CHANGES: &str = "changes";
pub const VIEWS: &str = "views";
const VIEW: &str = "view:";
const EXTENSION: &str = "ext:";

pub struct Entry {
    pub id: String,
    pub title: String,
    pub icon: &'static Icon,
    pub closes: bool,
}

impl Entry {
    fn fixed(id: &str, title: impl Into<String>, icon: &'static Icon) -> Entry {
        Entry { id: id.to_string(), title: title.into(), icon, closes: false }
    }
}

pub struct Kind {
    pub entries: fn(&App, &Session) -> Vec<Entry>,
    pub owns: fn(&str) -> bool,
    pub body: fn(&App, &Session, &str, &Kit) -> El,
    pub close: fn(&mut App, &str, &str),
}

fn no_close(_: &mut App, _: &str, _: &str) {}

pub static KINDS: &[Kind] = &[
    Kind { entries: |_, _| vec![Entry::fixed(OVERVIEW, "Overview", &icons::LAYERS)], owns: |id| id == OVERVIEW, body: |s, x, _, k| super::rail::rail(s, x, k), close: no_close },
    Kind { entries: super::panel_decisions::entries, owns: |id| id == super::panel_decisions::DECISIONS, body: super::panel_decisions::body, close: no_close },
    Kind { entries: changes_entries, owns: |id| id == CHANGES, body: |s, x, _, k| super::session::changes_panel(s, &x.id, k), close: no_close },
    Kind { entries: views_entries, owns: |id| id == VIEWS, body: views_body, close: no_close },
    Kind { entries: view_entries, owns: |id| id.starts_with(VIEW), body: view_body, close: close_view },
    Kind { entries: extension_entries, owns: |id| id.starts_with(EXTENSION), body: extension_body, close: close_extension },
];

#[derive(Default)]
pub struct Pins {
    views: HashMap<String, Vec<String>>,
    pub extensions: Vec<String>,
}

fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| (k.owns)(id))
}

pub fn entries(s: &App, x: &Session) -> Vec<Entry> {
    KINDS.iter().flat_map(|k| (k.entries)(s, x)).collect()
}

pub fn selected(s: &App, x: &Session) -> String {
    let all = entries(s, x);
    if all.iter().any(|e| e.id == s.tab) { s.tab.clone() } else { OVERVIEW.to_string() }
}

pub fn select(s: &mut App, id: &str) {
    s.tab = id.to_string();
    if s.screen == Screen::Session {
        s.ov.inspector.set_open(true);
    }
    if id == CHANGES {
        crate::refresh_diff(s);
    }
}

pub fn changes_shown(tab: &str) -> bool {
    tab == CHANGES
}

pub fn is_extension(tab: &str) -> bool {
    tab.starts_with(EXTENSION)
}

pub fn view_name(tab: &str) -> Option<&str> {
    tab.strip_prefix(VIEW)
}

pub fn extension_tab(s: &App) -> Option<&str> {
    (s.screen == Screen::Session && s.ov.inspector.is_open()).then(|| s.tab.strip_prefix(EXTENSION)).flatten().filter(|id| s.panel.extensions.iter().any(|e| e == id))
}

pub fn open_view(s: &mut App, name: &str) {
    select(s, &format!("{VIEW}{name}"));
}

pub fn pin_view(s: &mut App, session: &str, name: &str) {
    let pins = s.panel.views.entry(session.to_string()).or_default();
    if !pins.iter().any(|n| n == name) {
        pins.push(name.to_string());
    }
    open_view(s, name);
}

pub fn view_pinned(s: &App, session: &str, name: &str) -> bool {
    s.panel.views.get(session).is_some_and(|p| p.iter().any(|n| n == name))
}

pub fn pin_extension(s: &mut App, id: &str) {
    if !s.panel.extensions.iter().any(|e| e == id) {
        s.panel.extensions.push(id.to_string());
        crate::over::layout::save(s);
    }
    select(s, &format!("{EXTENSION}{id}"));
}

pub fn extension_pinned(s: &App, id: &str) -> bool {
    s.panel.extensions.iter().any(|e| e == id)
}

fn close_view(s: &mut App, session: &str, id: &str) {
    let name = id.trim_start_matches(VIEW);
    if let Some(pins) = s.panel.views.get_mut(session) {
        pins.retain(|n| n != name);
    }
    if s.tab == id {
        s.tab = VIEWS.to_string();
    }
}

fn close_extension(s: &mut App, _: &str, id: &str) {
    let ext = id.trim_start_matches(EXTENSION);
    s.panel.extensions.retain(|e| e != ext);
    crate::over::layout::save(s);
    if s.tab == id {
        s.tab = OVERVIEW.to_string();
    }
}

fn changes_entries(s: &App, x: &Session) -> Vec<Entry> {
    let files = super::session::file_totals(s, &x.id).len();
    vec![Entry::fixed(CHANGES, if files == 0 { "Changes".to_string() } else { format!("Changes · {files}") }, &icons::BRANCH)]
}

fn views_entries(s: &App, x: &Session) -> Vec<Entry> {
    let count = crate::views::listed(s, &x.id).len();
    vec![Entry::fixed(VIEWS, if count == 0 { "Views".to_string() } else { format!("Views · {count}") }, &icons::VIEW)]
}

fn view_entries(s: &App, x: &Session) -> Vec<Entry> {
    let listed = crate::views::listed(s, &x.id);
    let title = |name: &str| listed.iter().find(|v| v.name == name).map(|v| v.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| name.to_string());
    let mut names: Vec<String> = s.panel.views.get(&x.id).cloned().unwrap_or_default();
    if let Some(open) = s.tab.strip_prefix(VIEW).filter(|n| !names.iter().any(|p| p == n) && listed.iter().any(|v| v.name == *n)) {
        names.push(open.to_string());
    }
    names.into_iter().map(|name| Entry { id: format!("{VIEW}{name}"), title: title(&name), icon: &icons::VIEW, closes: true }).collect()
}

fn extension_entries(s: &App, _: &Session) -> Vec<Entry> {
    s.panel.extensions.iter().map(|id| Entry { id: format!("{EXTENSION}{id}"), title: crate::over::extensions::label(s, id), icon: &icons::PUZZLE, closes: true }).collect()
}

fn views_body(s: &App, x: &Session, _: &str, k: &Kit) -> El {
    let listed = crate::views::listed(s, &x.id);
    if listed.is_empty() {
        return col()
            .w_full()
            .grow(1.0)
            .items_center()
            .justify_center()
            .gap(8.0)
            .padding(24.0)
            .child(icon(&icons::VIEW, k.text_size(22.0)).color(faint()))
            .child(text("No views in this conversation yet").font(k.text(BODY_BOLD)).color(muted()))
            .child(text("Charts, diagrams and pages the agent shows land here, and can be pinned as tabs.").font(k.text(META)).color(faint()).wrap().max_w(260.0));
    }
    let session = x.id.clone();
    col().key("views-list").w_full().h_full().scroll(ScrollSpec { stick_bottom: false }).child(col().w_full().px(12.0).py(12.0).gap(4.0).children(listed.into_iter().map(|v| {
        let (open, pin, name) = (v.name.clone(), v.name.clone(), v.name.clone());
        let pinned = view_pinned(s, &session, &v.name);
        let session = session.clone();
        row()
            .key(format!("view-row-{name}"))
            .w_full()
            .gap(8.0)
            .items_center()
            .px(8.0)
            .py(7.0)
            .radius(8.0)
            .hover(crate::theme::ink(0.06))
            .on_press(move |s: &mut App| open_view(s, &open))
            .child(icon(&icons::VIEW, k.text_size(13.0)).color(faint()))
            .child(col().grow(1.0).min_w(0.0).child(text(if v.title.is_empty() { v.name.clone() } else { v.title.clone() }).font(k.text(META_BOLD)).color(theme::text()).truncate()).child(text(format!("{} · version {}", v.name, v.version)).font(k.text(META)).color(faint()).truncate()))
            .child(
                rune_kit::IconButton::new(&icons::PIN)
                    .label(if pinned { "Pinned as a tab" } else { "Pin as a tab" })
                    .help(if pinned { "Pinned as a tab" } else { "Pin as a tab" })
                    .control_size(rune_kit::ControlSize::Small)
                    .on_press(move |s: &mut App| pin_view(s, &session, &pin))
                    .build(k)
                    .key(format!("view-pin-{name}")),
            )
    })))
}

fn view_body(s: &App, x: &Session, id: &str, k: &Kit) -> El {
    let name = id.trim_start_matches(VIEW);
    let key = Key::new(&x.id, name, Place::Tab);
    col().w_full().h_full().px(10.0).py(10.0).child(frame(s, &key, None, k).grow(1.0))
}

fn extension_body(s: &App, _: &Session, id: &str, k: &Kit) -> El {
    crate::over::extensions::panel_page(s, id.trim_start_matches(EXTENSION), k)
}

pub fn frame(s: &App, key: &Key, height: Option<f32>, k: &Kit) -> El {
    placed(s, key, height, crate::over::pages_covered(s), k)
}

pub fn frame_on_top(s: &App, key: &Key, height: Option<f32>, k: &Kit) -> El {
    placed(s, key, height, false, k)
}

fn placed(s: &App, key: &Key, height: Option<f32>, covered: bool, k: &Kit) -> El {
    let sized = |e: El| match height {
        Some(h) => e.w_full().h(h),
        None => e.w_full().h_full(),
    };
    match (s.views.state(key), s.views.slot(key)) {
        (State::Ready | State::Loading, Some(_)) if covered => sized(el().key(format!("view-frame-{}-{:?}", key.name, key.place)).radius(10.0).fill(crate::theme::card())),
        (State::Ready | State::Loading, Some(slot)) => sized(el().key(format!("view-frame-{}-{:?}", key.name, key.place)).radius(10.0).fill(crate::theme::card()).native_view(slot)),
        (State::Failed(why), _) => {
            let retry = key.clone();
            sized(
                col()
                    .key(format!("view-failed-{}", key.name))
                    .items_center()
                    .justify_center()
                    .gap(8.0)
                    .radius(10.0)
                    .border(1.0, crate::theme::ink(0.08))
                    .child(text(why).font(k.text(META)).color(muted()).wrap().max_w(320.0))
                    .child(rune_kit::Button::new("Try again").variant(rune_kit::ButtonVariant::Ghost).control_size(rune_kit::ControlSize::Small).on_press(move |s: &mut App| s.views.retry(&retry)).build(k)),
            )
        }
        _ if !s.views.is_live(key) => {
            let ask = key.clone();
            sized(
                col()
                    .key(format!("view-parked-{}", key.name))
                    .items_center()
                    .justify_center()
                    .radius(10.0)
                    .fill(crate::theme::card())
                    .child(rune_kit::Button::new("Show the view").variant(rune_kit::ButtonVariant::Ghost).control_size(rune_kit::ControlSize::Small).on_press(move |s: &mut App| s.views.ask(&ask)).build(k)),
            )
        }
        _ => sized(col().key(format!("view-loading-{}", key.name)).items_center().justify_center().radius(10.0).fill(crate::theme::card()).child(rune_kit::Spinner::new().size(k.text_size(14.0)).build(k))),
    }
}

pub fn panel(s: &App, x: &Session, k: &Kit) -> El {
    let chosen = selected(s, x);
    let session = x.id.clone();
    let tabs = row().key("panel-tabs").w_full().gap(4.0).flex_wrap().px(10.0).pt(8.0).pb(6.0).children(entries(s, x).into_iter().map(|entry| {
        let on = entry.id == chosen;
        let (pick, shut, session) = (entry.id.clone(), entry.id.clone(), session.clone());
        let mut tab = row()
            .key(format!("panel-tab-{}", entry.id))
            .gap(5.0)
            .items_center()
            .px(8.0)
            .py(4.0)
            .radius(7.0)
            .motion(SPRING)
            .role("tab")
            .label(entry.title.clone())
            .hover(crate::theme::ink(0.06))
            .on_press(move |s: &mut App| select(s, &pick))
            .child(icon(entry.icon, k.text_size(12.0)).color(if on { theme::text() } else { faint() }))
            .child(text(entry.title).font(k.text(META_BOLD)).color(if on { theme::text() } else { faint() }).truncate().max_w(140.0));
        if entry.closes {
            tab = tab.child(
                row()
                    .key(format!("panel-tab-close-{}", entry.id))
                    .radius(4.0)
                    .role("button")
                    .label("Close tab")
                    .hover(crate::theme::ink(0.10))
                    .on_press(move |s: &mut App| {
                        if let Some(kind) = kind(&shut) {
                            (kind.close)(s, &session, &shut);
                        }
                    })
                    .child(icon(&icons::CLOSE, k.text_size(10.0)).color(faint())),
            );
        }
        if on { tab.fill(crate::theme::ink(0.10)).border(1.0, crate::theme::ink(0.08)) } else { tab }
    }));
    let body = kind(&chosen).map(|kind| (kind.body)(s, x, &chosen, k)).unwrap_or_else(|| super::rail::rail(s, x, k));
    col().key("panel").w_full().h_full().child(tabs).child(el().w_full().h(1.0).fill(crate::theme::line())).child(col().key(format!("panel-body-{chosen}")).w_full().grow(1.0).min_h(0.0).child(body))
}
