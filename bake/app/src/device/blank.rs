use std::sync::atomic::{AtomicBool, Ordering};

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;
use rune::diagnostic::DiagnosticCode;

const ALERT: isize = 1;
const DEFAULT_ACTION: isize = 0;
const TITLE: &str = "Agenthail can't draw its screen";

pub fn explain_a_blank_screen() {
    static TOLD: AtomicBool = AtomicBool::new(false);
    rune::on_diagnostic(|seen| {
        if seen.code() == DiagnosticCode::SurfaceUnavailable && !TOLD.swap(true, Ordering::Relaxed) {
            let message = format!("Close Agenthail and open it again. If this comes back, send this message along: {}", seen.message());
            DispatchQueue::main().exec_async(move || tell(&message));
        }
    });
}

fn tell(message: &str) {
    let Some(root) = super::fold::controller() else { return };
    let (title, message, ok) = (NSString::from_str(TITLE), NSString::from_str(message), NSString::from_str("OK"));
    let nothing: Option<&block2::Block<dyn Fn(*mut AnyObject)>> = None;
    let done: Option<&block2::Block<dyn Fn()>> = None;
    unsafe {
        let alert: Retained<AnyObject> = msg_send![class!(UIAlertController), alertControllerWithTitle: &*title, message: &*message, preferredStyle: ALERT];
        let action: Retained<AnyObject> = msg_send![class!(UIAlertAction), actionWithTitle: &*ok, style: DEFAULT_ACTION, handler: nothing];
        let _: () = msg_send![&*alert, addAction: &*action];
        let _: () = msg_send![&*root, presentViewController: &*alert, animated: true, completion: done];
    }
}
