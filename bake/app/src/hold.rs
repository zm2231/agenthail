use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadMarker, class, msg_send};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use rune::NativeView;
use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};

const BORDERLESS: usize = 0;
const BUFFERED: usize = 2;

thread_local! {
    static HOLD: Option<Retained<AnyObject>> = make();
}

/// A covered window draws no frame, so Rune never hosts the slot; a never-shown window holds the view Rune hosts until it does.
pub fn in_window(slot: &NativeView) -> bool {
    if slot.in_window() {
        return true;
    }
    if MainThreadMarker::new().is_none() {
        return false;
    }
    let Ok(handle) = slot.window_handle() else { return false };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return false };
    HOLD.with(|hold| {
        let Some(window) = hold else { return };
        unsafe {
            let content: *mut AnyObject = msg_send![&**window, contentView];
            let Some(content) = content.as_ref() else { return };
            let inner: &AnyObject = appkit.ns_view.cast::<AnyObject>().as_ref();
            let Some(hosted) = parked(inner, |view| {
                let parent: *mut AnyObject = msg_send![view, superview];
                parent.as_ref()
            }) else {
                return;
            };
            let bounds: NSRect = msg_send![content, bounds];
            let _: () = msg_send![hosted, setFrame: bounds];
            let _: () = msg_send![hosted, setHidden: Bool::NO];
            let _: () = msg_send![inner, setFrame: bounds];
            let _: () = msg_send![content, addSubview: hosted];
        }
    });
    slot.in_window()
}

fn parked<'a, V: ?Sized>(inner: &'a V, parent: impl FnOnce(&'a V) -> Option<&'a V>) -> Option<&'a V> {
    parent(inner)
}

fn make() -> Option<Retained<AnyObject>> {
    MainThreadMarker::new()?;
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1024.0, 768.0));
    unsafe {
        let alloc: *mut AnyObject = msg_send![class!(NSWindow), alloc];
        let window: *mut AnyObject = msg_send![alloc, initWithContentRect: frame, styleMask: BORDERLESS, backing: BUFFERED, defer: Bool::YES];
        let window = Retained::from_raw(window)?;
        let _: () = msg_send![&*window, setReleasedWhenClosed: Bool::NO];
        let _: () = msg_send![&*window, setExcludedFromWindowsMenu: Bool::YES];
        Some(window)
    }
}

#[cfg(test)]
#[path = "hold_tests.rs"]
mod tests;
