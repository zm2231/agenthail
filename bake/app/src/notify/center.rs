use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use block2::RcBlock;
use feed::notify::{Button, Category, Post, State, base_categories, kept_categories, request_of_category};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::NSString;

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const std::ffi::c_void;
    fn CFRunLoopRunInMode(mode: *const std::ffi::c_void, seconds: f64, return_after_source_handled: u8) -> i32;
}

const ALERT_AND_SOUND: usize = (1 << 1) | (1 << 2);
const AUTHENTICATION_REQUIRED: usize = 1 << 0;
const DESTRUCTIVE: usize = 1 << 1;

struct Owned(Retained<AnyObject>);

struct Slot<T>(Arc<(Mutex<Option<T>>, Condvar)>);

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Slot(self.0.clone())
    }
}

impl<T> Slot<T> {
    fn new() -> Self {
        Slot(Arc::new((Mutex::new(None), Condvar::new())))
    }

    fn put(&self, value: T) {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
        self.0.1.notify_all();
    }

    fn take(&self) -> Option<T> {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn wait(&self, deadline: Instant) -> Option<T> {
        let mut held = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        while held.is_none() && !left(deadline).is_zero() {
            held = self.0.1.wait_timeout(held, left(deadline)).unwrap_or_else(|e| e.into_inner()).0;
        }
        held.take()
    }
}

unsafe impl Send for Owned {}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

unsafe fn string(object: *mut AnyObject) -> Option<String> {
    if object.is_null() {
        return None;
    }
    let is_string: bool = unsafe { msg_send![object, isKindOfClass: class!(NSString)] };
    if !is_string {
        return None;
    }
    let utf8: *const std::ffi::c_char = unsafe { msg_send![object, UTF8String] };
    (!utf8.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(utf8) }.to_string_lossy().into_owned())
}

pub(super) unsafe fn described(error: *mut AnyObject) -> String {
    if error.is_null() {
        return "no error given".into();
    }
    unsafe { string(msg_send![error, localizedDescription]) }.unwrap_or_else(|| "unknown error".into())
}

fn center() -> *mut AnyObject {
    unsafe { msg_send![class!(UNUserNotificationCenter), currentNotificationCenter] }
}

fn array(items: &[Retained<AnyObject>]) -> Retained<AnyObject> {
    let pointers: Vec<*mut AnyObject> = items.iter().map(|i| Retained::as_ptr(i).cast_mut()).collect();
    unsafe { msg_send![class!(NSArray), arrayWithObjects: pointers.as_ptr(), count: pointers.len()] }
}

fn strings(items: &[&str]) -> Retained<AnyObject> {
    let made: Vec<Retained<AnyObject>> = items.iter().map(|s| Retained::into_super(Retained::into_super(ns(s)))).collect();
    array(&made)
}

fn left(deadline: Instant) -> std::time::Duration {
    deadline.saturating_duration_since(Instant::now())
}

pub fn settings(deadline: Instant) -> State {
    let rx = Slot::new();
    let tx = rx.clone();
    let done = RcBlock::new(move |settings: *mut AnyObject| {
        let state = if settings.is_null() {
            State::failed(true, "Notification settings were not returned.")
        } else {
            let (status, alert, sound): (isize, isize, isize) = unsafe { (msg_send![settings, authorizationStatus], msg_send![settings, alertSetting], msg_send![settings, soundSetting]) };
            State::from_settings(status, alert, sound)
        };
        tx.put(state);
    });
    let _: () = unsafe { msg_send![center(), getNotificationSettingsWithCompletionHandler: &*done] };
    rx.wait(deadline).unwrap_or_else(|| State::failed(true, "Notification settings timed out."))
}

pub fn request(deadline: Instant) -> State {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: Bool = msg_send![app, setActivationPolicy: 1isize];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
    }
    let rx = Slot::new();
    let tx = rx.clone();
    let done = RcBlock::new(move |_granted: Bool, error: *mut AnyObject| {
        tx.put((!error.is_null()).then(|| unsafe { described(error) }));
    });
    let _: () = unsafe { msg_send![center(), requestAuthorizationWithOptions: ALERT_AND_SOUND, completionHandler: &*done] };
    loop {
        match rx.take() {
            Some(Some(error)) => return State::failed(true, error),
            Some(None) => return settings(Instant::now() + std::time::Duration::from_secs(5)),
            None if left(deadline).is_zero() => return State::failed(true, "Notification permission request timed out."),
            None => unsafe {
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0);
            },
        }
    }
}

unsafe extern "C" {
    static _dispatch_main_q: std::ffi::c_void;
    fn dispatch_async_f(queue: *const std::ffi::c_void, context: *mut std::ffi::c_void, work: extern "C" fn(*mut std::ffi::c_void));
}

extern "C" fn activate_on_main(_: *mut std::ffi::c_void) {
    activate();
}

pub fn activate() {
    if objc2::MainThreadMarker::new().is_none() {
        unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), activate_on_main) };
        return;
    }
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let cooperative: bool = msg_send![app, respondsToSelector: objc2::sel!(activate)];
        if cooperative {
            let _: () = msg_send![app, activate];
        } else {
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
        }
    }
}

fn action(button: &Button) -> Retained<AnyObject> {
    let options = if button.authenticated { AUTHENTICATION_REQUIRED } else { 0 } | if button.destructive { DESTRUCTIVE } else { 0 };
    let (id, title) = (ns(&button.id), ns(&button.title));
    if button.text_input {
        let (send, placeholder) = (ns("Send"), ns("Message"));
        return unsafe { msg_send![class!(UNTextInputNotificationAction), actionWithIdentifier: &*id, title: &*title, options: options, textInputButtonTitle: &*send, textInputPlaceholder: &*placeholder] };
    }
    unsafe { msg_send![class!(UNNotificationAction), actionWithIdentifier: &*id, title: &*title, options: options] }
}

fn category(c: &Category) -> Retained<AnyObject> {
    let actions = array(&c.buttons.iter().map(action).collect::<Vec<_>>());
    let intents = array(&[]);
    let id = ns(&c.id);
    unsafe { msg_send![class!(UNNotificationCategory), categoryWithIdentifier: &*id, actions: &*actions, intentIdentifiers: &*intents, options: 0usize] }
}

fn registered(deadline: Instant) -> Result<Vec<(String, Owned)>, String> {
    let rx = Slot::new();
    let tx = rx.clone();
    let done = RcBlock::new(move |set: *mut AnyObject| {
        let mut out = Vec::new();
        if !set.is_null() {
            unsafe {
                let all: *mut AnyObject = msg_send![set, allObjects];
                let n: usize = msg_send![all, count];
                for i in 0..n {
                    let item: *mut AnyObject = msg_send![all, objectAtIndex: i];
                    if let (Some(id), Some(kept)) = (string(msg_send![item, identifier]), Retained::retain(item)) {
                        out.push((id, Owned(kept)));
                    }
                }
            }
        }
        tx.put(out);
    });
    let _: () = unsafe { msg_send![center(), getNotificationCategoriesWithCompletionHandler: &*done] };
    rx.wait(deadline).ok_or_else(|| "Notification categories timed out.".to_string())
}

fn shown_requests(deadline: Instant) -> Result<Vec<String>, String> {
    let rx = Slot::new();
    let tx = rx.clone();
    let done = RcBlock::new(move |list: *mut AnyObject| {
        let mut out: Vec<(f64, String)> = Vec::new();
        if !list.is_null() {
            unsafe {
                let key = ns(feed::notify::REQUEST_KEY);
                let n: usize = msg_send![list, count];
                for i in 0..n {
                    let item: *mut AnyObject = msg_send![list, objectAtIndex: i];
                    let date: *mut AnyObject = msg_send![item, date];
                    let at: f64 = if date.is_null() { 0.0 } else { msg_send![date, timeIntervalSinceReferenceDate] };
                    let request: *mut AnyObject = msg_send![item, request];
                    let content: *mut AnyObject = msg_send![request, content];
                    let info: *mut AnyObject = msg_send![content, userInfo];
                    if info.is_null() {
                        continue;
                    }
                    if let Some(id) = string(msg_send![info, objectForKey: &*key]) {
                        out.push((at, id));
                    }
                }
            }
        }
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        tx.put(out.into_iter().map(|(_, id)| id).collect::<Vec<_>>());
    });
    let _: () = unsafe { msg_send![center(), getDeliveredNotificationsWithCompletionHandler: &*done] };
    rx.wait(deadline).ok_or_else(|| "Delivered notifications timed out.".to_string())
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn register(adding: Option<&Category>, recent: &std::path::Path, deadline: Instant) -> Result<(), String> {
    let base: Vec<Retained<AnyObject>> = base_categories().iter().map(category).collect();
    let made = adding.map(category);
    let request = adding.and_then(|c| request_of_category(&c.id));
    for _ in 0..3 {
        let existing = registered(deadline)?;
        let shown = shown_requests(deadline)?;
        let lately = feed::notify::recent_requests(&std::fs::read_to_string(recent).unwrap_or_default(), now());
        let ids: Vec<String> = existing.iter().map(|(id, _)| id.clone()).collect();
        let kept = kept_categories(&ids, request, &lately, &shown);
        let mut all = base.clone();
        all.extend(existing.into_iter().filter(|(id, _)| kept.contains(id)).map(|(_, c)| c.0));
        all.extend(made.clone());
        let list = array(&all);
        unsafe {
            let set: Retained<AnyObject> = msg_send![class!(NSSet), setWithArray: &*list];
            let _: () = msg_send![center(), setNotificationCategories: &*set];
        }
        let Some(adding) = adding else { return Ok(()) };
        if registered(deadline)?.iter().any(|(id, _)| *id == adding.id) {
            return Ok(());
        }
    }
    Ok(())
}

fn content(post: &Post) -> Retained<AnyObject> {
    unsafe {
        let content: Retained<AnyObject> = msg_send![class!(UNMutableNotificationContent), new];
        let (title, body) = (ns(&post.title), ns(&post.body));
        let _: () = msg_send![&*content, setTitle: &*title];
        let _: () = msg_send![&*content, setBody: &*body];
        let keys: Vec<Retained<AnyObject>> = post.info.iter().map(|(k, _)| Retained::into_super(Retained::into_super(ns(k)))).collect();
        let values: Vec<Retained<AnyObject>> = post.info.iter().map(|(_, v)| Retained::into_super(Retained::into_super(ns(v)))).collect();
        let info: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionaryWithObjects: &*array(&values), forKeys: &*array(&keys)];
        let _: () = msg_send![&*content, setUserInfo: &*info];
        if let Some(category) = &post.category {
            let category = ns(category);
            let _: () = msg_send![&*content, setCategoryIdentifier: &*category];
        }
        if let Some(thread) = &post.thread {
            let thread = ns(thread);
            let _: () = msg_send![&*content, setThreadIdentifier: &*thread];
        }
        if post.sound {
            let sound: *mut AnyObject = msg_send![class!(UNNotificationSound), defaultSound];
            let _: () = msg_send![&*content, setSound: sound];
        }
        content
    }
}

struct Held(std::fs::File, std::path::PathBuf);

impl Drop for Held {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

fn hold(deadline: Instant) -> Result<Held, String> {
    use std::os::fd::AsRawFd;
    let id = objc2_foundation::NSBundle::mainBundle().bundleIdentifier().map(|id| id.to_string()).unwrap_or_default();
    let path = std::env::temp_dir().join(format!("{id}.notifications.lock"));
    let recent = std::env::temp_dir().join(format!("{id}.notifications.recent"));
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    loop {
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Held(file, recent));
        }
        if left(deadline).is_zero() {
            return Err("Another notification is still being posted.".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

pub fn send(post: &Post, deadline: Instant) -> Result<(), String> {
    let held = hold(deadline)?;
    register(post.adding.as_ref(), &held.1, deadline)?;
    if let Some(request) = post.adding.as_ref().and_then(|c| request_of_category(&c.id)) {
        let before = std::fs::read_to_string(&held.1).unwrap_or_default();
        let _ = std::fs::write(&held.1, feed::notify::note_recent(&before, request, now()));
    }
    let content = content(post);
    let id = ns(&post.identifier);
    let rx = Slot::new();
    let tx = rx.clone();
    let done = RcBlock::new(move |error: *mut AnyObject| {
        tx.put((!error.is_null()).then(|| unsafe { described(error) }));
    });
    unsafe {
        let request: Retained<AnyObject> = msg_send![class!(UNNotificationRequest), requestWithIdentifier: &*id, content: &*content, trigger: std::ptr::null::<AnyObject>()];
        let _: () = msg_send![center(), addNotificationRequest: &*request, withCompletionHandler: &*done];
    }
    match rx.wait(deadline) {
        Some(None) => Ok(()),
        Some(Some(error)) => Err(error),
        None => Err("Notification delivery timed out.".into()),
    }
}

pub fn withdraw(identifier: &str, deadline: Instant) -> Result<(), String> {
    let ids = strings(&[identifier]);
    unsafe {
        let _: () = msg_send![center(), removePendingNotificationRequestsWithIdentifiers: &*ids];
        let _: () = msg_send![center(), removeDeliveredNotificationsWithIdentifiers: &*ids];
    }
    shown_requests(deadline).map(drop)
}
