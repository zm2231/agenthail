use std::cell::RefCell;

use feed::derive::Target;
use feed::derive::menubar::{self, Link, MenuBar, More};
use rune::{AppHandle, MenuItem, Taskbar, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, WindowHandle};

use crate::App;
use crate::ui::keys::{self, MenuState};

const ICON: &[u8] = include_bytes!("../assets/menubar.png");
const WARNING: &[u8] = include_bytes!("../assets/menubar-warning.png");

#[derive(Default)]
pub struct Bar {
    tray: Option<Tray>,
    app: Option<AppHandle<App>>,
    shown: Option<(MenuBar, Link)>,
    keys: Option<(crate::ui::window::Id, MenuState)>,
    retried: Option<(crate::ui::window::Id, MenuState)>,
    warning: bool,
}

impl Bar {
    pub fn due(&self, status: &str) -> bool {
        self.shown.as_ref().is_none_or(|(_, link)| *link != Link::of(status))
    }
}

thread_local! {
    static WINDOW: RefCell<Option<(WindowHandle, Option<u32>)>> = const { RefCell::new(None) };
}

pub fn install(app: rune::App<App>) -> rune::App<App> {
    let app = app.on_window(|window| WINDOW.with_borrow_mut(|w| *w = Some((window.clone(), None))));
    if rune::is_headless() {
        return app;
    }
    let handle = app.handle();
    let own = handle.clone();
    handle.update(move |s, _| s.bar.app = Some(own));
    let picks = handle.clone();
    let spec = match icon(ICON) {
        Ok(icon) => TraySpec::new("com.agenthail.app", "Agenthail", icon).tooltip("Agenthail").menu(tray_items(&MenuBar::default(), Link::Connecting)).menu_on_primary_click(true),
        Err(error) => {
            eprintln!("agenthail: no menu bar icon: {error}");
            return app;
        }
    };
    match Tray::new(spec, move |event| on_event(&picks, event)) {
        Ok(tray) => {
            handle.update(move |s, _| s.bar.tray = Some(tray));
            app.keep_running()
        }
        Err(error) => {
            eprintln!("agenthail: no menu bar item: {error}");
            app
        }
    }
}

pub fn badge(s: &App) {
    WINDOW.with_borrow_mut(|w| {
        let Some((window, shown)) = w.as_mut() else { return };
        let (count, said) = menubar::badge(crate::over::needs_count(s).unwrap_or_default());
        if *shown != Some(count) {
            window.set_taskbar(Taskbar::new().badge(count, said));
            *shown = Some(count);
        }
    });
}

pub fn warn(s: &mut App) {
    let link = Link::of(&s.status);
    if let Some(tray) = &s.bar.tray
        && link.warns() != s.bar.warning
        && show_link(tray, link)
    {
        s.bar.warning = link.warns();
    }
}

pub fn refresh(s: &mut App) {
    let bar = MenuBar { needs_you: crate::over::needs_count(s), ..MenuBar::build(&s.ov.d, &s.ov.needs) };
    let link = Link::of(&s.status);
    if s.bar.shown.as_ref().is_some_and(|(b, l)| *b == bar && *l == link) {
        return;
    }
    if let Some(tray) = &s.bar.tray {
        tray.set_menu(tray_items(&bar, link));
    }
    s.bar.shown = Some((bar, link));
    s.bar.keys = None;
    s.bar.retried = None;
    sync_keys(s);
}

pub fn sync_keys(s: &mut App) {
    let w = s.windows.current();
    if w != s.windows.focused() {
        return;
    }
    let Some(app) = s.bar.app.clone() else { return };
    let errors = app.take_menu_errors();
    if !errors.is_empty() {
        eprintln!("agenthail: menu not installed: {errors:?}");
        if s.bar.keys.is_some() && s.bar.retried != s.bar.keys {
            s.bar.retried = s.bar.keys.take();
        }
    }
    let state = keys::menu_state(s);
    if s.bar.keys == Some((w, state)) {
        return;
    }
    let Some(items) = items(s, state) else { return };
    match app.set_menu(items) {
        Ok(()) => s.bar.keys = Some((w, state)),
        Err(error) => eprintln!("agenthail: menu not updated: {error:?}"),
    }
}

pub fn items(s: &App, state: MenuState) -> Option<Vec<MenuItem<App>>> {
    let (bar, ..) = s.bar.shown.as_ref()?;
    Some(dock_items(bar).into_iter().chain([crate::trace::menu_item()]).chain(keys::menu_items(state)).collect())
}

fn show_link(tray: &Tray, link: Link) -> bool {
    let (art, tip, said) = if link.warns() { (WARNING, link.label(), "Agenthail unavailable") } else { (ICON, "Agenthail", "Agenthail") };
    match icon(art).and_then(|i| tray.set_icon(i).map_err(|e| e.to_string())) {
        Ok(()) => {
            tray.set_tooltip(tip);
            tray.set_accessibility_label(said);
            true
        }
        Err(error) => {
            eprintln!("agenthail: menu bar icon not changed: {error}");
            false
        }
    }
}

const WAITING: &str = "● ";

fn tray_items(bar: &MenuBar, link: Link) -> Vec<TrayItem> {
    let mut items = vec![TrayItem::action("status", bar.status(link)).enabled(false), TrayItem::Separator];
    for (i, section) in bar.sections().into_iter().enumerate() {
        items.push(TrayItem::action(format!("section-{i}"), section.title).enabled(false));
        items.extend(section.rows.iter().map(|r| TrayItem::action(menubar::item_id(&r.target), if section.waits_on_you { format!("{WAITING}{}", r.label) } else { r.label.clone() })));
        items.extend(section.more.map(|m| TrayItem::action(m.id(), m.label())));
        items.push(TrayItem::Separator);
    }
    if !bar.usage.is_empty() {
        items.push(TrayItem::action("usage", "Usage").enabled(false));
        items.extend(bar.usage.iter().enumerate().map(|(i, line)| TrayItem::action(format!("usage-{i}"), line.clone()).enabled(false)));
        items.push(TrayItem::Separator);
    }
    items.extend([
        TrayItem::action("new-session", "New Chat"),
        TrayItem::action("open", "Open Agenthail"),
        TrayItem::action("talk", "Talk to Orchestrator…"),
        TrayItem::action("settings", "Settings…"),
        TrayItem::Separator,
        TrayItem::action("restart", "Restart Agenthail"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Agenthail"),
    ]);
    items
}

pub fn with_menus(app: rune::App<App>) -> rune::App<App> {
    keys::menu_items(MenuState::default()).into_iter().fold(app.menu_item(settings_item()).menu_item(crate::trace::menu_item()), rune::App::menu_item)
}

fn settings_item() -> MenuItem<App> {
    let shortcut = "cmd+comma".parse().expect("the Settings shortcut parses");
    MenuItem::new("Settings…", crate::settings::open_from_menu).id("settings").key_equivalent(shortcut)
}

fn dock_items(bar: &MenuBar) -> Vec<MenuItem<App>> {
    let mut items = vec![settings_item()];
    for (i, section) in bar.sections().into_iter().enumerate() {
        if i > 0 {
            items.push(MenuItem::separator().dock());
        }
        items.push(MenuItem::with_action(section.title, |_: &mut App, _| {}).id(format!("dock-section-{i}")).enabled(false).dock());
        for r in section.rows {
            let target = r.target.clone();
            items.push(MenuItem::with_action(r.label.clone(), move |s: &mut App, _| open_target(s, &target)).id(format!("dock-{}", menubar::item_id(&r.target))).dock());
        }
        if let Some(more) = section.more {
            items.push(MenuItem::with_action(more.label(), move |s: &mut App, _| open_more(s, more)).id(format!("dock-{}", more.id())).dock());
        }
    }
    items
}

fn open_more(s: &mut App, more: More) {
    front(s);
    crate::ui::window::within(s, crate::ui::window::MAIN, |s| match more {
        More::Needs(_) => crate::over::nav::go(s, agenthail_ui::nav::Route::home()),
        More::Working(_) => {
            s.ov.list.status = Some("working".into());
            crate::over::nav::go(s, crate::over::sessions::route());
        }
    });
}

fn open_target(s: &mut App, target: &Target) {
    front(s);
    crate::ui::window::within(s, crate::ui::window::MAIN, |s| crate::over::open_target(s, target));
}

pub fn front(s: &App) {
    if let Some(app) = &s.bar.app {
        app.open();
    } else if let Some((window, _)) = WINDOW.with_borrow(|w| w.clone()) {
        window.focus();
    }
}

fn on_event(app: &AppHandle<App>, event: TrayEvent) {
    match event {
        TrayEvent::Activate { token: Some(token) } => app.activate(token),
        TrayEvent::Activate { token: None } => app.open(),
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => app.open(),
            "quit" => app.quit(),
            "settings" => crate::settings::open(),
            "talk" => app.update(|_, _| crate::voice::open("", "")),
            "restart" => app.update(|s, _| crate::ui::connect::start_daemon(s)),
            "new-session" => {
                app.open();
                app.update(|s, tx| {
                    let prefill = crate::ui::new_session::prefill_for(s);
                    crate::ui::new_session::open(s, prefill, tx);
                });
            }
            More::NEEDS_ID | More::WORKING_ID => {
                let more = if id == More::NEEDS_ID { More::Needs(0) } else { More::Working(0) };
                app.open();
                app.update(move |s, _| open_more(s, more));
            }
            _ => {
                if let Some(target) = menubar::target_of(&id) {
                    app.open();
                    app.update(move |s, _| crate::over::open_target(s, &target));
                }
            }
        },
        _ => {}
    }
}

fn icon(art: &[u8]) -> Result<TrayIcon, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(art));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let (width, height) = (reader.info().width, reader.info().height);
    let mut buf = vec![0; width as usize * height as usize * 4];
    let frame = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let pixels = &buf[..frame.buffer_size()];
    let rgba: Vec<u8> = match frame.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => pixels.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => pixels.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        other => return Err(format!("unexpected colour type {other:?}")),
    };
    Ok(TrayIcon::rgba(width, height, rgba).template(true))
}

#[cfg(test)]
mod tests {
    use feed::derive::Target;
    use feed::derive::live::Overview;
    use feed::derive::menubar::{Link, MenuBar, Row};
    use rune::TrayItem;

    fn labels(items: &[TrayItem]) -> Vec<(String, bool)> {
        items
            .iter()
            .filter_map(|i| match i {
                TrayItem::Action { label, enabled, .. } => Some((label.clone(), *enabled)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_tray_menu_leads_with_what_needs_you_then_working_then_usage() {
        let row = |id: &str| Row { label: id.to_string(), target: Target::Session(id.to_string()) };
        let bar = MenuBar { needs_you: Some(6), needs: (0..5).map(|i| row(&format!("ask-{i}"))).collect(), working: vec![row("busy")], working_count: 1, recent: Vec::new(), usage: vec!["Claude wk 11% · resets in 3d 0h".into()] };
        let shown = labels(&super::tray_items(&bar, Link::Connected));
        let at = |label: &str| shown.iter().position(|(l, _)| l == label).unwrap_or_else(|| panic!("{label} is in {shown:?}"));
        assert_eq!(shown[0], ("Agenthail · 6 need you · 1 working".to_string(), false));
        assert!(at("Needs you (6)") < at("● ask-0") && at("● ask-4") < at("1 more…"), "{shown:?}");
        assert!(at("1 more…") < at("Working") && at("busy") < at("Usage"), "{shown:?}");
        assert_eq!(shown[at("Claude wk 11% · resets in 3d 0h")].1, false, "usage rows are read-only");
        assert!(at("Usage") < at("New Chat") && at("New Chat") < at("Quit Agenthail"));
    }

    #[test]
    fn the_menu_says_agenthail_is_down_as_soon_as_the_link_drops() {
        let mut s = crate::empty(Overview::default(), false);
        s.status = "live".into();
        assert!(s.bar.due(&s.status));
        super::refresh(&mut s);
        assert!(!s.bar.due(&s.status));
        crate::ui::connect::down(&mut s, feed::connect::Problem::NotRunning("connection refused".into()));
        assert!(s.bar.due(&s.status), "a dropped link rebuilds the menu even when nothing else changed");
        super::refresh(&mut s);
        let (_, link) = s.bar.shown.clone().unwrap();
        assert_eq!(link.label(), "Agenthail isn't running");
    }
}
