use rune::{AppSpec, Chrome, Env, Runtime};

use super::{DT, isolated};

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn under_lights<S>(rt: &Runtime<S>, chrome: Chrome) -> Vec<String> {
    let lights = chrome.traffic_light_rects().expect("the window keeps the Mac title-bar buttons");
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.opacity > 0.01 && e.rect[2] > 0.0 && e.rect[3] > 0.0)
        .filter(|e| e.text.as_deref().is_some_and(|t| !t.trim().is_empty()) || e.role == "button")
        .filter(|e| lights.iter().any(|l| overlaps(e.rect, *l)))
        .map(|e| format!("{} {:?} {:?}", e.path, e.text.or(e.label), e.rect))
        .collect()
}

fn settled<S>(rt: &mut Runtime<S>) {
    rt.frame(DT);
    rt.settle_all();
    rt.frame(DT);
}

#[test]
fn the_settings_sidebar_starts_below_the_mac_title_bar_buttons() {
    if !isolated("mac_titlebar::the_settings_sidebar_starts_below_the_mac_title_bar_buttons") {
        return;
    }
    let spec = AppSpec::<crate::settings::Prefs> {
        poll: Some(crate::settings::poll),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Settings", crate::settings::SIZE, crate::settings::init, crate::settings::view)
    };
    let mut rt = rune::App::new(spec).chrome(crate::settings::CHROME).headless_runtime(crate::settings::SIZE, Env { system_dark: true, scale: 1.0 });
    settled(&mut rt);
    assert_eq!(under_lights(&rt, crate::settings::CHROME), Vec::<String>::new(), "nothing sits under the close, minimise and zoom buttons");
    assert!(rt.presented(&crate::settings::tab_key(0)).is_some(), "the first tab still shows");
}

#[test]
fn the_voice_window_keeps_clear_of_the_mac_title_bar_buttons() {
    if !isolated("mac_titlebar::the_voice_window_keeps_clear_of_the_mac_title_bar_buttons") {
        return;
    }
    let size = (460.0, 620.0);
    let mut rt = rune::App::new(crate::voice::spec()).chrome(crate::voice::CHROME).headless_runtime(size, Env { system_dark: true, scale: 1.0 });
    settled(&mut rt);
    assert_eq!(under_lights(&rt, crate::voice::CHROME), Vec::<String>::new());
}

#[test]
fn a_chat_window_keeps_clear_of_the_mac_title_bar_buttons() {
    if !isolated("mac_titlebar::a_chat_window_keeps_clear_of_the_mac_title_bar_buttons") {
        return;
    }
    let dir = super::Dir::new("mac-titlebar-chat");
    let mut s = super::app(vec![super::session("a", 0, serde_json::json!({"name": "a-long-chat-name"}))], &dir);
    crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("a"));
    let spec = AppSpec::<crate::App> { poll: Some(crate::poll), fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Chat", (900.0, 820.0), crate::init, crate::ui::session_window) };
    let mut rt = rune::App::new(spec).init(move || s).chrome(crate::ui::window::CHROME).headless_runtime((900.0, 820.0), Env { system_dark: true, scale: 1.0 });
    settled(&mut rt);
    assert_eq!(under_lights(&rt, crate::ui::window::CHROME), Vec::<String>::new());
}

#[test]
fn the_main_window_keeps_clear_of_the_mac_title_bar_buttons() {
    if !isolated("mac_titlebar::the_main_window_keeps_clear_of_the_mac_title_bar_buttons") {
        return;
    }
    let dir = super::Dir::new("mac-titlebar-main");
    let s = super::app(vec![super::session("a", 0, serde_json::json!({"name": "a-long-chat-name"}))], &dir);
    let spec = AppSpec::<crate::App> { poll: Some(crate::poll), fonts: rune_theme_opencode::FONTS, families: rune_theme_opencode::FAMILIES, ..AppSpec::new("Agenthail", (1440.0, 900.0), crate::init, crate::ui::view) };
    let mut rt = rune::App::new(spec).init(move || s).chrome(crate::ui::window::CHROME).headless_runtime((1440.0, 900.0), Env { system_dark: true, scale: 1.0 });
    for route in [agenthail_ui::nav::Route::home(), agenthail_ui::nav::Route::session("a")] {
        rt.update(|s, _| crate::over::nav::go(s, route.clone()));
        settled(&mut rt);
        assert_eq!(under_lights(&rt, crate::ui::window::CHROME), Vec::<String>::new(), "{route:?}");
    }
}
