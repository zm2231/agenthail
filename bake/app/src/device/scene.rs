use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, ffi, msg_send, sel};
use objc2_foundation::{NSArray, NSString};

unsafe extern "C" {
    fn NSLog(format: &NSString, ...);
}

const LAUNCHED: &str = "UIApplicationDidFinishLaunchingNotification";
const CONNECTED: &str = "UISceneWillConnectNotification";
const MAIN_WINDOW: &str = "UIWindowSceneSessionRoleApplication";
const SWIFTUI_WINDOW: &str = "SwiftUI.AppSceneDelegate";

// iOS remembers a window and the class that handled it across app updates, and
// never asks the new build about it. A window left by a build with another handler
// comes back with that handler, or with none if its class is missing: the screen
// stays black, and SwiftUI's handler crashes when the window is left. The saved
// class can't be changed, so SwiftUI's is made to build ours; `adopt` replaces any other.
pub fn handle_every_window() {
    on(LAUNCHED, |_| replace_saved_handlers());
    on(CONNECTED, |scene| adopt(scene));
}

pub(super) fn on(name: &str, act: fn(&AnyObject)) {
    let heard = RcBlock::new(move |note: NonNull<AnyObject>| {
        let about: Option<Retained<AnyObject>> = unsafe { msg_send![note.as_ref(), object] };
        if let Some(about) = about {
            act(&about);
        }
    });
    let (name, anything, now) = (NSString::from_str(name), None::<&AnyObject>, None::<&AnyObject>);
    unsafe {
        let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
        let _: Retained<AnyObject> = msg_send![&*center, addObserverForName: &*name, object: anything, queue: now, usingBlock: &*heard];
    }
}

fn ours() -> Option<&'static AnyClass> {
    AnyClass::get(c"RuneIosSceneDelegate")
}

fn is_main_window(session: &AnyObject) -> bool {
    let role: Option<Retained<NSString>> = unsafe { msg_send![session, role] };
    role.is_some_and(|r| r.to_string() == MAIN_WINDOW)
}

extern "C-unwind" fn make_ours(_: &AnyClass, _: Sel, _zone: *mut std::ffi::c_void) -> *mut AnyObject {
    match ours() {
        Some(handler) => unsafe { msg_send![handler, alloc] },
        None => std::ptr::null_mut(),
    }
}

fn replace_saved_handlers() {
    if ours().is_none() {
        return;
    }
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(UIApplication), sharedApplication];
        let sessions: Retained<AnyObject> = msg_send![&*app, openSessions];
        let sessions: Retained<NSArray<AnyObject>> = msg_send![&*sessions, allObjects];
        for session in sessions.iter().filter(|s| is_main_window(s)) {
            let saved: Option<Retained<AnyObject>> = msg_send![&*session, configuration];
            let class: Option<&'static AnyClass> = saved.and_then(|c| msg_send![&*c, delegateClass]);
            let Some(left) = class.filter(|c| c.name().to_bytes() == SWIFTUI_WINDOW.as_bytes()) else { continue };
            let Some(makes) = left.class_method(sel!(allocWithZone:)) else { continue };
            let make: extern "C-unwind" fn(&AnyClass, Sel, *mut std::ffi::c_void) -> *mut AnyObject = make_ours;
            let make: Imp = std::mem::transmute(make);
            let factory = std::ptr::from_ref(left.metaclass()).cast_mut();
            ffi::class_replaceMethod(factory, sel!(allocWithZone:), make, ffi::method_getTypeEncoding(makes));
            log(&format!("a window was saved with {left}; handling it here"));
        }
    }
}

fn adopt(scene: &AnyObject) {
    let Some(handler) = ours() else { return };
    unsafe {
        let had: Option<Retained<AnyObject>> = msg_send![scene, delegate];
        let session: Option<Retained<AnyObject>> = msg_send![scene, session];
        let Some(session) = session else { return };
        let is_ours = had.as_ref().is_some_and(|d| msg_send![&**d, isKindOfClass: handler]);
        if is_ours || !is_main_window(&session) {
            return;
        }
        let ours: Retained<AnyObject> = msg_send![handler, new];
        let options = None::<&AnyObject>;
        let _: () = msg_send![scene, setDelegate: &*ours];
        let _: () = msg_send![&*ours, scene: scene, willConnectToSession: &*session, options: options];
        let had = had.map_or("no handler".into(), |d| d.class().to_string());
        log(&format!("a window came back with {had}; attached ours"));
    }
}

fn log(what: &str) {
    unsafe { NSLog(&NSString::from_str(&format!("agenthail: {}", what.replace('%', "%%")))) };
}
