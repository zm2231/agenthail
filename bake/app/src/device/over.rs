use std::cell::RefCell;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use rune::AppSpec;

use super::cover::{Cover, Standing};
use super::settle::Settle;
use crate::settings::{self, Prefs, place::Place};

const OVER_FULL_SCREEN: isize = 5;
const DRAWN_BY: Duration = Duration::from_millis(50);

thread_local! {
    static SHOWN: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static SETTLE: RefCell<Settle> = const { RefCell::new(Settle::new()) };
    static COVER: RefCell<Cover> = const { RefCell::new(Cover::new()) };
}

struct Over;

impl Place for Over {
    fn show(&self) {
        present();
    }

    fn hide(&self) {
        COVER.with_borrow_mut(Cover::leaving);
        agenthail_ui::wake::poke();
        let soon = DispatchTime::try_from(DRAWN_BY).unwrap_or(DispatchTime::NOW);
        if DispatchQueue::main().after(soon, dismiss).is_err() {
            DispatchQueue::main().exec_async(dismiss);
        }
    }
}

pub(super) fn behind(changed: bool) -> (bool, Option<Instant>) {
    COVER.with_borrow_mut(|c| {
        let redraw = c.redraw(changed, Instant::now(), standing);
        (redraw, c.due())
    })
}

fn standing() -> Standing {
    let Some(controller) = SHOWN.with_borrow(Clone::clone) else { return Standing::Absent };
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
        make();
        then();
    });
}

fn make() {
    if SHOWN.with_borrow(Option::is_some) {
        return;
    }
    let spec = AppSpec::<Prefs> {
        poll: Some(|s, t, tx| {
            super::fold::watch_settings();
            let changed = settings::poll(s, t, tx);
            SETTLE.with_borrow_mut(|w| {
                let redraw = w.redraw(changed, Instant::now());
                if let Some(at) = w.due() {
                    s.wake.until(tx, at);
                }
                redraw
            })
        }),
        view: |s, cx| {
            if SETTLE.with_borrow_mut(|w| w.drawn(cx.a11y_active(), Instant::now())) {
                agenthail_ui::wake::SETTINGS.ring();
            }
            settings::view(s, cx)
        },
        ..settings::app()
    };
    let app = rune::App::new(spec).srgb_blend(true).ambient_fps(crate::AMBIENT_FPS);
    let handle = app.handle();
    let controller = unsafe {
        let Some(view): Option<Retained<AnyObject>> = Retained::from_raw(rune::ios::view_app(app).cast()) else { return };
        let controller: Retained<AnyObject> = msg_send![class!(UIViewController), new];
        let _: () = msg_send![&*controller, setView: &*view];
        let _: () = msg_send![&*controller, setModalPresentationStyle: OVER_FULL_SCREEN];
        controller
    };
    SHOWN.set(Some(controller));
    settings::keep(handle, Over);
}

pub(super) fn view() -> Option<Retained<AnyObject>> {
    let controller = SHOWN.with_borrow(Clone::clone)?;
    unsafe { msg_send![&*controller, view] }
}

fn present() {
    let (Some(controller), Some(page)) = (SHOWN.with_borrow(Clone::clone), super::fold::page()) else { return };
    unsafe {
        let _: bool = msg_send![&*page, endEditing: true];
        let shown: Option<Retained<AnyObject>> = msg_send![&*controller, presentingViewController];
        let window: Option<Retained<AnyObject>> = msg_send![&*page, window];
        let Some(window) = window.filter(|_| shown.is_none()) else { return };
        let root: Option<Retained<AnyObject>> = msg_send![&*window, rootViewController];
        let Some(root) = root else { return };
        let none: Option<&AnyObject> = None;
        let _: () = msg_send![&*root, presentViewController: &*controller, animated: true, completion: none];
    }
    COVER.with_borrow_mut(|c| c.covering(Instant::now()));
    agenthail_ui::wake::poke();
}

fn dismiss() {
    let Some(controller) = SHOWN.with_borrow(Clone::clone) else { return };
    unsafe {
        let shown: Option<Retained<AnyObject>> = msg_send![&*controller, presentingViewController];
        let none: Option<&AnyObject> = None;
        if let Some(under) = shown {
            let _: () = msg_send![&*under, dismissViewControllerAnimated: true, completion: none];
        }
    }
}
