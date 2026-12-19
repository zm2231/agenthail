use feed::catalog::{self, Session, State};
use rune::{Color, Cx, El, Icon, ScrollSpec, Transition, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonSkin, ButtonVariant, Keybind, KeybindVariant, Kit, KitCx, KitTheme};

use crate::icons;
use crate::theme::{self, BODY, BODY_STRONG, PAGE, META, CAPTION, SPRING, TITLE, ink, you, pass, fail, ink3, line, ink2, hover};
use crate::transcript;
use crate::{App, Bg, Screen, answer_request, pick_work, session_edits, short_path, show_changes, send, session, toggle_pick, open_link};

pub mod accounts;
pub mod attach;
pub(crate) mod basis;
pub mod bindings;
pub(crate) mod background;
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
pub mod paste;
pub mod pr_link;
pub(crate) mod ready;
pub mod role;
pub(crate) mod rail;
pub(crate) mod session;
mod session_dialogs;
pub(crate) mod session_ops;
pub(crate) mod subagents;
pub mod text_size;
pub mod turn_options;
pub mod session_menu;
pub(crate) mod waiting;

use rail::*;
use session::*;

use waiting::*;

pub(crate) fn state_color(state: State) -> Color {
    match state {
        State::NeedsYou => you(),
        State::Working => ink2(),
        State::Done => ink3(),
        State::Idle => ink3(),
    }
}

pub(crate) fn tone_color(tone: feed::catalog::Tone) -> Color {
    use feed::catalog::Tone;
    match tone {
        Tone::NeedsYou => you(),
        Tone::Working => ink2(),
        Tone::Done => ink3(),
        Tone::Trouble => fail(),
        Tone::Quiet => ink3(),
    }
}

pub(crate) fn tone_icon(tone: feed::catalog::Tone) -> &'static Icon {
    use feed::catalog::Tone;
    match tone {
        Tone::NeedsYou => &icons::HAND,
        Tone::Working => &icons::BOLT,
        Tone::Done => &icons::CHECK_CIRCLE,
        Tone::Trouble => &rune_theme_opencode::icons::WARNING,
        Tone::Quiet => &icons::CLOCK,
    }
}

pub(crate) fn spacer() -> El {
    el().grow(1.0)
}

pub(crate) fn label(value: &str, k: &Kit) -> El {
    text(value.to_string()).font(k.text(TITLE)).color(ink())
}

pub(crate) fn chip(glyph: &'static Icon, value: impl Into<String>, k: &Kit) -> El {
    row()
        .gap(theme::space::S4)
        .items_center()
        .px(theme::space::S8)
        .py(theme::space::S4)
        .radius(theme::radius::PILL)
        .fill(hover())
        .child(icon(glyph, k.text_size(12.0)).color(ink3()))
        .child(text(value.into()).font(k.text(META)).color(ink2()).truncate().max_w(220.0))
}

pub(crate) fn pill(glyph: &'static Icon, value: impl Into<String>, color: Color, k: &Kit) -> El {
    row()
        .gap(theme::space::S4)
        .items_center()
        .px(theme::space::S8)
        .py(theme::space::S4)
        .radius(theme::radius::PILL)
        .fill(color.alpha(0.14))
        .child(icon(glyph, k.text_size(12.0)).color(color))
        .child(text(value.into()).font(k.text(CAPTION)).color(color).truncate().max_w(240.0))
}

pub(crate) fn keys(keys: &[&str], k: &Kit) -> El {
    Keybind::new(keys).variant(KeybindVariant::Ghost).build(k)
}


pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    #[cfg(test)]
    crate::over::rows::built::viewed();
    let in_session = matches!(s.screen, Screen::Session | Screen::NewSession);
    crate::look::frame(cx, in_session, true, |cx, themes| window(s, cx, &themes.chrome, in_session, true))
}

pub fn session_window(s: &App, cx: &mut Cx<App>) -> El {
    crate::look::frame(cx, true, true, |cx, themes| window(s, cx, &themes.chrome, true, false))
}

fn notice_here(s: &App, main: bool) -> Option<&str> {
    if main {
        return s.ov.notice.as_deref();
    }
    crate::over::window_notice(s, s.selected.as_deref()?)
}

fn window(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, in_session: bool, main: bool) -> El {
    use self::window::Kind;
    let k = cx.kit();
    let c = cx.with_kit(chrome, |cx| cx.kit());
    let mut top = Vec::new();
    match (notice_here(s, main), s.selected.clone().filter(|_| !main)) {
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
    role::overlays(s, &mut top, &k);
    tabs::overlays(s, &mut top, &k);
    crate::over::set_overlaid(!top.is_empty());
    let mut layer = Vec::new();
    let body = match (connect::screen(s, cx, chrome), &s.screen) {
        (Some(body), _) => match session::every_refused_reply(s, &k) {
            Some(panel) => col().w_full().h_full().child(panel).child(body),
            None => body,
        },
        (None, _) if !main => session_body(s, cx, chrome, false),
        (None, Screen::Session) => session_body(s, cx, chrome, true),
        (None, Screen::NewSession) => new_session_body(s, cx, chrome, &mut layer),
        (None, _) => cx.with_kit(chrome, |cx| crate::over::view(s, cx, &mut layer, &k)),
    };
    layer.extend(top);
    let root = col()
        .w_full()
        .h_full()
        .child(crate::look::backdrop(in_session))
        .child(body);
    rune_kit::root(root, layer).on_paste_content(paste::unfocused).on_button(|s: &mut App, button, _| crate::over::nav::on_button(s, button))
}

fn session_body(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, with_sidebar: bool) -> El {
    let k = cx.kit();
    let selected = s.selected.as_deref();
    let x = selected.and_then(|id| gone::shown(s, id));
    let project = x.and_then(|x| crate::over::ui::project_for(s, x));
    let screen = session_screen(s, &k);
    let rail = x.map(|x| panel::panel(s, x, &k));
    cx.with_kit(chrome, |cx| {
        let c = cx.kit();
        let sidebar = with_sidebar.then(|| crate::over::ui::sidebar(s, project.as_deref(), selected, &c));
        crate::over::ui::frame(cx, s, sidebar, screen, rail, session_toolbar(s, x, &c), &k)
    })
}

fn new_session_body(s: &App, cx: &mut Cx<App>, chrome: &KitTheme, layer: &mut Vec<El>) -> El {
    let k = cx.kit();
    let page = new_session::page(s, layer, &k);
    cx.with_kit(chrome, |cx| {
        let c = cx.kit();
        let sidebar = crate::over::ui::sidebar(s, None, None, &c);
        crate::over::ui::frame(cx, s, Some(sidebar), page, None, session_toolbar(s, None, &c), &k)
    })
}

fn session_toolbar(s: &App, x: Option<&Session>, c: &Kit) -> rune_kit::shell::Toolbar {
    let mut trailing = row().gap(6.0).items_center().child(crate::over::ui::needs_button(s, c));
    if x.is_some() {
        trailing = trailing.child(crate::over::panel::button(s, c));
    }
    if let Some(strip) = tabs::strip(s, c, true) {
        let trailing = trailing.on_layout(|s: &mut App, r: [f32; 4]| tabs::trailing_at(s, r));
        return rune_kit::shell::Toolbar::new().trailing(trailing).leading(crate::over::nav::lead_wide(s, c, strip));
    }
    let bar = rune_kit::shell::Toolbar::new().trailing(trailing);
    let Some(x) = x else {
        return match crate::over::nav::arrows(s, c) {
            Some(arrows) => bar.leading(arrows),
            None => bar,
        };
    };
    let (name, key) = (x.project_name(), x.project_key());
    let title = s.ov.d.session(&x.id).map(|w| s.ov.d.title(w)).unwrap_or_else(|| x.title());
    let crumb = crate::over::ui::crumb(&[(&name, false), (&crate::over::ui::short_title(&title, 40), true)], c);
    let crumb = if s.ov.d.project(&key).is_some() { row().on_press(move |s: &mut App| crate::over::go(s, Screen::Project(key.clone()))).child(crumb) } else { crumb };
    bar.leading(crate::over::nav::lead(s, c, row().gap(14.0).items_center().child(crate::over::ui::avatar(&name, c)).child(crumb)))
}

pub fn send_button(button: Button, ready: bool, k: &Kit) -> Button {
    if ready {
        return button.variant(ButtonVariant::Submit);
    }
    let quiet = ButtonSkin { fill: crate::theme::selected(), ink: crate::theme::ink3(), icon: crate::theme::ink3(), disabled_opacity: 1.0, ..ButtonSkin::for_variant(k, ButtonVariant::Neutral) };
    button.variant(ButtonVariant::Neutral).skin(quiet).disabled(true)
}

pub fn quiet_button(button: Button, k: &Kit) -> Button {
    let skin = ButtonSkin { fill: crate::theme::selected(), ring: None, shadows: Vec::new(), sheen: None, ink: crate::theme::ink(), icon: crate::theme::ink2(), ..ButtonSkin::for_variant(k, ButtonVariant::Neutral) };
    button.variant(ButtonVariant::Neutral).skin(skin)
}
