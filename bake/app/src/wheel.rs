use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Weak};

use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_foundation::NSPoint;

const SCROLL_WHEEL_MASK: u64 = 1 << 22;
const PHASE_BEGAN: u64 = 0x1;
const PHASE_MAY_BEGIN: u64 = 0x20;
const PHASE_DONE: u64 = 0x8 | 0x10;

#[derive(Default)]
pub struct Edges {
    generation: AtomicU64,
    bits: AtomicU8,
}

impl Edges {
    pub fn reset(&self, generation: u64) {
        self.bits.store(0, Ordering::Relaxed);
        self.generation.store(generation, Ordering::Relaxed);
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn set(&self, bits: u8) {
        self.bits.store(bits, Ordering::Relaxed);
    }

    fn get(&self) -> u8 {
        self.bits.load(Ordering::Relaxed)
    }
}

thread_local! {
    static PAGES: RefCell<HashMap<usize, Weak<Edges>>> = RefCell::new(HashMap::new());
    static LATCH: Cell<Option<To>> = const { Cell::new(None) };
}

pub fn watch(view: &wry::WebView, edges: &Arc<Edges>) {
    use wry::WebViewExtMacOS;
    let web = objc2::rc::Retained::as_ptr(&view.webview()) as usize;
    PAGES.with(|pages| {
        let mut pages = pages.borrow_mut();
        pages.retain(|_, edges| edges.strong_count() > 0);
        pages.insert(web, Arc::downgrade(edges));
    });
}

pub fn page_takes(edges: u8, dx: f64, dy: f64) -> bool {
    let bit = if dy.abs() >= dx.abs() {
        if dy > 0.0 { feed::views::EDGE_UP } else { feed::views::EDGE_DOWN }
    } else if dx > 0.0 {
        feed::views::EDGE_LEFT
    } else {
        feed::views::EDGE_RIGHT
    };
    edges & bit != 0
}

#[derive(Clone, Copy, PartialEq)]
enum To {
    Hit,
    Canvas,
}

fn target(window: *mut AnyObject, event: *mut AnyObject, dx: f64, dy: f64) -> To {
    let content: *mut AnyObject = unsafe { msg_send![window, contentView] };
    if content.is_null() {
        return To::Hit;
    }
    let frame: *mut AnyObject = unsafe { msg_send![content, superview] };
    let at: NSPoint = unsafe { msg_send![event, locationInWindow] };
    let local: NSPoint = unsafe { msg_send![frame, convertPoint: at, fromView: ptr::null_mut::<AnyObject>()] };
    let hit: *mut AnyObject = unsafe { msg_send![frame, hitTest: local] };
    if hit == content {
        return To::Canvas;
    }
    let mut view = hit;
    while !view.is_null() && view != content {
        if let Some(edges) = PAGES.with(|pages| pages.borrow().get(&(view as usize)).and_then(Weak::upgrade)) {
            return if page_takes(edges.get(), dx, dy) { To::Hit } else { To::Canvas };
        }
        view = unsafe { msg_send![view, superview] };
    }
    To::Hit
}

fn route(event: *mut AnyObject) -> *mut AnyObject {
    let window: *mut AnyObject = unsafe { msg_send![event, window] };
    if window.is_null() {
        return event;
    }
    let phase: u64 = unsafe { msg_send![event, phase] };
    let momentum: u64 = unsafe { msg_send![event, momentumPhase] };
    if momentum == 0 && phase & (PHASE_BEGAN | PHASE_MAY_BEGIN) != 0 {
        LATCH.set(None);
    }
    let dx: f64 = unsafe { msg_send![event, scrollingDeltaX] };
    let dy: f64 = unsafe { msg_send![event, scrollingDeltaY] };
    let gesture = phase != 0 || momentum != 0;
    if dx == 0.0 && dy == 0.0 && LATCH.get().is_none() {
        return event;
    }
    let to = match LATCH.get() {
        Some(to) if gesture => to,
        _ => {
            let to = target(window, event, dx, dy);
            if gesture {
                LATCH.set(Some(to));
            }
            to
        }
    };
    if momentum & PHASE_DONE != 0 {
        LATCH.set(None);
    }
    if to == To::Hit {
        return event;
    }
    let content: *mut AnyObject = unsafe { msg_send![window, contentView] };
    let _: () = unsafe { msg_send![content, scrollWheel: event] };
    ptr::null_mut()
}

pub fn install() {
    let handler = block2::RcBlock::new(|event: *mut AnyObject| -> *mut AnyObject {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route(event))).unwrap_or(event)
    });
    let monitor: *mut AnyObject = unsafe {
        msg_send![objc2::class!(NSEvent), addLocalMonitorForEventsMatchingMask: SCROLL_WHEEL_MASK, handler: &*handler]
    };
    let _: *mut AnyObject = unsafe { msg_send![monitor, retain] };
}

#[cfg(test)]
mod tests {
    use super::*;
    use feed::views::{EDGE_DOWN, EDGE_LEFT, EDGE_RIGHT, EDGE_UP};

    #[test]
    fn a_page_keeps_only_the_scrolls_it_can_still_make() {
        assert!(!page_takes(0, 0.0, -12.0));
        assert!(page_takes(EDGE_DOWN, 0.0, -12.0));
        assert!(!page_takes(EDGE_DOWN, 0.0, 12.0));
        assert!(page_takes(EDGE_UP, 1.0, 12.0));
        assert!(page_takes(EDGE_LEFT, 8.0, 2.0));
        assert!(!page_takes(EDGE_LEFT, -8.0, 2.0));
        assert!(page_takes(EDGE_RIGHT, -8.0, 2.0));
    }
}
