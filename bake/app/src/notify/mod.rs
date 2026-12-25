#[cfg(target_os = "macos")]
mod center;
#[cfg(target_os = "macos")]
mod login;

use std::sync::Mutex;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::notify::{Command, Route, State as Status};
use feed::request::Response;
use feed::wake::Sender;
use rune_notify::Click;

use rune::Tx;

use crate::App;
use agenthail_ui::wake::channel;

#[cfg(target_os = "macos")]
const QUICK: Duration = Duration::from_millis(4500);
#[cfg(target_os = "macos")]
const ASKING: Duration = Duration::from_secs(120);
const HOST_KEY: &str = "host";
const CONNECTING: Duration = Duration::from_secs(30);

static CLICKS: Mutex<Vec<Click>> = Mutex::new(Vec::new());

pub struct State {
    waiting: Vec<(Instant, Route)>,
    replies: Vec<(String, String)>,
    refused: Vec<(String, String)>,
    asked: Option<(String, String)>,
    tx: Sender<String>,
    rx: Receiver<String>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { waiting: Vec::new(), replies: Vec::new(), refused: Vec::new(), asked: None, tx, rx }
    }
}

pub fn helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    Some(match feed::notify::command(&args)? {
        Ok(command) => run(command),
        Err(usage) => {
            eprintln!("{}", usage.0);
            64
        }
    })
}

fn printed(status: Status) -> i32 {
    println!("{}", status.line());
    i32::from(status.error.is_some())
}

fn failed(error: String) -> i32 {
    eprintln!("{error}");
    1
}

#[cfg(target_os = "macos")]
fn open_settings() -> i32 {
    let id = bundle_id();
    let [first, fallback] = feed::notify::SETTINGS_URLS;
    let opened = [format!("{first}{id}"), fallback.to_string()].iter().any(|url| std::process::Command::new("/usr/bin/open").arg(url).status().is_ok_and(|s| s.success()));
    if opened { 0 } else { failed("Unable to open macOS notification settings.".into()) }
}

#[cfg(target_os = "macos")]
fn bundle_id() -> String {
    objc2_foundation::NSBundle::mainBundle().bundleIdentifier().map(|id| id.to_string()).unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn run(command: Command) -> i32 {
    if !rune_notify::available() {
        let why = "This copy of Agenthail isn't an installed app, so it can't post notifications.";
        return match command {
            Command::Status | Command::Request => printed(Status::failed(false, why)),
            Command::Settings => open_settings(),
            Command::Service(action) => login::run(action),
            _ => failed(why.into()),
        };
    }
    let quick = || Instant::now() + QUICK;
    match command {
        Command::Status => printed(center::settings(quick())),
        Command::Request => printed(center::request(Instant::now() + ASKING)),
        Command::Settings => open_settings(),
        Command::Service(action) => login::run(action),
        Command::Withdraw(identifier) => center::withdraw(&identifier, quick()).map_or_else(failed, |()| 0),
        Command::Send(send) => {
            let post = feed::notify::post(&send, || format!("agenthail-{}", feed::catalog::request_key()));
            center::send(&post, quick()).map_or_else(failed, |()| 0)
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn run(command: Command) -> i32 {
    let why = "Desktop notifications come from the Agenthail app on macOS.";
    match command {
        Command::Status | Command::Request => printed(Status::failed(false, why)),
        _ => failed(why.into()),
    }
}

pub fn listen() {
    rune_notify::on_click(|click| {
        #[cfg(target_os = "macos")]
        if matches!(route(&click), Route::Open(_) | Route::Question { .. }) {
            center::activate();
        }
        CLICKS.lock().unwrap_or_else(|e| e.into_inner()).push(click);
        agenthail_ui::wake::poke();
    });
}

fn post_failure(session: &str, request: &str, body: String) {
    #[cfg(target_os = "macos")]
    if rune_notify::available()
        && let Err(error) = center::send(&feed::notify::failure_post(session, request, body), Instant::now() + QUICK)
    {
        eprintln!("agenthail: couldn't say an answer wasn't sent: {error}");
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (session, request, body);
}

fn route(click: &Click) -> Route {
    let input = click.action().and_then(|a| click.input(a));
    feed::notify::route(click.get(feed::notify::SESSION_KEY), click.get(feed::notify::REQUEST_KEY), click.action(), input)
}

fn show(s: &mut App, session: &str) -> crate::ui::window::Id {
    if s.windows.holds(session) {
        return crate::ui::window::show(s, session);
    }
    crate::menubar::front(s);
    crate::ui::window::within(s, crate::ui::window::MAIN, |s| crate::over::nav::go(s, agenthail_ui::nav::Route::session(session)));
    crate::ui::window::MAIN
}

fn current(s: &App, route: Route) -> Route {
    let now = |id: String| feed::composer::current(&s.rekeyed, &id).to_string();
    match route {
        Route::Answer { session, request, choice, text } => Route::Answer { session: now(session), request, choice, text },
        Route::Reply { session, text } => Route::Reply { session: now(session), text },
        Route::Question { session, request } => Route::Question { session: now(session), request },
        Route::Open(session) => Route::Open(session.map(now)),
        Route::Nothing => Route::Nothing,
    }
}

pub(crate) fn act(s: &mut App, route: Route, at: Instant, rx: &mut Tx) {
    let route = current(s, route);
    let tx = s.notify.tx.clone();
    let client = s.hosts.client().cloned();
    match (route, client) {
        (Route::Nothing, _) => {}
        (Route::Open(Some(session)), _) => {
            show(s, &session);
        }
        (Route::Question { session, request }, _) if crate::alerts::available() => {
            show(s, &session);
            s.notify.asked = Some((session, request));
        }
        (Route::Question { session, request }, _) => {
            s.asks.show(&session, &request);
            let w = show(s, &session);
            crate::ui::window::within(s, w, crate::over::nav::show_decisions);
        }
        (Route::Open(None), _) => crate::menubar::front(s),
        (route, None) if at.elapsed() < CONNECTING => s.notify.waiting.push((at, route)),
        (Route::Answer { session, request, text, .. }, None) => {
            post_failure(&session, &request, feed::notify::answer_failure(&feed::notice::refused("Agenthail couldn't reach its daemon.".into()), text.as_deref()));
        }
        (Route::Reply { session, text }, None) => {
            post_failure(&session, &format!("reply-{}", feed::catalog::request_key()), feed::notify::reply_refused("Agenthail couldn't reach its daemon.", &text));
            s.notify.refused.push((session.clone(), text));
            show(s, &session);
        }
        (Route::Answer { session, request, choice, text }, Some(client)) => {
            std::thread::spawn(move || {
                let response = Response { choices: vec![choice], message: text.clone().unwrap_or_default(), ..Default::default() };
                if let Err(error) = client.answer(&session, &request, &response) {
                    post_failure(&session, &request, feed::notify::answer_failure(&error, text.as_deref()));
                }
                let _ = tx.send(session);
            });
        }
        (Route::Reply { session, text }, Some(_)) => match crate::send_reply(s, &session, text.clone(), rx) {
            Ok(key) => s.notify.replies.push((session, key)),
            Err(why) => {
                post_failure(&session, &format!("reply-{}", feed::catalog::request_key()), feed::notify::reply_refused(&why, &text));
                s.notify.refused.push((session.clone(), text));
                show(s, &session);
            }
        },
    }
}

pub fn refused(s: &App, session: &str) -> Vec<(usize, String)> {
    s.notify.refused.iter().enumerate().filter(|(_, (id, _))| feed::composer::current(&s.rekeyed, id) == session).map(|(i, (_, words))| (i, words.clone())).collect()
}

pub fn every_refused(s: &App) -> Vec<(usize, String)> {
    s.notify.refused.iter().enumerate().map(|(i, (_, words))| (i, words.clone())).collect()
}

pub fn forget_refused(s: &mut App, index: usize) {
    if index < s.notify.refused.len() {
        s.notify.refused.remove(index);
    }
}

fn unsent_replies(s: &mut App) -> bool {
    let replies = std::mem::take(&mut s.notify.replies);
    let mut shown = false;
    for (session, key) in replies {
        let session = feed::composer::current(&s.rekeyed, &session).to_string();
        if s.unsent.list(&session).iter().any(|u| u.key == key) {
            show(s, &session);
            shown = true;
        } else if s.in_flight.get(&session).is_some_and(|list| list.iter().any(|u| u.key == key)) {
            s.notify.replies.push((session, key));
        }
    }
    shown
}

fn show_asked(s: &mut App) -> bool {
    let Some((session, request)) = s.notify.asked.take() else { return false };
    let session = feed::composer::current(&s.rekeyed, &session).to_string();
    if s.selected() != Some(session.as_str()) {
        return false;
    }
    if !s.requests.get(&session).is_some_and(|open| open.iter().any(|r| r.id == request && !crate::ui::answers::settled(s, &session, &r.id))) {
        s.notify.asked = Some((session, request));
        return false;
    }
    s.asks.show(&session, &request);
    crate::over::nav::show_decisions(s);
    true
}

fn arrive(s: &mut App, click: &Click) -> Route {
    let route = route(click);
    if !crate::pairing::on() || route == Route::Nothing {
        return route;
    }
    crate::settings::leave();
    crate::voice::leave();
    crate::pairing::close(s);
    crate::alerts::arrive(s, click.get(HOST_KEY), route)
}

pub fn tick(s: &mut App, rx: &mut Tx) -> bool {
    let mut changed = false;
    let answered: Vec<String> = s.notify.rx.try_iter().collect();
    for session in answered {
        crate::over::inbox::answered(s, &session);
    }
    changed |= unsent_replies(s);
    let now = Instant::now();
    let clicks = std::mem::take(&mut *CLICKS.lock().unwrap_or_else(|e| e.into_inner()));
    if !clicks.is_empty() && s.hosts.client().is_none() {
        std::thread::spawn(|| {
            std::thread::sleep(CONNECTING);
            agenthail_ui::wake::poke();
        });
    }
    let mut due: Vec<(Instant, Route)> = std::mem::take(&mut s.notify.waiting);
    for click in &clicks {
        let route = crate::ui::window::asked(s, |s| arrive(s, click));
        due.push((now, route));
    }
    let waited = due.len();
    for (at, route) in due {
        // One that waited for the daemon is no longer what the person is doing.
        if at == now {
            crate::ui::window::asked(s, |s| act(s, route, at, rx));
        } else {
            act(s, route, at, rx);
        }
    }
    changed |= show_asked(s);
    changed || !clicks.is_empty() || s.notify.waiting.len() != waited
}

#[cfg(test)]
#[path = "notify_tests.rs"]
mod tests;
