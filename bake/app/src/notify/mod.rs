#[cfg(target_os = "macos")]
mod center;

use std::sync::Mutex;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::notify::{Command, Route, State as Status};
use feed::request::Response;
use feed::wake::Sender;
use rune_notify::Click;

use crate::App;
use crate::wake::channel;

#[cfg(target_os = "macos")]
const QUICK: Duration = Duration::from_millis(4500);
#[cfg(target_os = "macos")]
const ASKING: Duration = Duration::from_secs(120);
const CONNECTING: Duration = Duration::from_secs(30);

static CLICKS: Mutex<Vec<Click>> = Mutex::new(Vec::new());

enum Done {
    Answered,
    NotSent { session: String, text: String, key: String, error: feed::catalog::RespondError },
}

pub struct State {
    waiting: Vec<(Instant, Route)>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { waiting: Vec::new(), tx, rx }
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
            _ => failed(why.into()),
        };
    }
    let quick = || Instant::now() + QUICK;
    match command {
        Command::Status => printed(center::settings(quick())),
        Command::Request => printed(center::request(Instant::now() + ASKING)),
        Command::Settings => open_settings(),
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
        CLICKS.lock().unwrap_or_else(|e| e.into_inner()).push(click);
        crate::wake::poke();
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

fn act(s: &mut App, route: Route, at: Instant) {
    let tx = s.notify.tx.clone();
    let client = s.client.clone();
    match (route, client) {
        (Route::Nothing, _) => {}
        (Route::Open(session), _) => {
            rune_notify::bring_to_front();
            if let Some(session) = session {
                crate::over::open_session(s, &session);
            }
        }
        (route, None) if at.elapsed() < CONNECTING => s.notify.waiting.push((at, route)),
        (Route::Answer { session, request, text, .. }, None) => {
            post_failure(&session, &request, feed::notify::answer_failure(&feed::notice::refused("Agenthail couldn't reach its daemon.".into()), text.as_deref()));
        }
        (Route::Reply { session, text }, None) => {
            let _ = tx.send(Done::NotSent { session, text, key: feed::catalog::request_key(), error: feed::notice::refused("Agenthail couldn't reach its daemon.".into()) });
        }
        (Route::Answer { session, request, choice, text }, Some(client)) => {
            std::thread::spawn(move || {
                let response = Response { choices: vec![choice], message: text.clone().unwrap_or_default(), ..Default::default() };
                if let Err(error) = client.answer(&session, &request, &response) {
                    post_failure(&session, &request, feed::notify::answer_failure(&error, text.as_deref()));
                }
                let _ = tx.send(Done::Answered);
            });
        }
        (Route::Reply { session, text }, Some(client)) => {
            std::thread::spawn(move || {
                let key = feed::catalog::request_key();
                let sent = match feed::notice::reply_refusal(&client.session_row(&session)) {
                    Some(why) => Err(feed::notice::refused(why)),
                    None => client.send_keyed(&session, &text, &key),
                };
                if let Err(error) = sent {
                    if error.maybe_delivered {
                        post_failure(&session, &format!("reply-{session}"), feed::notify::reply_uncertain(&text));
                    }
                    let _ = tx.send(Done::NotSent { session, text, key, error });
                }
            });
        }
    }
}

pub fn tick(s: &mut App) -> bool {
    let mut changed = false;
    while let Ok(done) = s.notify.rx.try_recv() {
        match done {
            Done::Answered => {
                if let Some(client) = s.client.clone() {
                    crate::over::inbox::refresh(&client, &s.ov.inbox);
                }
            }
            Done::NotSent { session, text, key, error } => {
                let outcome_unknown = error.outcome_unknown();
                let unsent = crate::fresh(s, &session, text, Vec::new()).failed(false, error.maybe_delivered, error.answered, error.message);
                s.unsent.add(&session, feed::composer::Unsent { key, unanswered: false, outcome_unknown, ..unsent });
                rune_notify::bring_to_front();
                crate::over::open_session(s, &session);
                changed = true;
            }
        }
    }
    let now = Instant::now();
    let mut due: Vec<(Instant, Route)> = std::mem::take(&mut s.notify.waiting);
    due.extend(std::mem::take(&mut *CLICKS.lock().unwrap_or_else(|e| e.into_inner())).iter().map(|c| (now, route(c))));
    changed |= due.iter().any(|(at, _)| *at == now);
    for (at, route) in due {
        act(s, route, at);
    }
    changed
}
