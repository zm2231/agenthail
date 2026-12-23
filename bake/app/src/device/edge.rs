use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSPoint, NSRect, NSSize};

const WIDTH: f64 = 16.0;
const FLEXIBLE_HEIGHT: usize = 1 << 4;

thread_local! {
    static AT: Cell<f64> = const { Cell::new(0.0) };
    static STRIP: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

// A web page takes every touch on it. A plain view on top passes its touches up to the app's own view, which reads the edge swipe.
pub fn over_web_pages() {
    let Some(page) = super::fold::page() else { return };
    STRIP.with_borrow_mut(|strip| {
        if strip.is_none() {
            *strip = unsafe { add(&page) };
        }
    });
}

pub fn starts(x: f64) {
    if AT.replace(x) == x {
        return;
    }
    STRIP.with_borrow(|strip| {
        if let Some(strip) = strip {
            unsafe {
                let mut frame: NSRect = msg_send![&**strip, frame];
                frame.origin.x = x;
                let _: () = msg_send![&**strip, setFrame: frame];
            }
        }
    });
}

pub fn keep_in_front() {
    STRIP.with_borrow(|strip| {
        let Some(strip) = strip else { return };
        unsafe {
            let page: Option<Retained<AnyObject>> = msg_send![&**strip, superview];
            let Some(page) = page else { return };
            let all: Retained<AnyObject> = msg_send![&*page, subviews];
            let front: Option<Retained<AnyObject>> = msg_send![&*all, lastObject];
            if front.is_none_or(|f| !std::ptr::eq(&*f, &**strip)) {
                let _: () = msg_send![&*page, bringSubviewToFront: &**strip];
            }
        }
    });
}

unsafe fn add(page: &AnyObject) -> Option<Retained<AnyObject>> {
    unsafe {
        let bounds: NSRect = msg_send![page, bounds];
        let frame = NSRect::new(NSPoint::new(AT.get(), 0.0), NSSize::new(WIDTH, bounds.size.height));
        let made: *mut AnyObject = msg_send![class!(UIView), alloc];
        let strip: Retained<AnyObject> = Retained::from_raw(msg_send![made, initWithFrame: frame])?;
        let _: () = msg_send![&*strip, setAutoresizingMask: FLEXIBLE_HEIGHT];
        let _: () = msg_send![page, addSubview: &*strip];
        Some(strip)
    }
}
