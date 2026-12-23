use std::cell::RefCell;
use std::thread::LocalKey;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use rune::AppSpec;

use super::cover::{Cover, Standing};
use super::settle::Settle;
use crate::settings::{self, Prefs, place::Place};
use crate::voice::touch::{Running, under_strip};
use crate::voice::{self, Win};

const OVER_FULL_SCREEN: isize = 5;
const DRAWN_BY: Duration = Duration::from_millis(50);

type Screen = RefCell<Option<Retained<AnyObject>>>;

thread_local! {
    static SETTINGS: Screen = const { RefCell::new(None) };
    static CALL: Screen = const { RefCell::new(None) };
    static SETTINGS_SETTLE: RefCell<Settle> = const { RefCell::new(Settle::new()) };
    static CALL_SETTLE: RefCell<Settle> = const { RefCell::new(Settle::new()) };
    static SETTINGS_STRIP: RefCell<Option<Running>> = const { RefCell::new(None) };
    static COVER: RefCell<Cover> = const { RefCell::new(Cover::new()) };
}

struct Over;

impl Place for Over {
    fn show(&self) {
        present(&SETTINGS);
    }

    fn hide(&self) {
        hide(|| dismiss(&SETTINGS));
    }
}

pub fn show_call() {
    present(&CALL);
}

pub fn hide_call() {
    hide(|| dismiss(&CALL));
}

fn hide(dismiss: fn()) {
    COVER.with_borrow_mut(Cover::leaving);
    agenthail_ui::wake::poke();
    let soon = DispatchTime::try_from(DRAWN_BY).unwrap_or(DispatchTime::NOW);
    if DispatchQueue::main().after(soon, dismiss).is_err() {
        DispatchQueue::main().exec_async(dismiss);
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
    let Some(controller) = screen.with_borrow(Clone::clone) else { return Standing::Absent };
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
    if CALL.with_borrow(Option::is_some) {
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
    CALL.set(Some(controller));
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
    if SETTINGS.with_borrow(Option::is_some) {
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
            let strip = voice::strip();
            let page = under_strip(strip.as_ref(), cx, |_| voice::open_running(), |cx| settings::view(s, cx));
            SETTINGS_STRIP.set(strip);
            page
        },
        ..settings::app()
    };
    let app = rune::App::new(spec).srgb_blend(true).ambient_fps(crate::AMBIENT_FPS);
    let handle = app.handle();
    let Some(controller) = controller(unsafe { Retained::from_raw(rune::ios::view_app(app).cast()) }) else { return };
    SETTINGS.set(Some(controller));
    settings::keep(handle, Over);
}

pub(super) fn settings_view() -> Option<Retained<AnyObject>> {
    view(&SETTINGS)
}

pub(super) fn call_view() -> Option<Retained<AnyObject>> {
    view(&CALL)
}

fn view(screen: &'static LocalKey<Screen>) -> Option<Retained<AnyObject>> {
    let controller = screen.with_borrow(Clone::clone)?;
    unsafe { msg_send![&*controller, view] }
}

fn present(screen: &'static LocalKey<Screen>) {
    let (Some(controller), Some(page)) = (screen.with_borrow(Clone::clone), super::fold::page()) else { return };
    unsafe {
        let _: bool = msg_send![&*page, endEditing: true];
        let shown: Option<Retained<AnyObject>> = msg_send![&*controller, presentingViewController];
        let window: Option<Retained<AnyObject>> = msg_send![&*page, window];
        let Some(window) = window.filter(|_| shown.is_none()) else { return };
        let root: Option<Retained<AnyObject>> = msg_send![&*window, rootViewController];
        let Some(root) = root else { return };
        let above: Option<Retained<AnyObject>> = msg_send![&*root, presentedViewController];
        let root = above.filter(|above| screens().any(|screen| std::ptr::eq(&**above, &*screen))).unwrap_or(root);
        let none: Option<&AnyObject> = None;
        let _: () = msg_send![&*root, presentViewController: &*controller, animated: true, completion: none];
    }
    COVER.with_borrow_mut(|c| c.covering(Instant::now()));
    agenthail_ui::wake::poke();
}

fn screens() -> impl Iterator<Item = Retained<AnyObject>> {
    [&SETTINGS, &CALL].into_iter().filter_map(|screen| screen.with_borrow(Clone::clone))
}

fn dismiss(screen: &'static LocalKey<Screen>) {
    let Some(controller) = screen.with_borrow(Clone::clone) else { return };
    unsafe {
        let shown: Option<Retained<AnyObject>> = msg_send![&*controller, presentingViewController];
        let none: Option<&AnyObject> = None;
        if let Some(under) = shown {
            let _: () = msg_send![&*under, dismissViewControllerAnimated: true, completion: none];
        }
    }
}
