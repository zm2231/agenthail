use std::path::Path;

use rune::{AppSpec, WindowOptions};

use agenthail_ui::wake;

use crate::{AMBIENT_FPS, App, args, hotkey, init, instance, link, menubar, notify, on_focus, on_key, on_quit, poll, settings, shell, ui, voice};

pub fn page_starts(_: f32) {}

pub fn run() {
    // An installer reopens the app with MAC_APP_QUIET set, to come back behind the app in front.
    let quiet = std::env::var_os("MAC_APP_QUIET").is_some();
    #[cfg(target_os = "macos")]
    rune_mac::launch();
    if let Some(code) = notify::helper() {
        std::process::exit(code);
    }
    if args().iter().any(|a| a == "--voice") {
        voice::run_alone(quiet);
        return;
    }
    if args().iter().any(|a| a == "--link-scheme") {
        println!("{}", link::SCHEME);
        return;
    }
    rune::url_schemes([link::SCHEME]);
    if !rune::single_instance(link::INSTANCE) || !instance::only_copy(link::LOCK, quiet) {
        return;
    }
    super::core::keep();
    notify::listen();
    #[cfg(target_os = "macos")]
    crate::wheel::install();
    let main = rune::App::new(AppSpec::<App> {
        poll: Some(poll),
        on_key: Some(on_key),
        setup: Some(ui::attach::setup),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        min_size: Some(shell::onscreen::MIN_SIZE),
        ..AppSpec::new("Agenthail", (1440.0, 900.0), init, ui::view)
    });
    let mut app = main
        .turn_scope_with_key(ui::window::on_enter, ui::window::on_leave)
        .chrome(ui::window::CHROME)
        .window_options(WindowOptions::default().transparent(true).resizable(true).visible(true))
        .srgb_blend(true)
        .ambient_fps(AMBIENT_FPS)
        .on_quit(on_quit)
        .on_focus(on_focus)
        .on_window(shell::onscreen::watch)
        .on_displays(|_, _| shell::onscreen::refit())
        .on_open_url(link::on_open_url);
    wake::connect(&wake::MAIN, app.handle());
    hotkey::keep(app.handle());
    app.handle().update(|_, _| hotkey::sync());
    let mut prefs = settings::spec();
    prefs.options = WindowOptions::default().visible(false).resizable(true);
    let (handle, window) = app.window(prefs);
    settings::keep(handle, window);
    if quiet {
        app = app.open_inactive();
    }
    menubar::install(menubar::with_menus(app)).run();
}

pub fn with_settings(then: fn()) {
    then();
}

#[cfg(not(test))]
pub fn open_url(url: &str) {
    let _ = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(url).spawn();
}

pub fn open_settings(url: &str) {
    if url.starts_with("x-apple.systempreferences:") {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
}

pub fn mark_downloaded(file: &Path) -> bool {
    let stamp = format!("0081;{:08x};Agenthail;", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default());
    std::process::Command::new("/usr/bin/xattr").args(["-w", "com.apple.quarantine", &stamp]).arg(file).status().is_ok_and(|s| s.success())
}

pub fn takes_photos() -> bool {
    false
}

pub fn take_photo(_: super::Taken) {}

pub fn camera(_: &rune::NativeView, _: super::Seen) -> Option<Box<dyn std::any::Any>> {
    None
}

#[cfg(target_os = "macos")]
pub use crate::hold::in_window;
