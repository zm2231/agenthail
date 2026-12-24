use feed::catalog::{self, Session, State};
use rune::{Color, Cx, El, ScrollSpec, Transition, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonSkin, ButtonVariant, Kit, KitCx, KitTheme};

use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY, BODY_STRONG, META, CAPTION, SPRING, TITLE, ink, you, fail, ink3, line, ink2, hover};
use crate::transcript;

use agenthail_ui::page::Page;
pub(crate) use agenthail_ui::parts::{keys, label, spacer, state_color};
use crate::{App, Bg, answer_request, pick_work, short_path, show_changes, send, session, toggle_pick, open_link};

pub mod accounts;
pub mod attach;
pub(crate) mod basis;
pub(crate) mod chat_look;
pub mod bindings;
pub(crate) mod background;
pub mod chat_pane;
mod chips;
pub mod complete;
pub mod composer_keys;
pub mod connect;
pub(crate) mod delivery;
pub mod watch;
pub mod tabs;
pub mod window;
pub mod gone;
pub(crate) mod holders;
pub(crate) mod inspect;
pub(crate) mod native_queue;
pub mod keys;
pub(crate) mod queue;
pub mod limit;
pub mod new_session;
pub(crate) mod notice;
pub mod panel;
pub(crate) mod panel_decisions;
pub(crate) mod panel_views;
pub(crate) mod peers;
pub(crate) mod composer_fit;
pub(crate) mod send_bar;
pub mod paste;
pub mod pr_link;
pub(crate) mod ready;
pub mod role;
pub(crate) mod lead_rail;
pub(crate) mod rail;
pub(crate) mod session;
mod session_dialogs;
pub(crate) mod session_ops;
pub(crate) mod subagents;
pub mod text_size;
pub mod turn_options;
pub mod session_menu;
pub(crate) mod secret;
pub(crate) mod waiting;

use rail::*;
use session::*;

use waiting::*;


pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    crate::over::layout::touched();
    #[cfg(test)]
    agenthail_ui::rows::built::viewed();
    crate::voice::touch::with_way_back(cx, |cx| {
        crate::shell::narrow::measure(cx, agenthail_ui::wake::Window::Main);
        let in_session = s.selected().is_some() || matches!(s.route(), Some(agenthail_ui::nav::Route::NewSession { .. }));
        crate::look::frame(cx, in_session, true, |cx, themes| window(s, cx, &themes.chrome, in_session, true))
    })
}

pub fn session_window(s: &App, cx: &mut Cx<App>) -> El {
    crate::over::layout::touched();
    crate::look::frame(cx, true, true, |cx, themes| window(s, cx, &themes.chrome, true, false))
}

fn notice_here(s: &App, main: bool) -> Option<&str> {
    if main {
        return s.ov.notice.as_deref().filter(|n| !connect::says_it(s, n));
    }
    crate::over::window_notice(s, s.selected()?)
}

fn window(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, in_session: bool, main: bool) -> El {
    use self::window::Kind;
    let k = cx.kit();
    let c = cx.with_kit(chrome, |cx| cx.kit());
    let mut top = Vec::new();
    match (notice_here(s, main), s.selected().map(str::to_string).filter(|_| !main)) {
        (Some(n), Some(session)) => top.push(crate::over::ui::session_notice(n, session, &c)),
        (Some(n), None) => top.push(crate::over::ui::notice(n, &c)),
        _ => {}
    }
    crate::over::overlays(s, &mut top, &c);
    session_ops::overlays(s, &mut top, &k);
    if self::window::shows(s, Kind::PrLink) {
        pr_link::overlays(s, &mut top, &k);
    }
    inspect::overlays(s, &mut top, &k);
    if self::window::shows(s, Kind::Queue) {
        native_queue::overlays(s, &mut top, &k);
    }
    limit::overlays(s, &mut top, &k, main);
    accounts::overlays(s, &mut top, &k);
    session_menu::overlays(s, &mut top, &k);
    attach::overlays(s, &mut top, &k);
    holders::overlays(s, &mut top, &k);
    panel::overlays(s, &mut top, &k);
    role::overlays(s, &mut top, &k);
    tabs::overlays(s, &mut top, &k);
    crate::pairing::view::overlays(s, &mut top, &k);
    crate::over::set_overlaid(!top.is_empty());
    let mut layer = Vec::new();
    let body = match (crate::pairing::view::screen(s, cx, chrome).or_else(|| connect::screen(s, cx, chrome)), s.selected()) {
        (Some(body), _) => match session::every_refused_reply(s, &k) {
            Some(panel) => col().w_full().h_full().child(panel).child(body),
            None => body,
        },
        (None, _) if !main => session_body(s, cx, chrome, false),
        (None, _) if crate::shell::splits::on(s) => crate::shell::splits::view(s, cx, chrome, |s, cx| page_body(s, cx, chrome, &mut layer)),
        (None, _) => {
            crate::shell::swipe::draw_before(s, || page_body(s, cx, chrome, &mut Vec::new()));
            page_body(s, cx, chrome, &mut layer)
        }
    };
    layer.extend(top);
    let root = col()
        .w_full()
        .h_full()
        .child(crate::look::backdrop(in_session))
        .child(body);
    rune_kit::root(root, layer).on_paste_content(paste::unfocused).on_button(|s: &mut App, button, _| crate::over::nav::on_button(s, button))
}

fn page_body(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, layer: &mut Vec<El>) -> El {
    use agenthail_ui::nav::State;
    crate::shell::beside::lies_over(s, connect::room(s));
    let mut d = crate::kinds::Drawing { chrome, layer };
    match crate::shell::swipe::nav(s).state() {
        State::Showing { route, .. } => crate::kinds::of(route).draw(s, cx, route, &mut d),
        State::Gone { route, .. } if s.selected().is_some() => crate::kinds::of(route).draw(s, cx, route, &mut d),
        State::Gone { .. } | State::Resolving { .. } => {
            let k = cx.kit();
            cx.with_kit(chrome, |cx| crate::over::nav::elsewhere(s, cx, &k))
        }
    }
}

pub fn session_body(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, with_sidebar: bool) -> El {
    let k = cx.kit();
    let selected = s.selected();
    let x = selected.and_then(|id| gone::shown(s, id));
    let project = x.and_then(|x| crate::over::ui::project_for(s, x));
    let screen = session_screen(s, &k);
    let rail = x.map(|x| panel::panel(s, x, &k));
    cx.with_kit(chrome, |cx| {
        let c = cx.kit();
        let sidebar = with_sidebar.then(|| crate::shell::sidebar::sidebar(s, project.as_deref(), selected, &c));
        crate::over::ui::frame(cx, s, sidebar, session_page(s, x, screen, &c).detail(rail), &k)
    })
}

pub fn new_session_body(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, layer: &mut Vec<El>) -> El {
    let k = cx.kit();
    let page = new_session::page(s, layer, &k);
    cx.with_kit(chrome, |cx| {
        let c = cx.kit();
        let sidebar = crate::shell::sidebar::sidebar(s, None, None, &c);
        let page = if agenthail_ui::form::touch() {
            let title = text("New chat".to_string()).font(c.text(agenthail_ui::theme::BODY_STRONG)).color(agenthail_ui::theme::ink()).truncate().shrink().min_w(0.0);
            Page::new(page).title(crate::over::nav::title(s, &c, title)).actions(row().gap(theme::space::S4).items_center().children(new_session::more(s, &c)).children(crate::over::ui::needs_button(s, &c)))
        } else {
            session_page(s, None, page, &c)
        };
        crate::over::ui::frame(cx, s, Some(sidebar), page, &k)
    })
}

fn session_page(s: &App, x: Option<&Session>, body: El, c: &Kit) -> Page {
    if let Some(x) = x.filter(|_| agenthail_ui::form::touch()) {
        let one_page = agenthail_ui::form::one_page();
        let panel = (!one_page && crate::over::panel::shown(s).is_some()).then(|| crate::shell::narrow::panel_button(s, c));
        let title = if one_page { session::title(s, x, c) } else { crate::over::nav::lead(s, c, session::title(s, x, c)) };
        return Page::new(body).title(title).actions(row().gap(theme::space::S4).items_center().child(session_menu::button(x, c)).children(panel));
    }
    let trailing = row().gap(6.0).items_center().children(crate::over::ui::needs_button(s, c));
    if let Some(strip) = tabs::strip(s, c) {
        return Page::new(body).title(crate::over::nav::lead_wide(s, c, strip)).actions(trailing);
    }
    let page = Page { title: None, actions: Some(trailing), body, detail: None };
    let Some(x) = x else {
        return Page { title: crate::over::nav::arrows(s, c), ..page };
    };
    let (name, key) = (x.project_name(), x.project_key());
    let title = s.ov.d.session(&x.id).map(|w| s.ov.d.title(w)).unwrap_or_else(|| x.title());
    let crumb = crate::over::ui::crumb(&[(&name, false), (&crate::over::ui::short_title(&title, 40), true)], c);
    let crumb = if s.ov.d.project(&key).is_some() { row().shrink().min_w(0.0).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::project(key.clone()))).child(crumb) } else { crumb };
    page.title(crate::over::nav::lead(s, c, row().gap(14.0).items_center().shrink().min_w(0.0).child(crate::over::ui::avatar(&name, c)).child(crumb)))
}

pub fn send_button(button: Button, ready: bool, k: &Kit) -> Button {
    if ready {
        return button.variant(ButtonVariant::Submit);
    }
    let quiet = ButtonSkin { fill: agenthail_ui::theme::selected(), ink: agenthail_ui::theme::ink3(), icon: agenthail_ui::theme::ink3(), disabled_opacity: 1.0, ..ButtonSkin::for_variant(k, ButtonVariant::Neutral) };
    button.variant(ButtonVariant::Neutral).skin(quiet).disabled(true)
}

pub fn quiet_button(button: Button, k: &Kit) -> Button {
    let skin = ButtonSkin { fill: agenthail_ui::theme::selected(), ring: None, shadows: Vec::new(), sheen: None, ink: agenthail_ui::theme::ink(), icon: agenthail_ui::theme::ink2(), ..ButtonSkin::for_variant(k, ButtonVariant::Neutral) };
    button.variant(ButtonVariant::Neutral).skin(skin)
}
