use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSPoint;
use wry::WebViewExtIOS;

pub fn stop(view: &wry::WebView) {
    let page = view.webview();
    unsafe { stop_in((&raw const *page).cast::<AnyObject>()) }
}

unsafe fn stop_in(view: *const AnyObject) {
    unsafe {
        if msg_send![view, isKindOfClass: class!(UIScrollView)] {
            let coasting: bool = msg_send![view, isDecelerating];
            if coasting {
                let at: NSPoint = msg_send![view, contentOffset];
                let _: () = msg_send![view, setContentOffset: at, animated: false];
            }
        }
        let inside: Retained<AnyObject> = msg_send![view, subviews];
        let count: usize = msg_send![&*inside, count];
        for i in 0..count {
            let child: Retained<AnyObject> = msg_send![&*inside, objectAtIndex: i];
            stop_in(&*child);
        }
    }
}
