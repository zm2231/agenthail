use agenthail_ui::menu::{Menu, MenuItem};
use agenthail_ui::nav::Route;
use agenthail_ui::page::Detail;
use agenthail_ui::theme::{space, radius};

use feed::catalog::Session;
use rune::{El, col, el, icon, row, text};
use rune_kit::Kit;

use agenthail_ui::icons;
use agenthail_ui::theme::{META, SPRING, ink2};
use crate::views::{Key, Place, State};
use crate::App;

pub const OVERVIEW: &str = "overview";
pub const CHANGES: &str = "changes";
pub const ADD: &str = "panel-add";
pub const EXTENSION: &str = "ext:";

pub struct Entry {
    pub id: String,
    pub title: String,
    pub closes: bool,
}

impl Entry {
    fn fixed(id: &str, title: impl Into<String>) -> Entry {
        Entry { id: id.to_string(), title: title.into(), closes: false }
    }
}

pub struct Kind {
    pub entries: fn(&App, &Session) -> Vec<Entry>,
    pub owns: fn(&str) -> bool,
    pub body: fn(&App, &Session, &str, &Kit) -> El,
    pub close: fn(&mut App, &str, &str),
    /// The page that shows the same, to open beside the chat.
    pub page: fn(&App, &Session, &str) -> Option<Route>,
}

fn no_close(_: &mut App, _: &str, _: &str) {}

pub static KINDS: &[Kind] = &[
    Kind { entries: |_, _| vec![Entry::fixed(OVERVIEW, "Overview")], owns: |id| id == OVERVIEW, body: |s, x, _, k| super::rail::rail(s, x, k), close: no_close, page: |_, x, _| Some(Route::overview(x.id.clone())) },
    Kind { entries: super::panel_decisions::entries, owns: |id| id == super::panel_decisions::DECISIONS, body: super::panel_decisions::body, close: no_close, page: |_, x, _| Some(Route::decisions(x.id.clone())) },
    Kind { entries: changes_entries, owns: |id| id == CHANGES, body: |s, x, _, k| super::session::changes_panel(s, &x.id, k), close: no_close, page: |_, x, _| Some(Route::changes(x.id.clone())) },
    Kind { entries: super::panel_views::entries, owns: |id| id.starts_with(super::panel_views::VIEW), body: view_body, close: super::panel_views::close, page: |_, x, id| Some(Route::chat_view(x.id.clone(), super::panel_views::name(id)?)) },
    Kind { entries: extension_entries, owns: |id| id.starts_with(EXTENSION), body: extension_body, close: close_extension, page: extension_page },
];

#[derive(Default)]
pub struct Pins {
    pub extensions: Vec<String>,
    pub chats: super::panel_views::Memory,
    pub adding: bool,
    revealed: String,
    width: f32,
    measured_in: String,
    add: f32,
}

pub const INSET: f32 = space::S16;
const TAB_PX: f32 = 6.0;
const TABS_PL: f32 = INSET - TAB_PX;
const TITLE_MOST: f32 = 140.0;
const TITLE_LEAST: f32 = 72.0;

struct Fit {
    words: Vec<bool>,
    most: f32,
}

fn count_of(title: &str) -> Option<&str> {
    title.split_once(" · ").map(|(_, n)| n)
}

fn fit(s: &App, fixed: &[Entry], moving: &[Entry], chosen: &str, k: &Kit) -> Fit {
    let font = tab_font(k);
    let pad = 2.0 * TAB_PX;
    let word = |e: &Entry| pad + rune::text::advance(&e.title, font);
    let glyph = |e: &Entry| pad + k.text_size(14.0) + count_of(&e.title).map_or(0.0, |n| space::S4 + rune::text::advance(n, font));
    let close = space::S4 + k.text_size(10.0);
    let tab = |e: &Entry, most: f32| pad + rune::text::advance(&e.title, font).min(most) + if e.closes { close } else { 0.0 };
    let gaps = |n: usize| space::S2 * n.saturating_sub(1) as f32;
    let strip = |most: f32| if moving.is_empty() { 0.0 } else { 2.0 * space::S4 + gaps(moving.len()) + moving.iter().map(|e| tab(e, most)).sum::<f32>() };
    let between = if moving.is_empty() { space::S4 } else { 3.0 * space::S4 + 1.0 };
    let add = if s.panel.add > 0.0 { s.panel.add } else { k.text_size(20.0) };
    let bar = TABS_PL + gaps(fixed.len()) + between + add + 0.5;
    let here = s.panel.width > 0.0 && s.panel.measured_in == s.windows.current().to_string();
    let room = if here { s.panel.width } else { s.ov.inspector.width() };
    let mut words = vec![true; fixed.len()];
    let used = |words: &[bool]| bar + fixed.iter().zip(words).map(|(e, w)| if *w { word(e) } else { glyph(e) }).sum::<f32>();
    let focus = moving.iter().find(|e| e.id == chosen).or(moving.first());
    let least = if moving.is_empty() { 0.0 } else { k.text_size(48.0) };
    let need = focus.map_or(0.0, |e| (2.0 * space::S4 + tab(e, TITLE_MOST)).min(strip(TITLE_MOST)).max(least));
    for i in (0..fixed.len()).rev().filter(|i| fixed[*i].id != chosen) {
        if used(&words) + need <= room {
            break;
        }
        words[i] = false;
    }
    for i in (0..fixed.len()).filter(|i| fixed[*i].id == chosen) {
        if used(&words) + least > room {
            words[i] = false;
        }
    }
    let left = room - used(&words);
    let one = 2.0 * space::S4 + pad + moving.iter().any(|e| e.closes).then_some(close).unwrap_or(0.0);
    let most = if strip(TITLE_MOST) <= left { TITLE_MOST } else { (left - one).clamp(TITLE_LEAST, TITLE_MOST) };
    Fit { words, most }
}

fn tab_font(k: &Kit) -> rune::TextStyle {
    rune::TextStyle { weight: k.ty.ui_medium.weight, tracking: 0.0, ..k.ty.ui_compact }
}

fn pinned(id: &str) -> Option<&'static rune::Icon> {
    match id {
        OVERVIEW => Some(&icons::ACTIVITY),
        super::panel_decisions::DECISIONS => Some(&icons::INBOX),
        CHANGES => Some(&icons::FILE_TEXT),
        _ => None,
    }
}

fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| (k.owns)(id))
}

pub fn entries(s: &App, x: &Session) -> Vec<Entry> {
    KINDS.iter().flat_map(|k| (k.entries)(s, x)).collect()
}

pub fn selected(s: &App, x: &Session) -> String {
    let tab = super::panel_views::remembered(s, &x.id).unwrap_or_else(|| OVERVIEW.to_string());
    let there = tab == CHANGES || kind(&tab).is_some_and(|k| (k.entries)(s, x).iter().any(|e| e.id == tab));
    if there { tab } else { OVERVIEW.to_string() }
}

pub fn select(s: &mut App, id: &str) {
    s.tab = id.to_string();
    s.panel.adding = false;
    if s.selected().is_some() {
        s.ov.inspector.set_open(true);
    }
    if id == CHANGES {
        crate::refresh_diff(s);
    }
    super::panel_views::selected_now(s);
}

pub fn reveal(s: &mut App, tx: &mut rune::Tx) {
    let Some(x) = s.selected().and_then(|id| crate::session(s, id)).filter(|_| crate::over::panel::is_open(s)) else { return };
    let tab = selected(s, x);
    let shown = format!("{}:{}:{tab}", s.windows.current(), x.id);
    if s.panel.revealed != shown {
        s.panel.revealed = shown;
        tx.scroll_center_in("panel-tabs-scroll", format!("panel-tab-{tab}"));
    }
}

pub fn changes_shown(tab: &str) -> bool {
    tab == CHANGES
}

pub fn is_extension(tab: &str) -> bool {
    tab.starts_with(EXTENSION)
}

pub fn view_name(tab: &str) -> Option<&str> {
    super::panel_views::name(tab)
}

pub fn extension_tab(s: &App) -> Option<&str> {
    (s.selected().is_some() && s.ov.inspector.is_open()).then(|| s.tab.strip_prefix(EXTENSION)).flatten().filter(|id| s.panel.extensions.iter().any(|e| e == id))
}

pub fn open_view(s: &mut App, name: &str) {
    super::panel_views::open(s, name);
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

fn close_extension(s: &mut App, _: &str, id: &str) {
    let ext = id.trim_start_matches(EXTENSION);
    s.panel.extensions.retain(|e| e != ext);
    crate::over::layout::save(s);
    if s.tab == id {
        select(s, OVERVIEW);
    }
}

fn changes_entries(s: &App, x: &Session) -> Vec<Entry> {
    let files = super::session::file_totals(s, &x.id).len();
    vec![Entry::fixed(CHANGES, if files == 0 { "Changes".to_string() } else { format!("Changes · {files}") })]
}

fn extension_entries(s: &App, _: &Session) -> Vec<Entry> {
    s.panel.extensions.iter().map(|id| Entry { id: format!("{EXTENSION}{id}"), title: crate::over::extensions::label(s, id), closes: true }).collect()
}

fn extension_page(_: &App, _: &Session, id: &str) -> Option<Route> {
    crate::over::nav::slot_of(id.trim_start_matches(EXTENSION)).map(Route::app_page)
}

/// The page that shows what the panel is on.
pub fn page(s: &App) -> Option<Route> {
    let x = crate::session(s, s.selected()?).filter(|_| crate::over::panel::is_open(s) && crate::shell::splits::possible(s))?;
    let tab = selected(s, x);
    (kind(&tab)?.page)(s, x, &tab)
}

/// What opening it beside the chat is called.
pub fn beside_words(s: &App, at: &Route) -> String {
    let name = selected_title(s).unwrap_or_else(|| crate::kinds::of(at).title(s, at));
    format!("Open {name} beside the chat")
}

fn selected_title(s: &App) -> Option<String> {
    let x = crate::session(s, s.selected()?)?;
    let tab = selected(s, x);
    let title = entries(s, x).into_iter().find(|e| e.id == tab)?.title;
    // The app's own say how many after it. What an agent called a view is said whole.
    Some(if pinned(&tab).is_some() { title.split(" · ").next().unwrap_or_default().to_string() } else { title })
}

/// Moves what the panel is on into a pane beside the chat, which keeps the keyboard.
pub fn open_beside(s: &mut App, tx: &mut rune::Tx) {
    let Some(at) = page(s) else { return };
    s.panel.adding = false;
    s.ov.inspector.set_open(false);
    let here = s.chat().id;
    let open = s.chats.iter().find_map(|p| Some((p.id, p.nav.tabs().iter().position(|t| t.route() == Some(&at))?)));
    s.chats.layout.restore();
    match open {
        None => drop(crate::shell::splits::open_beside(s, agenthail_ui::nav::Nav::new(at), rune_kit::shell::DockEdge::Right)),
        Some((pane, i)) if pane == here => {
            let tab = s.chat().nav.ids()[i];
            crate::shell::splits::move_tab(s, here, tab, here, rune_kit::shell::DockEdge::Right);
        }
        Some((pane, i)) => {
            super::chat_pane::within(s, pane, |s| {
                if s.chat().nav.active() != i {
                    crate::over::nav::send(s, agenthail_ui::nav::Event::ActivateTab(i));
                }
            });
        }
    }
    super::chat_pane::activate(s, here);
    super::chat_pane::take_cursor(s);
    tx.focus(s.chat().key("composer"), false);
}

fn view_body(s: &App, x: &Session, id: &str, k: &Kit) -> El {
    let name = id.trim_start_matches(super::panel_views::VIEW);
    let key = Key::new(&x.id, name, Place::Tab).in_window(s.windows.current());
    col().w_full().h_full().px(INSET).pb(INSET).child(frame(s, &key, None, k).grow(1.0))
}

fn extension_body(s: &App, _: &Session, id: &str, k: &Kit) -> El {
    crate::over::extension_page::panel_page(s, id.trim_start_matches(EXTENSION), k)
}

pub fn frame(s: &App, key: &Key, height: Option<f32>, k: &Kit) -> El {
    placed(s, key, height, crate::over::pages_covered(s), k)
}

pub fn frame_on_top(s: &App, key: &Key, height: Option<f32>, k: &Kit) -> El {
    placed(s, key, height, false, k)
}

fn placed(s: &App, key: &Key, height: Option<f32>, covered: bool, k: &Kit) -> El {
    // Each place has its own, as it may stand beside another with the same view.
    let nth = if key.at.nth() > 0 { format!("-{}", key.at.nth()) } else { String::new() };
    let named = |what: &str| match &key.place {
        Place::Page(pane, tab) => format!("view-{what}-{}-page-{pane}-{tab}", key.name),
        _ => format!("view-{what}-{}{nth}", key.name),
    };
    let sized = |e: El| match height {
        Some(h) => e.w_full().h(h),
        None => e.w_full().h_full(),
    };
    match (s.views.state(key), s.views.slot(key)) {
        (State::Ready | State::Loading, Some(_)) if covered => sized(el().key(format!("view-frame-{}-{:?}{nth}", key.name, key.place)).radius(radius::CARD).fill(agenthail_ui::theme::raised())),
        (State::Ready | State::Loading, Some(slot)) => sized(el().key(format!("view-frame-{}-{:?}{nth}", key.name, key.place)).radius(radius::CARD).fill(agenthail_ui::theme::raised()).native_view(slot)),
        (State::Failed(why), _) => {
            let retry = key.clone();
            sized(
                col()
                    .key(named("failed"))
                    .items_center()
                    .justify_center()
                    .gap(space::S8)
                    .radius(radius::CARD)
                    .border(1.0, agenthail_ui::theme::tone(0.08))
                    .child(text(why).font(k.text(META)).color(ink2()).wrap().max_w(320.0))
                    .child(rune_kit::Button::new("Try again").variant(rune_kit::ButtonVariant::Ghost).control_size(rune_kit::ControlSize::Small).on_press(move |s: &mut App| s.views.retry(&retry)).build(k)),
            )
        }
        _ if !s.views.is_live(key) => {
            let ask = key.clone();
            sized(
                col()
                    .key(named("parked"))
                    .items_center()
                    .justify_center()
                    .radius(radius::CARD)
                    .fill(agenthail_ui::theme::raised())
                    .child(rune_kit::Button::new("Show the view").variant(rune_kit::ButtonVariant::Ghost).control_size(rune_kit::ControlSize::Small).on_press(move |s: &mut App| s.views.ask(&ask)).build(k)),
            )
        }
        _ => sized(col().key(named("loading")).items_center().justify_center().radius(radius::CARD).fill(agenthail_ui::theme::raised()).child(rune_kit::Spinner::new().size(k.text_size(14.0)).build(k))),
    }
}

pub fn panel(s: &App, x: &Session, k: &Kit) -> Detail {
    let font = tab_font(k);
    let chosen = selected(s, x);
    let session = x.id.clone();
    let (fixed, moving): (Vec<Entry>, Vec<Entry>) = entries(s, x).into_iter().partition(|e| pinned(&e.id).is_some());
    let fit = fit(s, &fixed, &moving, &chosen, k);
    let tab_el = |(entry, word): (Entry, bool)| {
        let on = entry.id == chosen;
        let fresh = !on && super::panel_views::unseen(s, x, &entry.id);
        let (pick, shut, session) = (entry.id.clone(), entry.id.clone(), session.clone());
        let mut tab = row()
            .key(format!("panel-tab-{}", entry.id))
            .gap(space::S4)
            .items_center()
            .px(TAB_PX)
            .h(agenthail_ui::form::target(k.text_size(28.0)))
            .radius(radius::CONTROL)
            .motion(SPRING)
            .role("tab")
            .label(if fresh { format!("{}, new", entry.title) } else { entry.title.clone() })
            .on_press(move |s: &mut App| select(s, &pick))
            .children(fresh.then(|| el().key(format!("panel-tab-new-{}", entry.id)).size(6.0, 6.0).radius(3.0).fill(agenthail_ui::theme::you())));
        let ink = if on { agenthail_ui::theme::ink() } else { agenthail_ui::theme::ink2() };
        tab = match pinned(&entry.id).filter(|_| !word) {
            Some(glyph) => {
                let count = count_of(&entry.title).map(str::to_string);
                tab.help(entry.title.clone()).child(icon(glyph, k.text_size(14.0)).color(ink)).children(count.map(|n| text(n).font(font).color(ink)))
            }
            None if pinned(&entry.id).is_some() => tab.child(text(entry.title).font(font).color(ink)),
            None => tab.help(entry.title.clone()).child(text(entry.title).font(font).color(ink).truncate().max_w(fit.most)),
        };
        if entry.closes {
            tab = tab.child(
                row()
                    .key(format!("panel-tab-close-{}", entry.id))
                    .radius(radius::PILL)
                    .role("button")
                    .label("Close tab")
                    .hover(agenthail_ui::theme::selected())
                    .on_press(move |s: &mut App| {
                        if let Some(kind) = kind(&shut) {
                            (kind.close)(s, &session, &shut);
                        }
                    })
                    .child(icon(&icons::CLOSE, k.text_size(10.0)).color(agenthail_ui::theme::ink3())),
            );
        }
        if on { tab.fill(agenthail_ui::theme::selected()) } else { tab.hover(agenthail_ui::theme::hover()) }
    };
    let roomy = fit.most >= TITLE_MOST;
    let extra = !moving.is_empty();
    let fixed = row().key("panel-tabs-fixed").gap(space::S2).items_center().pl(TABS_PL).grow(if extra { 0.0 } else { 1.0 }).children(fixed.into_iter().zip(fit.words.clone()).map(tab_el));
    let tabs = row().gap(space::S2).items_center().px(space::S4).children(moving.into_iter().map(|e| (e, true)).map(tab_el));
    let add = rune_kit::IconButton::new(&rune_theme_opencode::icons::PLUS)
        .label("Add a tab")
        .help("Add a tab, or open this one beside the chat")
        .control_size(rune_kit::ControlSize::Small)
        .expanded(s.panel.adding)
        .on_press(|s: &mut App| s.panel.adding = !s.panel.adding)
        .build(k)
        .key(format!("{ADD}-trigger"))
        .on_layout(|s: &mut App, r: [f32; 4]| {
            if (s.panel.add - r[2]).abs() > 0.5 {
                s.panel.add = r[2];
            }
        });
    let strip = col().key("panel-tabs-scroll").grow(1.0).w(1.0).min_w(0.0).scroll_x().scroll_fade(rune::ScrollFade::strength(if roomy { 28.0 } else { 18.0 }).full_at(4.0)).child(tabs);
    let rule = el().w(1.0).h(k.text_size(16.0)).fill(agenthail_ui::theme::line());
    let bar = row()
        .key("panel-tabs")
        .w_full()
        .gap(space::S4)
        .items_center()
        .on_layout(|s: &mut App, r: [f32; 4]| {
            let window = s.windows.current().to_string();
            if (s.panel.width - r[2]).abs() > 0.5 || s.panel.measured_in != window {
                s.panel.width = r[2];
                s.panel.measured_in = window;
            }
        })
        .child(fixed)
        .children(extra.then_some(rule))
        .children(extra.then_some(strip))
        .child(add);
    let body = s.views.for_panel(|| kind(&chosen).map(|kind| (kind.body)(s, x, &chosen, k)).unwrap_or_else(|| super::rail::rail(s, x, k)));
    Detail { head: bar, body: col().key("panel").w_full().h_full().child(col().key(format!("panel-body-{chosen}")).w_full().grow(1.0).min_h(0.0).child(body)) }
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    if !s.panel.adding || !crate::over::panel::is_open(s) {
        return;
    }
    let Some(x) = s.selected().and_then(|id| crate::session(s, id)) else { return };
    let mut m = Menu::new(ADD).title("Add to the panel").open(true).min_width(220.0).placement(rune_kit::Placement::BottomEnd).on_close(|s: &mut App| s.panel.adding = false);
    let apps: Vec<_> = crate::over::extensions::pages(s).into_iter().filter(|e| !extension_pinned(s, &e.id())).collect();
    let views = super::panel_views::closed(s, x);
    if let Some(at) = page(s) {
        m = m.item(MenuItem::new(beside_words(s, &at)).icon(&icons::SPLIT_RIGHT).on_select_tx(open_beside)).separator();
    }
    m = m.group_label("Apps");
    if apps.is_empty() {
        m = m.item(MenuItem::new(if crate::over::extensions::listing(s) { "Looking for apps…" } else { "No other apps with a page" }).disabled(true));
    }
    for e in apps {
        let id = e.id();
        m = m.item(MenuItem::new(e.label.clone()).on_select(move |s: &mut App| pin_extension(s, &id)));
    }
    if !views.is_empty() {
        m = m.separator().group_label("Closed views");
        for v in views {
            let name = v.name.clone();
            m = m.item(MenuItem::new(if v.title.is_empty() { v.name.clone() } else { v.title.clone() }).on_select(move |s: &mut App| open_view(s, &name)));
        }
    }
    m.build(k, layer);
}
