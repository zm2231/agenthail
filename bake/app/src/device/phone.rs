use std::cell::{OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Instant;

use feed::computers::{self, Keep};
use feed::connect::Problem;
use feed::platform::{Convert, Picked, Platform, SignInReturn};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSDictionary, NSString};
use rune::{AppHandle, AppSpec, Cx, El};

use agenthail_ui::{form, wake};

use super::keychain::Keychain;
use super::settle::Settle;
pub use super::camera::camera;
pub use super::over::{hide_call, show_call, with_call, with_settings};
pub use super::shutter::{take_photo, takes_photos};
use crate::{AMBIENT_FPS, App, init, link, on_focus, on_key, on_quit, poll, ui};

thread_local! {
    static HANDLE: OnceCell<AppHandle<App>> = const { OnceCell::new() };
    static SETTLE: RefCell<Settle> = const { RefCell::new(Settle::new()) };
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    if SETTLE.with_borrow_mut(|w| w.drawn(cx.a11y_active(), Instant::now())) {
        wake::poke();
    }
    super::veil::drew(s.secrets.showing());
    let page = ui::view(s, cx);
    if super::over::hides_the_page() { page.opacity(0.0) } else { page }
}

pub fn run() {
    form::follow_width();
    let _ = feed::platform::install(Box::new(Phone { name: device_name() }));
    super::blank::explain_a_blank_screen();
    super::scene::handle_every_window();
    super::veil::cover_secrets_when_left();
    crate::notify::listen();
    super::alerts::quiet_for_the_chat_on_screen();
    let unread = remember();
    let app = rune::App::new(AppSpec::<App> {
        poll: Some(|s, t, tx| {
            super::fold::watch();
            super::edge::keep_in_front();
            let changed = poll(s, t, tx) || super::veil::wants_a_frame();
            let (changed, due) = SETTLE.with_borrow_mut(|w| (w.redraw(changed, Instant::now()), w.due()));
            let (redraw, lands) = super::over::behind(changed);
            for at in due.into_iter().chain(lands) {
                s.wake.until(tx, at);
            }
            redraw
        }),
        on_key: Some(on_key),
        setup: Some(ui::attach::setup),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        ..AppSpec::new("Agenthail", (390.0, 844.0), init, view)
    })
    .turn_scope_with_key(ui::window::on_enter, ui::window::on_leave)
    .srgb_blend(true)
    .ambient_fps(AMBIENT_FPS)
    .on_quit(on_quit)
    .on_focus(on_focus)
    .on_open_url(link::on_open_url)
    .on_remote_notification_token(|_, answer, _| super::alerts::token(answer))
    .on_remote_notification(|_, payload, done, _| super::alerts::withdraw(&payload, done));
    wake::connect(&wake::MAIN, app.handle());
    HANDLE.with(|h| {
        let _ = h.set(app.handle());
    });
    if let Some(why) = unread {
        app.handle().update(move |s: &mut App, _| crate::pairing::unread(s, &why));
    }
    app.run();
}

fn remember() -> Option<String> {
    if cfg!(debug_assertions) && std::env::var_os("AGENTHAIL_API_URL").is_some() {
        return None;
    }
    let (list, unread) = match Keychain.all() {
        Ok(list) => (list, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    computers::open(list, crate::over::layout::computer().as_deref());
    unread
}

pub fn page_starts(x: f32) {
    super::edge::starts(f64::from(x));
}

pub fn in_window(slot: &rune::NativeView) -> bool {
    let shown = slot.in_window();
    if shown {
        super::edge::over_web_pages();
    }
    shown
}

pub(super) fn update(then: impl FnOnce(&mut App, &mut rune::Tx) + Send + 'static) {
    HANDLE.with(|h| {
        if let Some(handle) = h.get() {
            handle.update(then);
        }
    });
}

pub fn open_url(url: &str) {
    let url = url.to_string();
    update(move |s, tx| {
        if tx.open_url(&url).is_err() {
            crate::over::say_here(s, "That link couldn't be opened.".into());
        }
    });
}

pub fn open_settings(url: &str) {
    let app: Option<Retained<AnyObject>> = unsafe { msg_send![class!(UIApplication), sharedApplication] };
    let url: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSURL), URLWithString: &*NSString::from_str(url)] };
    let (Some(app), Some(url)) = (app, url) else { return };
    let options = NSDictionary::<AnyObject, AnyObject>::new();
    let done: Option<&block2::Block<dyn Fn(Bool)>> = None;
    let _: () = unsafe { msg_send![&*app, openURL: &*url, options: &*options, completionHandler: done] };
}

// Files opened from the app's own container never pass through Gatekeeper.
pub fn mark_downloaded(_: &Path) -> bool {
    true
}

fn device_name() -> String {
    let device: Option<Retained<AnyObject>> = unsafe { msg_send![class!(UIDevice), currentDevice] };
    let name: Option<Retained<NSString>> = device.and_then(|d| unsafe { msg_send![&*d, name] });
    name.map(|n| n.to_string()).unwrap_or_default()
}

struct Phone {
    name: String,
}

const ON_COMPUTER: &str = "Do this on the computer Agenthail runs on.";

impl Platform for Phone {
    fn read_picked(&self, path: &Path, most: u64) -> Result<Vec<u8>, Picked> {
        feed::platform::read_file(path, most)
    }

    fn convert_image(&self, input: &Path, to: Convert) -> Result<Vec<u8>, String> {
        super::convert::convert(input, to)
    }

    fn keep(&self) -> Option<&dyn Keep> {
        Some(&Keychain)
    }

    fn handset(&self) -> Option<&dyn feed::push::Handset> {
        Some(&super::alerts::Alerts)
    }

    fn device_class(&self) -> &'static str {
        "phone"
    }

    fn device_name(&self) -> String {
        self.name.clone()
    }

    fn local_socket(&self) -> Option<PathBuf> {
        None
    }

    fn restart_daemon(&self) -> Result<(), Problem> {
        Err(Problem::StartFailed(ON_COMPUTER.into()))
    }

    fn starts_daemon(&self) -> bool {
        false
    }

    fn sign_in_return(&self) -> Result<Box<dyn SignInReturn>, String> {
        Err(ON_COMPUTER.into())
    }
}
