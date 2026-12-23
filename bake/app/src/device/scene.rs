use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};
use objc2_foundation::NSString;

unsafe extern "C" {
    fn NSLog(format: &NSString, ...);
}

const CONNECTED: &str = "UISceneWillConnectNotification";
const MAIN_WINDOW: &str = "UIWindowSceneSessionRoleApplication";

// iOS remembers a window across app updates, and one left by a build with another
// window handler can come back with none, which leaves the screen black.
pub fn handle_every_window() {
    let connected = RcBlock::new(|note: NonNull<AnyObject>| {
        let scene: Option<Retained<AnyObject>> = unsafe { msg_send![note.as_ref(), object] };
        if let Some(scene) = scene {
            adopt(&scene);
        }
    });
    let (name, anything, now) = (NSString::from_str(CONNECTED), None::<&AnyObject>, None::<&AnyObject>);
    unsafe {
        let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
        let _: Retained<AnyObject> = msg_send![&*center, addObserverForName: &*name, object: anything, queue: now, usingBlock: &*connected];
    }
}

fn adopt(scene: &AnyObject) {
    let Some(handler) = AnyClass::get(c"RuneIosSceneDelegate") else { return };
    unsafe {
        let had: Option<Retained<AnyObject>> = msg_send![scene, delegate];
        let session: Option<Retained<AnyObject>> = msg_send![scene, session];
        let Some(session) = session else { return };
        let role: Option<Retained<NSString>> = msg_send![&*session, role];
        if had.is_some() || role.is_none_or(|r| r.to_string() != MAIN_WINDOW) {
            return;
        }
        let saved: Option<Retained<AnyObject>> = msg_send![&*session, configuration];
        let name: Option<Retained<NSString>> = saved.and_then(|c| msg_send![&*c, name]);
        let ours: Retained<AnyObject> = msg_send![handler, new];
        let options = None::<&AnyObject>;
        let _: () = msg_send![scene, setDelegate: &*ours];
        let _: () = msg_send![&*ours, scene: scene, willConnectToSession: &*session, options: options];
        let name = name.map_or("nothing".into(), |n| n.to_string().replace('%', "%%"));
        NSLog(&NSString::from_str(&format!("agenthail: a window came back without its handler; attached one (saved as {name})")));
    }
}
