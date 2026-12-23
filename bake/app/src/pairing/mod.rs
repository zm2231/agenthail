use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use agenthail_ui::wake;
use feed::computers::{self, Computer, Invite, Member, Refusal, Standing};
use feed::connect::Problem;
use rune::{ClipboardContent, NativeView, TextEdit, Tx};

use crate::{App, Bg};

mod join;
pub mod switch;
pub mod view;

const GRACE: Duration = Duration::from_secs(6);
const AGAIN: Duration = Duration::from_secs(15);
const ASLEEP: Duration = Duration::from_secs(60);

pub enum Done {
    Paired(Result<Computer, Refusal>),
    Members(Vec<Member>),
    Joining(String, Joining),
    Checked(Vec<(Computer, Standing)>),
    Seen(Result<String, String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Joining {
    Now,
    Joined,
    Asleep,
    Refused(String),
}

pub struct Pairing {
    pub at: Option<String>,
    link: TextEdit,
    invite: Option<Invite>,
    adding: bool,
    error: Option<String>,
    sheet: bool,
    code: bool,
    back: bool,
    scan: Option<Scan>,
    members: Option<Vec<Member>>,
    joining: BTreeMap<String, Joining>,
    standing: BTreeMap<String, Standing>,
    poke: Option<Sender<()>>,
    poked: Option<Instant>,
    pub down_since: Option<Instant>,
    checking: bool,
    checked: Option<Instant>,
    removed_by: Option<String>,
    left: Option<String>,
}

struct Scan {
    slot: NativeView,
    _camera: Box<dyn Any>,
}

impl Default for Pairing {
    fn default() -> Pairing {
        Pairing {
            at: computers::current().map(|c| c.host_id),
            link: TextEdit::new(""),
            invite: None,
            adding: false,
            error: None,
            sheet: false,
            code: false,
            back: false,
            scan: None,
            members: None,
            joining: BTreeMap::new(),
            standing: BTreeMap::new(),
            poke: None,
            poked: None,
            down_since: None,
            checking: false,
            checked: None,
            removed_by: None,
            left: None,
        }
    }
}

pub fn on() -> bool {
    computers::with(|_| ()).is_some()
}

pub fn unpaired() -> bool {
    computers::with(|b| b.current().is_none()) == Some(true)
}

thread_local! {
    static ANSWERS_AS: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn answers_as(name: &str) {
    if agenthail_ui::form::follows_width() && !name.is_empty() {
        ANSWERS_AS.set(name.to_string());
    }
}

#[cfg(target_os = "ios")]
pub fn shown() -> (String, String) {
    (computers::with(|b| b.current().map(|c| c.host_id.clone())).flatten().unwrap_or_default(), here())
}

pub fn here() -> String {
    computers::with(|b| b.current().map(|c| c.host_name.clone())).flatten().or_else(|| Some(ANSWERS_AS.with_borrow(String::clone)).filter(|name| !name.is_empty())).unwrap_or_else(|| "this computer".into())
}

static SAVING: Mutex<()> = Mutex::new(());

pub fn named(host_id: &str) -> String {
    computers::with(|b| b.get(host_id).map(|c| c.host_name.clone())).flatten().unwrap_or_else(|| host_id.to_string())
}

const LOOPBACK: bool = cfg!(debug_assertions);

pub fn offered(s: &mut App, link: &str) {
    if s.pair.adding {
        return;
    }
    s.pair.scan = None;
    match Invite::parse(link, LOOPBACK) {
        Ok(invite) => (s.pair.invite, s.pair.error) = (Some(invite), None),
        Err(why) => (s.pair.invite, s.pair.error) = (None, Some(why)),
    }
    (s.pair.sheet, s.pair.code) = (!unpaired(), true);
}

fn scan(s: &mut App) {
    s.pair.error = None;
    let (slot, out) = (NativeView::new(), s.outbox.clone());
    let seen = Arc::new(move |code| {
        let _ = out.send(Bg::Pairing(Done::Seen(code)));
    });
    match crate::device::camera(&slot, seen) {
        Some(camera) => s.pair.scan = Some(Scan { slot, _camera: camera }),
        None => s.pair.error = Some("The camera couldn't be opened. Paste the pairing link instead.".into()),
    }
}

fn stop_scan(s: &mut App) {
    s.pair.scan = None;
}

#[cfg(target_os = "ios")]
pub fn unread(s: &mut App, why: &str) {
    s.pair.error = Some(format!("This phone couldn't read its saved computers: {why}. Close Agenthail and open it again."));
}

fn paste(_: &mut App, tx: &mut Tx) {
    tx.read_clipboard(|s: &mut App, content: &ClipboardContent, _| {
        offered(s, content.text());
    });
}

fn typed(s: &mut App) {
    let link = s.pair.link.text.clone();
    offered(s, &link);
}

fn put_away(s: &mut App) {
    (s.pair.invite, s.pair.error, s.pair.scan) = (None, None, None);
    s.pair.link = TextEdit::new("");
}

pub fn close(s: &mut App) {
    if !s.pair.adding {
        put_away(s);
    }
    (s.pair.sheet, s.pair.code) = (false, false);
    if std::mem::take(&mut s.pair.back) {
        crate::settings::back();
    }
}

pub fn add_from_settings(s: &mut App) {
    open(s);
    (s.pair.code, s.pair.back) = (true, true);
}

pub fn open(s: &mut App) {
    (s.pair.sheet, s.pair.code) = (true, false);
    poke(s);
    check(s);
}

fn accept(s: &mut App) {
    let Some(invite) = s.pair.invite.clone().filter(|_| !s.pair.adding) else { return };
    (s.pair.adding, s.pair.error) = (true, None);
    let out = s.outbox.clone();
    std::thread::spawn(move || {
        let _ = out.send(Bg::Pairing(Done::Paired(add(&invite))));
    });
}

fn add(invite: &Invite) -> Result<Computer, Refusal> {
    let platform = feed::platform::current();
    let computer = computers::pair(invite, &platform.device_name())?;
    let saving = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(Err(why)) = platform.keep().map(|keep| keep.put(&computer)) {
        drop(saving);
        computer.sign_out();
        return Err(Refusal { message: format!("This phone couldn't save its key for {}: {why}", computer.host_name), unreachable: false });
    }
    let before = computers::with(|b| {
        let before = b.get(&computer.host_id).cloned();
        b.put(computer.clone());
        before
    });
    drop(saving);
    if let Some(before) = before.flatten().filter(|b| b != &computer) {
        before.sign_out();
    }
    Ok(computer)
}

fn holds(computer: &Computer) -> bool {
    computers::with(|b| b.get(&computer.host_id) == Some(computer)) == Some(true)
}

fn forget(computer: &Computer) -> bool {
    let _saving = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    if !holds(computer) {
        return false;
    }
    computers::with(|b| b.drop(&computer.host_id));
    if let Some(Err(why)) = feed::platform::current().keep().map(|keep| keep.remove(&computer.host_id)) {
        eprintln!("agenthail: couldn't remove a signed-out computer's key: {why}");
    }
    true
}

pub fn take(s: &mut App, done: Done) {
    match done {
        Done::Paired(Ok(computer)) => {
            s.pair.adding = false;
            put_away(s);
            s.pair.code = false;
            s.pair.joining.remove(&computer.host_id);
            s.pair.standing.insert(computer.host_id.clone(), Standing::Answers);
            if unpaired() || s.pair.at.as_ref() == Some(&computer.host_id) {
                switch::to(s, &computer.host_id);
            } else {
                poke(s);
            }
            crate::alerts::paired();
        }
        Done::Paired(Err(refused)) => {
            (s.pair.adding, s.pair.error) = (false, Some(refused.message));
            if !refused.unreachable {
                s.pair.invite = None;
            }
        }
        Done::Members(members) => {
            s.pair.members = Some(members);
            rejoined(s);
        }
        Done::Joining(host, now) => {
            if now == Joining::Joined {
                s.pair.standing.insert(host.clone(), Standing::Answers);
                crate::over::extensions::changed(s);
                crate::alerts::computers_changed();
            }
            s.pair.joining.insert(host, now);
        }
        Done::Checked(found) => settle(s, found),
        Done::Seen(_) if s.pair.scan.is_none() => {}
        Done::Seen(Ok(code)) => offered(s, &code),
        Done::Seen(Err(why)) => (s.pair.scan, s.pair.error) = (None, Some(why)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Left {
    Away(String),
    Back(String),
}

pub fn left_behind(s: &App) -> Option<Left> {
    let host = s.pair.left.clone()?;
    Some(if s.pair.standing.get(&host) == Some(&Standing::Answers) { Left::Back(host) } else { Left::Away(host) })
}

pub fn left(s: &App) -> Option<&str> {
    s.pair.left.as_deref().filter(|host| s.pair.standing.get(*host) != Some(&Standing::Answers))
}

pub fn covered(s: &App) -> bool {
    let read = |host: &str| s.ov.inbox.inbox.as_ref().is_some_and(|found| found.parts.iter().any(|p| p.host == host && p.read && p.unread.is_none()));
    computers::with(|b| b.all().iter().all(|c| if s.pair.at.as_ref() == Some(&c.host_id) { s.snapshots > 0 && s.link.problem.is_none() } else { read(&c.host_id) })).unwrap_or(true)
}

fn rejoined(s: &mut App) {
    let joined = |host: &str| s.pair.members.as_ref().is_some_and(|all| all.iter().any(|m| m.id == host));
    let over = s.pair.left.as_deref().is_some_and(|host| computers::with(|b| b.get(host).is_none()) == Some(true) || s.pair.standing.get(host) == Some(&Standing::Answers) && joined(host));
    if over {
        s.pair.left = None;
    }
}

#[cfg(test)]
pub fn moved_from(s: &mut App, host: &str, answers: bool) {
    (s.pair.at, s.pair.checked, s.pair.left) = (computers::current().map(|c| c.host_id), Some(Instant::now()), Some(host.into()));
    s.pair.standing.insert(host.into(), if answers { Standing::Answers } else { Standing::Silent });
}

pub fn go_back(s: &mut App) {
    if let Some(host) = s.pair.left.clone() {
        switch::to(s, &host);
    }
}

pub fn connected(s: &mut App, client: &feed::catalog::Client) {
    if on() {
        s.pair.poke = Some(join::start(client.clone(), s.outbox.clone()));
    }
}

fn poke(s: &mut App) {
    s.pair.poked = Some(Instant::now());
    if let Some(poke) = &s.pair.poke {
        let _ = poke.send(());
    }
}

pub fn problem(problem: Problem) -> Problem {
    match (problem, computers::current()) {
        (Problem::NoToken | Problem::NotRunning(_) | Problem::Failed(_), Some(computer)) => Problem::Away(computer.host_name),
        (problem, _) => problem,
    }
}

pub fn down(s: &mut App) {
    if on() {
        s.pair.down_since.get_or_insert_with(Instant::now);
    }
}

pub fn up(s: &mut App) {
    s.pair.down_since = None;
    if let Some(at) = s.pair.at.clone().filter(|_| on()) {
        s.pair.standing.insert(at, Standing::Answers);
    }
}

pub fn focused(s: &mut App) {
    if let Some(since) = &mut s.pair.down_since {
        *since = Instant::now();
    }
    poke(s);
    if on() {
        crate::ui::connect::changed(s);
    }
}

pub fn tick(s: &mut App) {
    if unpaired() || !on() {
        return;
    }
    if s.pair.sheet && s.pair.poked.is_none_or(|at| wake::due_after(at, AGAIN)) {
        poke(s);
    }
    if s.pair.checking {
        return;
    }
    let Some(since) = s.pair.down_since else {
        let wait = if s.pair.sheet || s.pair.left.is_some() { AGAIN } else { ASLEEP };
        let silent = s.pair.standing.values().any(|standing| *standing == Standing::Silent);
        if silent && s.pair.checked.is_none_or(|at| wake::due_after(at, wait)) {
            check(s);
        }
        return;
    };
    let counts_from = if waited(s) {
        since + GRACE
    } else if s.link.problem == Some(Problem::Refused) {
        since
    } else {
        return;
    };
    if s.pair.checked.is_none_or(|at| at < counts_from || wake::due_after(at, AGAIN)) {
        check(s);
    }
}

fn waited(s: &App) -> bool {
    s.pair.down_since.is_some_and(|since| wake::due_after(since, GRACE))
}

pub fn doubt(s: &mut App) {
    if s.pair.checked.is_none_or(|at| at.elapsed() >= AGAIN) {
        check(s);
    }
}

fn check(s: &mut App) {
    if std::mem::replace(&mut s.pair.checking, true) {
        return;
    }
    let known = computers::with(|b| b.all().to_vec()).unwrap_or_default();
    let out = s.outbox.clone();
    std::thread::spawn(move || {
        let found = std::thread::scope(|scope| {
            let asked: Vec<_> = known.iter().map(|c| (c.clone(), scope.spawn(|| c.standing()))).collect();
            asked.into_iter().map(|(computer, answer)| (computer, answer.join().unwrap_or(Standing::Silent))).collect()
        });
        let _ = out.send(Bg::Pairing(Done::Checked(found)));
    });
}

fn settle(s: &mut App, found: Vec<(Computer, Standing)>) {
    (s.pair.checking, s.pair.checked) = (false, Some(Instant::now()));
    let found: Vec<(Computer, Standing)> = found.into_iter().filter(|(computer, _)| holds(computer)).collect();
    let (gone, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|(_, standing)| *standing == Standing::Removed);
    let mut names = Vec::new();
    for (computer, _) in gone {
        if forget(&computer) {
            s.pair.standing.remove(&computer.host_id);
            names.push(computer.host_name);
        }
    }
    if !names.is_empty() {
        crate::alerts::computers_changed();
        s.pair.removed_by = Some(names.join(" and "));
    }
    let found: Vec<(String, Standing)> = found.into_iter().map(|(computer, standing)| (computer.host_id, standing)).collect();
    let back = found.iter().any(|(host, standing)| *standing == Standing::Answers && s.pair.standing.get(host) == Some(&Standing::Silent));
    s.pair.standing.extend(found.iter().cloned());
    rejoined(s);
    if back {
        crate::over::extensions::changed(s);
        crate::ui::new_session::reached(s);
    }
    let Some(at) = s.pair.at.clone() else { return };
    let removed = computers::with(|b| b.get(&at).is_none()) == Some(true);
    if !removed && (!waited(s) || s.pair.standing.get(&at) == Some(&Standing::Answers)) {
        return crate::ui::connect::poke(s);
    }
    let answers = found.iter().find(|(host, standing)| *host != at && *standing == Standing::Answers).map(|(host, _)| host.clone());
    let next = answers.or_else(|| computers::with(|b| b.all().first().map(|c| c.host_id.clone())).flatten().filter(|_| removed));
    match next {
        Some(next) => {
            let left = if removed { s.pair.left.take().filter(|host| *host != next) } else { Some(at) };
            switch::to(s, &next);
            s.pair.left = left;
        }
        None if removed => switch::signed_out(s),
        None => {}
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
