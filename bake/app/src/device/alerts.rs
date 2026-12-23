use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use block2::{Block, RcBlock};
use feed::push::{Answer, Attestation, Handset, Permission};
use objc2::ffi::class_replaceMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSArray, NSBundle, NSData, NSDictionary, NSError, NSString};
use rune::{RemoteNotificationCompletion, RemoteNotificationFetchResult};

use super::keychain;

const ENVIRONMENT_KEY: &str = "AgenthailAPNSEnvironment";
const TURNED_OFF: &str = "notificationsTurnedOff";
const UNSUPPORTED: &str = "This phone can't prove to the notification service that Agenthail is genuine.";
const PATIENCE: Duration = Duration::from_secs(30);
const BADGE: usize = 1;
const BADGE_SOUND_LIST_BANNER: usize = 1 | 2 | 8 | 16;

#[link(name = "DeviceCheck", kind = "framework")]
unsafe extern "C" {}

unsafe extern "C" {
    fn CC_SHA256(data: *const c_void, len: u32, digest: *mut u8) -> *mut u8;
}

pub struct Alerts;

fn account(host: &str) -> String {
    format!("push:{host}")
}

fn told(permission: rune_notify::Permission) -> Permission {
    use rune_notify::Permission as Said;
    match permission {
        Said::Allowed | Said::Provisional => Permission::Allowed,
        Said::Denied => Permission::Denied,
        _ => Permission::NotAsked,
    }
}

fn defaults() -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] }
}

fn wait<T>(answers: Receiver<Result<T, String>>) -> Result<T, String> {
    answers.recv_timeout(PATIENCE).unwrap_or_else(|_| Err("Apple didn't answer in time.".into()))
}

fn answered<T, U>(value: *mut T, error: *mut NSError, read: impl FnOnce(&T) -> U) -> Result<U, String> {
    match (unsafe { value.as_ref() }, unsafe { error.as_ref() }) {
        (Some(value), _) => Ok(read(value)),
        (None, Some(error)) => Err(format!("Apple couldn't confirm this app: {}", error.localizedDescription())),
        (None, None) => Err("Apple couldn't confirm this app.".into()),
    }
}

impl Handset for Alerts {
    fn saved(&self, host: &str) -> Result<Option<String>, String> {
        keychain::read(&account(host))
    }

    fn save(&self, host: &str, entry: &str) -> Result<(), String> {
        keychain::write(&account(host), entry)
    }

    fn clear(&self, host: &str) -> Result<(), String> {
        keychain::delete(&account(host))
    }

    fn kept(&self) -> Result<Vec<Vec<u8>>, String> {
        keychain::values()
    }

    fn drop_receipt(&self, account: &str) {
        if let Err(why) = keychain::delete(account) {
            eprintln!("agenthail: couldn't remove a sent confirmation: {why}");
        }
    }

    fn attest(&self, challenge: &[u8]) -> Result<Attestation, String> {
        let mut digest = [0u8; 32];
        unsafe { CC_SHA256(challenge.as_ptr().cast(), challenge.len() as u32, digest.as_mut_ptr()) };
        let service: Retained<AnyObject> = unsafe { msg_send![class!(DCAppAttestService), sharedService] };
        let supported: bool = unsafe { msg_send![&*service, isSupported] };
        if !supported {
            return Err(UNSUPPORTED.into());
        }
        let (tx, rx) = agenthail_ui::wake::channel();
        let made = RcBlock::new(move |key: *mut NSString, error: *mut NSError| {
            let _ = tx.send(answered(key, error, NSString::to_string));
        });
        let _: () = unsafe { msg_send![&*service, generateKeyWithCompletionHandler: &*made] };
        let key = wait(rx)?;
        let (tx, rx) = agenthail_ui::wake::channel();
        let proved = RcBlock::new(move |statement: *mut NSData, error: *mut NSError| {
            let _ = tx.send(answered(statement, error, NSData::to_vec));
        });
        let _: () = unsafe { msg_send![&*service, attestKey: &*NSString::from_str(&key), clientDataHash: &*NSData::with_bytes(&digest), completionHandler: &*proved] };
        Ok(Attestation { key, statement: wait(rx)? })
    }

    fn environment(&self) -> String {
        let named = NSBundle::mainBundle().objectForInfoDictionaryKey(&NSString::from_str(ENVIRONMENT_KEY)).and_then(|v| v.downcast::<NSString>().ok());
        named.map_or_else(|| "sandbox".into(), |name| name.to_string())
    }

    fn turned_off(&self) -> bool {
        unsafe { msg_send![&*defaults(), boolForKey: &*NSString::from_str(TURNED_OFF)] }
    }

    fn set_turned_off(&self, off: bool) {
        unsafe { msg_send![&*defaults(), setBool: off, forKey: &*NSString::from_str(TURNED_OFF)] }
    }

    fn permission(&self, answer: Answer) {
        rune_notify::permission(move |now| answer(told(now)));
    }

    fn ask(&self, answer: Answer) {
        rune_notify::request_permission(move |now| answer(told(now)));
    }

    fn request_token(&self) {
        rune::ios::register_remote_notifications();
    }

    fn open_settings(&self) {
        if let Err(why) = rune_notify::open_settings() {
            eprintln!("agenthail: couldn't open notification settings: {why}");
        }
    }
}

pub fn token(answer: Result<Vec<u8>, String>) {
    crate::alerts::token(answer.map(|bytes| bytes.iter().map(|b| format!("{b:02x}")).collect()));
}

fn field(info: &AnyObject, key: &str) -> Option<String> {
    let value: Option<Retained<AnyObject>> = unsafe { msg_send![info, objectForKey: &*NSString::from_str(key)] };
    value?.downcast::<NSString>().ok().map(|text| text.to_string()).filter(|text| !text.is_empty())
}

unsafe fn details(notification: &AnyObject) -> (Retained<NSString>, Retained<NSDictionary>) {
    unsafe {
        let request: Retained<AnyObject> = msg_send![notification, request];
        let content: Retained<AnyObject> = msg_send![&*request, content];
        (msg_send![&*request, identifier], msg_send![&*content, userInfo])
    }
}

pub fn quiet_for_the_chat_on_screen() {
    let Some(class) = AnyClass::get(c"RuneIosNotificationDelegate") else {
        eprintln!("agenthail: alerts can't be shown while the app is open");
        return;
    };
    let present: extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &AnyObject, &Block<dyn Fn(usize)>) = present;
    unsafe {
        let present: Imp = std::mem::transmute(present);
        class_replaceMethod(std::ptr::from_ref(class).cast_mut(), sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:), present, c"v@:@@@?".as_ptr());
    }
}

extern "C-unwind" fn present(_: &AnyObject, _: Sel, _: &AnyObject, notification: &AnyObject, done: &Block<dyn Fn(usize)>) {
    let (_, info) = unsafe { details(notification) };
    let open = match (field(&info, "host"), field(&info, "sessionId")) {
        (Some(host), Some(session)) => crate::alerts::is_on_screen(&host, &session),
        _ => false,
    };
    done.call((if open { BADGE } else { BADGE_SOUND_LIST_BANNER },));
}

pub fn withdraw(payload: &str, done: RemoteNotificationCompletion) {
    let asked: serde_json::Value = serde_json::from_str(payload).unwrap_or_default();
    let named = |key: &str| asked[key].as_str().filter(|v| !v.is_empty()).map(str::to_string);
    let (Some(key), Some(host)) = (named("withdraw"), named("host")) else { return };
    let done = std::sync::Mutex::new(Some(done));
    let found = RcBlock::new(move |shown: NonNull<NSArray<AnyObject>>| {
        let answered: Vec<Retained<NSString>> = unsafe { shown.as_ref() }
            .iter()
            .map(|notification| unsafe { details(&notification) })
            .filter(|(id, info)| field(info, "host").as_deref() == Some(&host) && (id.to_string() == key || field(info, "collapseId").as_deref() == Some(&key)))
            .map(|(id, _)| id)
            .collect();
        let result = if answered.is_empty() { RemoteNotificationFetchResult::NoData } else { RemoteNotificationFetchResult::NewData };
        unsafe {
            let center: Retained<AnyObject> = msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
            let _: () = msg_send![&*center, removeDeliveredNotificationsWithIdentifiers: &*NSArray::from_retained_slice(&answered)];
        }
        if let Some(done) = done.lock().unwrap_or_else(|e| e.into_inner()).take() {
            done.finish(result);
        }
    });
    unsafe {
        let center: Retained<AnyObject> = msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
        let _: () = msg_send![&*center, getDeliveredNotificationsWithCompletionHandler: &*found];
    }
}
