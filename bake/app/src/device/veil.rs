use std::cell::RefCell;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use feed::look::gamma;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSRect;

use super::veiled::Veiled;

const LEFT: &str = "UISceneDidEnterBackgroundNotification";
const RETURNED: &str = "UISceneWillEnterForegroundNotification";
const FLEXIBLE_SIZE: usize = 1 << 1 | 1 << 4;
const ON_SCREEN_BY: Duration = Duration::from_millis(50);
const NO_LATER_THAN: Duration = Duration::from_secs(1);

thread_local! {
    static VEILED: RefCell<Veiled> = const { RefCell::new(Veiled::new()) };
    static VEIL: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

// iOS photographs the window for the app switcher as soon as these handlers return.
pub fn cover_secrets_when_left() {
    super::scene::on(LEFT, |_| {
        if VEILED.with_borrow_mut(|v| v.left(Instant::now())) {
            VEIL.set(cover());
        }
    });
    super::scene::on(RETURNED, |_| {
        if VEILED.with_borrow_mut(Veiled::returned) {
            agenthail_ui::wake::poke();
            lift_after(NO_LATER_THAN);
        }
    });
}

pub fn drew(secret: bool) {
    if VEILED.with_borrow_mut(|v| v.drew(secret, Instant::now())) {
        lift_after(ON_SCREEN_BY);
    }
}

pub fn wants_a_frame() -> bool {
    VEILED.with_borrow(Veiled::wants_a_frame)
}

fn lift_after(wait: Duration) {
    let then = DispatchTime::try_from(wait).unwrap_or(DispatchTime::NOW);
    if DispatchQueue::main().after(then, lift).is_err() {
        DispatchQueue::main().exec_async(lift);
    }
}

fn lift() {
    if VEILED.with_borrow_mut(Veiled::lift)
        && let Some(veil) = VEIL.take()
    {
        let _: () = unsafe { msg_send![&*veil, removeFromSuperview] };
    }
}

fn cover() -> Option<Retained<AnyObject>> {
    let page = super::fold::page()?;
    let ground = agenthail_ui::theme::ground();
    let [r, g, b] = [ground.r, ground.g, ground.b].map(|c| f64::from(gamma(c)));
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![&*page, window];
        let window = window?;
        let bounds: NSRect = msg_send![&*window, bounds];
        let made: *mut AnyObject = msg_send![class!(UIView), alloc];
        let veil: Retained<AnyObject> = Retained::from_raw(msg_send![made, initWithFrame: bounds])?;
        let colour: Retained<AnyObject> = msg_send![class!(UIColor), colorWithRed: r, green: g, blue: b, alpha: 1.0f64];
        let _: () = msg_send![&*veil, setBackgroundColor: &*colour];
        let _: () = msg_send![&*veil, setAutoresizingMask: FLEXIBLE_SIZE];
        let _: () = msg_send![&*window, addSubview: &*veil];
        Some(veil)
    }
}
