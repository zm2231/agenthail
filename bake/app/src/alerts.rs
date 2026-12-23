use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime};

use agenthail_ui::wake;
use feed::computers::{self, Computer};
use feed::notify::Route;
use feed::push::{self, Failure, Handset, Permission, Tap};
use feed::wake::Sender;

use crate::App;

const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
const DENIED: &str = "Alerts are off for Agenthail in this phone's Settings app.";

#[derive(Clone, PartialEq)]
enum Goal {
    On(Computer, String),
    Off(Computer),
}

enum Done {
    Permission(Permission),
    Token(Result<String, String>),
    Settled(String, Result<(), Failure>),
}

struct Line {
    goal: Goal,
    running: bool,
    outcome: Option<Result<(), Failure>>,
    failures: usize,
    settled: SystemTime,
    again: Option<Instant>,
}

struct State {
    begun: bool,
    off: bool,
    permission: Option<Permission>,
    token: Option<String>,
    refused: Option<String>,
    lines: BTreeMap<String, Line>,
    revision: u64,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Default for State {
    fn default() -> State {
        let (tx, rx) = wake::channel();
        State { begun: false, off: false, permission: None, token: None, refused: None, lines: BTreeMap::new(), revision: 0, tx, rx }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static TOKENS: Mutex<Vec<Result<String, String>>> = Mutex::new(Vec::new());
static ON_SCREEN: Mutex<Vec<Tap>> = Mutex::new(Vec::new());

fn handset() -> Option<&'static dyn Handset> {
    feed::platform::current().handset()
}

fn with<T>(f: impl FnOnce(&mut State, &'static dyn Handset) -> T) -> Option<T> {
    let handset = handset()?;
    Some(STATE.with_borrow_mut(|a| f(a, handset)))
}

fn told(tx: &Sender<Done>) -> push::Answer {
    let tx = tx.clone();
    Box::new(move |permission| {
        let _ = tx.send(Done::Permission(permission));
    })
}

impl State {
    fn wanted(&self) -> bool {
        !self.off && self.permission == Some(Permission::Allowed)
    }

    fn goal(&self, computer: &Computer) -> Option<Goal> {
        match (&self.token, self.permission) {
            (_, None) => None,
            (Some(token), _) if self.wanted() => Some(Goal::On(computer.clone(), token.clone())),
            (None, _) if self.wanted() => None,
            _ => Some(Goal::Off(computer.clone())),
        }
    }

    fn take(&mut self, done: Done, handset: &'static dyn Handset) {
        match done {
            Done::Permission(permission) => {
                self.permission = Some(permission);
                if self.wanted() && self.token.is_none() {
                    handset.request_token();
                }
            }
            Done::Token(Ok(token)) => (self.token, self.refused) = (Some(token), None),
            Done::Token(Err(why)) => self.refused = Some(why),
            Done::Settled(host, outcome) => {
                let Some(line) = self.lines.get_mut(&host) else { return };
                (line.running, line.settled) = (false, SystemTime::now());
                line.failures = if outcome.is_ok() { 0 } else { line.failures + 1 };
                line.again = outcome.as_ref().err().and_then(|f| f.retry_in(line.failures)).map(|wait| Instant::now() + wait);
                line.outcome = Some(outcome);
            }
        }
        self.moved();
    }

    fn moved(&mut self) {
        self.revision += 1;
        wake::SETTINGS.ring();
    }

    fn settle(&mut self, handset: &'static dyn Handset) {
        let known = computers::with(|b| b.all().to_vec()).unwrap_or_default();
        let gone: Vec<String> = self.lines.iter().filter(|(host, line)| !line.running && !known.iter().any(|c| c.host_id == **host)).map(|(host, _)| host.clone()).collect();
        for host in gone {
            self.lines.remove(&host);
            let _ = handset.clear(&host);
            self.moved();
        }
        for computer in known {
            let Some(goal) = self.goal(&computer) else { continue };
            if let Some(line) = self.lines.get(&computer.host_id) {
                let due = line.again.is_some_and(|at| at <= Instant::now());
                if line.running || (line.goal == goal && !due) {
                    continue;
                }
            }
            let (failures, outcome) = self.lines.remove(&computer.host_id).filter(|line| line.goal == goal).map_or((0, None), |line| (line.failures, line.outcome));
            self.lines.insert(computer.host_id.clone(), Line { goal: goal.clone(), running: true, outcome, failures, settled: SystemTime::now(), again: None });
            self.moved();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let host = match &goal {
                    Goal::On(computer, _) | Goal::Off(computer) => computer.host_id.clone(),
                };
                let outcome = match &goal {
                    Goal::On(computer, token) => push::set_up(computer, token, handset),
                    Goal::Off(computer) => push::tear_down(computer, handset),
                };
                let _ = tx.send(Done::Settled(host, outcome));
            });
        }
    }
}

pub fn available() -> bool {
    handset().is_some()
}

pub fn token(answer: Result<String, String>) {
    TOKENS.lock().unwrap_or_else(|e| e.into_inner()).push(answer);
    wake::poke();
}

pub fn paired() {
    with(|a, handset| {
        if !a.off && !matches!(a.permission, Some(Permission::Denied | Permission::Allowed)) {
            handset.ask(told(&a.tx));
        }
        a.settle(handset);
    });
}

pub fn computers_changed() {
    with(|a, handset| a.settle(handset));
}

pub fn focused() {
    with(|a, handset| {
        let known = computers::with(|b| b.all().to_vec()).unwrap_or_default();
        std::thread::spawn(move || push::send_receipts(&known, handset));
        handset.permission(told(&a.tx));
        for line in a.lines.values_mut().filter(|line| !line.running) {
            let old = line.settled.elapsed().map_or(true, |since| since >= CHECK_EVERY);
            if old || matches!(line.outcome, Some(Err(_))) {
                (line.failures, line.again) = (0, Some(Instant::now()));
            }
        }
        if a.wanted() && a.refused.take().is_some() {
            handset.request_token();
            a.moved();
        }
        a.settle(handset);
    });
}

#[cfg(test)]
pub fn age(by: Duration) {
    STATE.with_borrow_mut(|a| a.lines.values_mut().for_each(|line| line.settled -= by));
}

pub fn turn(on: bool) {
    with(|a, handset| {
        a.off = !on;
        handset.set_turned_off(a.off);
        if on {
            handset.ask(told(&a.tx));
        }
        a.moved();
        a.settle(handset);
    });
}

pub fn open_settings() {
    if let Some(handset) = handset() {
        handset.open_settings();
    }
}

pub fn tick(s: &App) {
    with(|a, handset| {
        if !std::mem::replace(&mut a.begun, true) {
            a.off = handset.turned_off();
            handset.permission(told(&a.tx));
        }
        let tokens = std::mem::take(&mut *TOKENS.lock().unwrap_or_else(|e| e.into_inner()));
        let done: Vec<Done> = a.rx.try_iter().chain(tokens.into_iter().map(Done::Token)).collect();
        let due = a.lines.values().filter_map(|line| line.again).filter(|at| wake::due(*at)).count() > 0;
        if done.is_empty() && !due {
            return;
        }
        for done in done {
            a.take(done, handset);
        }
        a.settle(handset);
    });
    if handset().is_some() {
        *ON_SCREEN.lock().unwrap_or_else(|e| e.into_inner()) = on_screen(s);
    }
}

fn on_screen(s: &App) -> Vec<Tap> {
    match &s.pair.at {
        Some(at) if !s.ov.drawer.open && !crate::settings::visible() => crate::ui::window::shown_sessions(s).iter().map(|id| Tap::new(at, id)).collect(),
        _ => Vec::new(),
    }
}

pub fn is_on_screen(host: &str, session: &str) -> bool {
    let tap = Tap::new(host, session);
    ON_SCREEN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|shown| shown.is(&tap))
}

fn listed(s: &App, id: &str) -> bool {
    s.ov.d.session(id).is_some() || s.ov.list.listing.as_ref().is_some_and(|l| l.rows.contains_key(id))
}

pub fn arrive(s: &mut App, host: Option<&str>, route: Route) -> Route {
    if !crate::pairing::on() {
        return route;
    }
    let Some(at) = s.pair.at.clone() else { return Route::Nothing };
    let host = host.filter(|h| !h.is_empty());
    let mut place = |session: String| {
        let Some(host) = host else { return session };
        let tap = Tap::new(host, &session);
        let here = tap.from(&at);
        let reads = here == tap.session || (s.pair.down_since.is_none() && listed(s, &here));
        if reads || computers::with(|b| b.get(&tap.host).is_some()) != Some(true) {
            return here;
        }
        crate::pairing::switch::to(s, &tap.host);
        tap.session
    };
    match route {
        Route::Open(Some(session)) => Route::Open(Some(place(session))),
        Route::Question { session, request } => Route::Question { session: place(session), request },
        Route::Answer { session, .. } | Route::Reply { session, .. } => Route::Open(Some(place(session))),
        route => route,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub on: bool,
    pub denied: bool,
    pub said: String,
    pub problems: Vec<String>,
}

pub fn revision() -> u64 {
    STATE.with_borrow(|a| a.revision)
}

pub fn shown() -> Shown {
    STATE.with_borrow(|a| {
        let (on, denied) = (a.wanted(), a.permission == Some(Permission::Denied));
        let mut problems: Vec<String> = a.refused.iter().filter(|_| on).cloned().collect();
        problems.extend(a.lines.iter().filter(|(_, line)| !line.running && line.again.is_none()).filter_map(|(host, line)| {
            let failure = line.outcome.as_ref()?.as_ref().err()?;
            let name = crate::pairing::named(host);
            Some(match line.goal {
                Goal::On(..) => format!("{name}: {}", failure.message),
                Goal::Off(_) => format!("{name} may still send alerts here: {} Agenthail tries again each time you open it.", failure.message),
            })
        }));
        let settled = |line: &Line| matches!((&line.goal, &line.outcome), (Goal::On(..), Some(Ok(()))));
        let said = if denied {
            DENIED
        } else if a.permission.is_none() {
            "Checking…"
        } else if !on {
            "Off"
        } else if !problems.is_empty() {
            "Not working on every computer"
        } else if a.token.is_some() && a.lines.values().all(settled) {
            "On"
        } else {
            "Setting up…"
        };
        Shown { on, denied, said: said.into(), problems }
    })
}
