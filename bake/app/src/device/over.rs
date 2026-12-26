use std::cell::{Cell, RefCell};
use std::thread::LocalKey;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use rune::AppSpec;

use super::cover::{Cover, LOOK_AGAIN, Sheet, Standing, Step, next};
use super::settle::Settle;
use crate::settings::{self, Prefs, place::Place};
use crate::voice::touch::Running;
use crate::voice::{self, Win};

const OVER_FULL_SCREEN: isize = 5;
const DRAWN_BY: Duration = Duration::from_millis(50);

struct Screen {
    controller: RefCell<Option<Retained<AnyObject>>>,
    wanted: Cell<bool>,
}

impl Screen {
    const fn new() -> Self {
        Screen { controller: RefCell::new(None), wanted: Cell::new(false) }
    }

    fn made(&self) -> bool {
        self.controller.borrow().is_some()
    }

    fn controller(&self) -> Option<Retained<AnyObject>> {
        self.controller.borrow().clone()
    }
}

thread_local! {
    static SETTINGS: Screen = const { Screen::new() };
    static CALL: Screen = const { Screen::new() };
    static ARRANGING: Cell<bool> = const { Cell::new(false) };
    static SETTINGS_SETTLE: RefCell<Settle> = const { RefCell::new(Settle::new()) };
    static CALL_SETTLE: RefCell<Settle> = const { RefCell::new(Settle::new()) };
    static SETTINGS_STRIP: RefCell<Option<Running>> = const { RefCell::new(None) };
    static COVER: RefCell<Cover> = const { RefCell::new(Cover::new()) };
}

struct Over;

impl Place for Over {
    fn show(&self) {
        show(&SETTINGS);
    }

    fn hide(&self) {
        hide(&SETTINGS);
    }
}

pub fn show_call() {
    show(&CALL);
}

pub fn hide_call() {
    hide(&CALL);
}

fn show(screen: &'static LocalKey<Screen>) {
    screen.with(|s| s.wanted.set(true));
    arrange();
}

fn hide(screen: &'static LocalKey<Screen>) {
    screen.with(|s| s.wanted.set(false));
    COVER.with_borrow_mut(Cover::leaving);
    agenthail_ui::wake::poke();
    arrange_in(DRAWN_BY);
}

fn arrange_in(wait: Duration) {
    if ARRANGING.replace(true) {
        return;
    }
    let turn = || {
        ARRANGING.set(false);
        arrange();
    };
    let soon = DispatchTime::try_from(wait).unwrap_or(DispatchTime::NOW);
    if DispatchQueue::main().after(soon, turn).is_err() {
        DispatchQueue::main().exec_async(turn);
    }
}

// UIKit takes away everything above a screen it dismisses, and refuses to present while another screen moves.
fn arrange() {
    let screens = [&SETTINGS, &CALL];
    let sheets = screens.map(|screen| Sheet { wanted: screen.with(|s| s.wanted.get()), standing: stands(screen) });
    let done = match next(sheets) {
        Step::Rest => {
            COVER.with_borrow_mut(|c| c.at_rest(sheets, Instant::now()));
            agenthail_ui::wake::poke();
            true
        }
        Step::Wait => false,
        Step::Lower(at) => {
            dismiss(screens[at]);
            false
        }
        Step::Raise(at) => !present(screens[at]),
    };
    if !done {
        arrange_in(LOOK_AGAIN);
    }
}

pub(super) fn behind(changed: bool) -> (bool, Option<Instant>) {
    COVER.with_borrow_mut(|c| {
        let redraw = c.redraw(changed, Instant::now(), standing);
        (redraw, c.due())
    })
}

fn standing() -> Standing {
    let over = [&SETTINGS, &CALL].map(stands);
    [Standing::Over, Standing::Moving].into_iter().find(|s| over.contains(s)).unwrap_or(Standing::Absent)
}

fn stands(screen: &'static LocalKey<Screen>) -> Standing {
    let Some(controller) = screen.with(Screen::controller) else { return Standing::Absent };
    unsafe {
        let under: Option<Retained<AnyObject>> = msg_send![&*controller, presentingViewController];
        let coming: bool = msg_send![&*controller, isBeingPresented];
        let going: bool = msg_send![&*controller, isBeingDismissed];
        match under {
            None => Standing::Absent,
            Some(_) if coming || going => Standing::Moving,
            Some(_) => Standing::Over,
        }
    }
}

pub(super) fn hides_the_page() -> bool {
    COVER.with_borrow(Cover::hidden)
}

pub fn with_settings(then: fn()) {
    DispatchQueue::main().exec_async(move || {
        make_settings();
        then();
    });
}

pub fn with_call(then: impl FnOnce() + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        make_call();
        then();
    });
}

fn make_call() {
    if CALL.with(Screen::made) {
        return;
    }
    let spec = AppSpec::<Win> {
        poll: Some(|w, t, tx| {
            super::fold::watch_call();
            let changed = voice::poll(w, t, tx);
            CALL_SETTLE.with_borrow_mut(|settle| {
                let redraw = settle.redraw(changed, Instant::now());
                if let Some(at) = settle.due() {
                    w.wake.until(tx, at);
                }
                redraw
            })
        }),
        view: |w, cx| {
            if CALL_SETTLE.with_borrow_mut(|settle| settle.drawn(cx.a11y_active(), Instant::now())) {
                agenthail_ui::wake::VOICE.ring();
            }
            voice::view(w, cx)
        },
        ..voice::spec()
    };
    let app = rune::App::new(spec).srgb_blend(true).ambient_fps(crate::AMBIENT_FPS);
    let handle = app.handle();
    let Some(controller) = controller(unsafe { Retained::from_raw(rune::ios::view_app(app).cast()) }) else { return };
    CALL.with(|s| s.controller.replace(Some(controller)));
    super::scene::on("UISceneDidEnterBackgroundNotification", |_| voice::in_front(false));
    super::scene::on("UISceneWillEnterForegroundNotification", |_| voice::in_front(true));
    voice::keep(handle);
}

fn controller(view: Option<Retained<AnyObject>>) -> Option<Retained<AnyObject>> {
    let view = view?;
    unsafe {
        let controller: Retained<AnyObject> = msg_send![class!(UIViewController), new];
        let _: () = msg_send![&*controller, setView: &*view];
        let _: () = msg_send![&*controller, setModalPresentationStyle: OVER_FULL_SCREEN];
        Some(controller)
    }
}

fn make_settings() {
    if SETTINGS.with(Screen::made) {
        return;
    }
    let spec = AppSpec::<Prefs> {
        poll: Some(|s, t, tx| {
            super::fold::watch_settings();
            let strip = voice::strip();
            let moved = SETTINGS_STRIP.with_borrow(|drawn| *drawn != strip);
            let changed = settings::poll(s, t, tx) || moved;
            SETTINGS_SETTLE.with_borrow_mut(|w| {
                let redraw = w.redraw(changed, Instant::now());
                if let Some(at) = w.due() {
                    s.wake.until(tx, at);
                }
                redraw
            })
        }),
        view: |s, cx| {
            if SETTINGS_SETTLE.with_borrow_mut(|w| w.drawn(cx.a11y_active(), Instant::now())) {
                agenthail_ui::wake::SETTINGS.ring();
            }
            SETTINGS_STRIP.set(voice::strip());
            settings::view(s, cx)
        },
        ..settings::app()
    };
    let app = rune::App::new(spec).srgb_blend(true).ambient_fps(crate::AMBIENT_FPS);
    let handle = app.handle();
    let Some(controller) = controller(unsafe { Retained::from_raw(rune::ios::view_app(app).cast()) }) else { return };
    SETTINGS.with(|s| s.controller.replace(Some(controller)));
    settings::keep(handle, Over);
}

pub(super) fn settings_view() -> Option<Retained<AnyObject>> {
    view(&SETTINGS)
}

pub(super) fn call_view() -> Option<Retained<AnyObject>> {
    view(&CALL)
}

fn view(screen: &'static LocalKey<Screen>) -> Option<Retained<AnyObject>> {
    let controller = screen.with(Screen::controller)?;
    unsafe { msg_send![&*controller, view] }
}

fn present(screen: &'static LocalKey<Screen>) -> bool {
    let (Some(controller), Some(page)) = (screen.with(Screen::controller), super::fold::page()) else { return false };
    unsafe {
        let _: bool = msg_send![&*page, endEditing: true];
        let window: Option<Retained<AnyObject>> = msg_send![&*page, window];
        let Some(window) = window else { return false };
        let root: Option<Retained<AnyObject>> = msg_send![&*window, rootViewController];
        let Some(root) = root else { return false };
        let above: Option<Retained<AnyObject>> = msg_send![&*root, presentedViewController];
        let root = above.filter(|above| screens().any(|screen| std::ptr::eq(&**above, &*screen))).unwrap_or(root);
        let none: Option<&AnyObject> = None;
        let _: () = msg_send![&*root, presentViewController: &*controller, animated: true, completion: none];
    }
    COVER.with_borrow_mut(|c| c.covering(Instant::now()));
    agenthail_ui::wake::poke();
    true
}

fn screens() -> impl Iterator<Item = Retained<AnyObject>> {
    [&SETTINGS, &CALL].into_iter().filter_map(|screen| screen.with(Screen::controller))
}

fn dismiss(screen: &'static LocalKey<Screen>) {
    let Some(controller) = screen.with(Screen::controller) else { return };
    unsafe {
        let shown: Option<Retained<AnyObject>> = msg_send![&*controller, presentingViewController];
        let none: Option<&AnyObject> = None;
        if let Some(under) = shown {
            let _: () = msg_send![&*under, dismissViewControllerAnimated: true, completion: none];
        }
    }
}
