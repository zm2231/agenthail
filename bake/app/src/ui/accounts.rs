use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::catalog::{Client, RespondError, Session};
use feed::limit::span;
use feed::pool_signin::{Holder, Step};
use feed::prefer::{self, Meter, Plan, Prefer, ProxyAccount, ProxyGroup, Set, Told};
use feed::wake::Sender;
use rune::{El, ScrollSpec, col, el, icon, row, text};
use agenthail_ui::dialog::Dialog;
use agenthail_ui::form;
use agenthail_ui::menu::{Menu, MenuItem};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Switch};

use agenthail_ui::theme::{self, BODY_STRONG, META, you, pass, fail, ink3, ink2};
use crate::{App, select};

pub trait Reads: Sized + 'static {
    fn accounts(&self) -> &Accounts;
    fn accounts_mut(&mut self) -> &mut Accounts;
    fn client(&self) -> Option<&Client>;
    fn now(&self) -> time::OffsetDateTime;
    fn chats(&self) -> Arc<Vec<Session>>;
    fn recorded(&self, file: &str) -> Option<String>;
    fn may_plan(&mut self) -> bool;
    fn away(&self) -> bool {
        false
    }
    fn show(&mut self, chat: &str);
}

impl Reads for App {
    fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    fn accounts_mut(&mut self) -> &mut Accounts {
        &mut self.accounts
    }

    fn client(&self) -> Option<&Client> {
        self.hosts.client()
    }

    fn now(&self) -> time::OffsetDateTime {
        self.now
    }

    fn chats(&self) -> Arc<Vec<Session>> {
        self.sessions.clone()
    }

    fn recorded(&self, file: &str) -> Option<String> {
        std::fs::read_to_string(format!("{}/{file}", self.fixtures.as_ref()?.dir)).ok()
    }

    fn may_plan(&mut self) -> bool {
        super::window::may_open(self, super::window::Kind::AccountPlan)
    }

    fn show(&mut self, chat: &str) {
        close(self);
        select(self, chat);
    }
}

pub enum Done {
    Sets(u64, Result<Vec<Set>, String>),
    Plan(u64, Result<Plan, String>),
    Applied(u64, Result<String, RespondError>),
    Pool(Option<Holder>),
    AddStep(u64, Step),
    Added(u64, Result<Option<String>, String>),
}

pub struct Adding {
    seq: u64,
    pub step: Option<Step>,
    pub result: Option<Result<String, String>>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct Change {
    pub proxy: String,
    pub account: String,
    pub label: String,
    pub set: Prefer,
    pub now: bool,
}

pub struct Planning {
    pub change: Change,
    pub plan: Option<Result<Plan, String>>,
    pub applying: bool,
    pub result: Option<Result<String, String>>,
    seq: u64,
}

pub struct Accounts {
    pub open: bool,
    pub sets: Option<Result<Vec<Set>, String>>,
    pub planning: Option<Planning>,
    pub pool: Option<Holder>,
    pub adding: Option<Adding>,
    chats_open: HashSet<String>,
    details_open: HashSet<String>,
    more: Option<(String, String)>,
    seq: u64,
    sets_seq: u64,
    pub refresh_error: Option<String>,
    asked_at: Option<Instant>,
    in_flight: bool,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Accounts {
    pub fn new((tx, rx): (Sender<Done>, Receiver<Done>)) -> Accounts {
        Accounts { open: false, sets: None, planning: None, pool: None, adding: None, chats_open: HashSet::new(), details_open: HashSet::new(), more: None, seq: 0, sets_seq: 0, refresh_error: None, asked_at: None, in_flight: false, tx, rx }
    }
}

fn spawn<S: Reads>(s: &S, job: impl FnOnce(&Client) -> Done + Send + 'static) {
    let Some(client) = s.client().cloned() else { return };
    let tx = s.accounts().tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job(&client));
    });
}

fn fetch<S: Reads>(s: &mut S) {
    s.accounts_mut().sets_seq += 1;
    s.accounts_mut().asked_at = Some(Instant::now());
    s.accounts_mut().in_flight = true;
    let seq = s.accounts_mut().sets_seq;
    spawn(s, move |c| Done::Sets(seq, c.usage_sets().map_err(|e| e.to_string())));
}

pub fn open(s: &mut App) {
    if form::touch() {
        crate::settings::open_usage();
    } else if super::window::may_open(s, super::window::Kind::Accounts) {
        start(s);
    }
}

pub fn start<S: Reads>(s: &mut S) {
    s.accounts_mut().open = true;
    if s.client().is_none() {
        let recorded = s.recorded("usage.json").and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        s.accounts_mut().sets = Some(match recorded {
            Some(value) => feed::reply::parse(value["sets"].clone()).map_err(|e| e.to_string()),
            None => Err("Fixture mode: usage is read from the daemon".into()),
        });
        return;
    }
    fetch(s);
    spawn(s, |c| Done::Pool(c.pool_holder().ok().flatten()));
}

pub fn close<S: Reads>(s: &mut S) {
    if s.accounts_mut().planning.as_ref().is_some_and(|p| p.applying) {
        return;
    }
    s.accounts_mut().open = false;
    s.accounts_mut().planning = None;
    s.accounts_mut().more = None;
    if let Some(adding) = s.accounts_mut().adding.take() {
        adding.cancel.store(true, Ordering::Relaxed);
    }
}

fn add_account<S: Reads>(s: &mut S) {
    if s.accounts_mut().adding.as_ref().is_some_and(|a| a.result.is_none()) {
        return;
    }
    let (Some(client), Some(holder)) = (s.client().cloned(), s.accounts_mut().pool.clone()) else { return };
    s.accounts_mut().seq += 1;
    let seq = s.accounts_mut().seq;
    let cancel = Arc::new(AtomicBool::new(false));
    let callback = match feed::platform::current().sign_in_return() {
        Ok(callback) => callback,
        Err(error) => {
            s.accounts_mut().adding = Some(Adding { seq, step: None, result: Some(Err(error)), cancel });
            return;
        }
    };
    s.accounts_mut().adding = Some(Adding { seq, step: None, result: None, cancel: cancel.clone() });
    let tx = s.accounts_mut().tx.clone();
    std::thread::spawn(move || {
        let steps = tx.clone();
        let done = client.pool_sign_in(&holder, callback, crate::open_link, cancel, move |step| {
            let _ = steps.send(Done::AddStep(seq, step));
        });
        let _ = tx.send(Done::Added(seq, done));
    });
}

fn stop_adding<S: Reads>(s: &mut S) {
    match s.accounts_mut().adding.as_ref() {
        Some(a) if a.result.is_none() => a.cancel.store(true, Ordering::Relaxed),
        _ => s.accounts_mut().adding = None,
    }
}

fn close_sheet<S: Reads>(s: &mut S) {
    if !s.accounts_mut().planning.as_ref().is_some_and(|p| p.applying) {
        s.accounts_mut().planning = None;
        s.accounts_mut().details_open.remove("change");
    }
}

fn preview<S: Reads>(s: &mut S, change: Change) {
    if s.accounts_mut().planning.as_ref().is_some_and(|p| p.applying) || !s.may_plan() {
        return;
    }
    s.accounts_mut().seq += 1;
    let seq = s.accounts_mut().seq;
    s.accounts_mut().planning = Some(Planning { change: change.clone(), plan: None, applying: false, result: None, seq });
    if s.client().is_none() {
        let recorded = s.recorded("prefer-plan.json");
        let plan = recorded.map(|t| serde_json::from_str::<Plan>(&t).map_err(|e| e.to_string())).unwrap_or_else(|| Err("Fixture mode: the proxy is read from the daemon".into()));
        if let Some(p) = s.accounts_mut().planning.as_mut() {
            p.plan = Some(plan);
        }
        return;
    }
    spawn(s, move |c| Done::Plan(seq, c.prefer_plan(&change.proxy, &change.account, change.set, change.now).map_err(|e| e.to_string())));
}

fn toggle_now<S: Reads>(s: &mut S) {
    let Some(p) = s.accounts_mut().planning.as_ref().filter(|p| !p.applying) else { return };
    let mut change = p.change.clone();
    change.now = !change.now;
    preview(s, change);
}

fn apply<S: Reads>(s: &mut S) {
    let offline = s.client().is_none();
    let Some(p) = s.accounts_mut().planning.as_mut() else { return };
    let Some(Ok(plan)) = &p.plan else { return };
    if p.applying {
        return;
    }
    if offline {
        p.result = Some(Err("Fixture mode: not sent".into()));
        return;
    }
    p.applying = true;
    let (change, plan_id, seq) = (p.change.clone(), plan.plan_id.clone(), p.seq);
    spawn(s, move |c| Done::Applied(seq, c.prefer_apply(&change.proxy, &change.account, change.set, change.now, &plan_id)));
}

fn settled<S: Reads>(s: &mut S, done: Done) {
    match done {
        Done::Sets(seq, sets) => {
            if seq == s.accounts_mut().sets_seq {
                s.accounts_mut().in_flight = false;
                s.accounts_mut().asked_at = Some(Instant::now());
                match sets {
                    Err(error) if matches!(s.accounts_mut().sets, Some(Ok(_))) => s.accounts_mut().refresh_error = Some(error),
                    sets => {
                        s.accounts_mut().refresh_error = None;
                        s.accounts_mut().sets = Some(sets);
                    }
                }
            }
        }
        Done::Pool(holder) => s.accounts_mut().pool = holder,
        Done::AddStep(seq, step) => {
            if let Some(a) = s.accounts_mut().adding.as_mut().filter(|a| a.seq == seq) {
                a.step = Some(step);
            }
        }
        Done::Added(seq, result) => {
            let Some(a) = s.accounts_mut().adding.as_mut().filter(|a| a.seq == seq) else { return };
            a.result = Some(result.map(|account| match account {
                Some(account) => format!("Added {account}. It isn't preferred yet, so the proxy uses it after the preferred accounts."),
                None => "Signed in. The account shows above once usage is read again.".into(),
            }));
            fetch(s);
        }
        Done::Plan(seq, plan) => {
            if let Some(p) = s.accounts_mut().planning.as_mut().filter(|p| p.seq == seq) {
                p.plan = Some(plan);
            }
        }
        Done::Applied(seq, result) => {
            let Some(p) = s.accounts_mut().planning.as_mut().filter(|p| p.seq == seq) else { return };
            p.applying = false;
            match result {
                Ok(message) => {
                    p.result = Some(Ok(if message.is_empty() { "Done.".into() } else { message }));
                    fetch(s);
                }
                Err(error) if error.code == "plan_stale" => {
                    let change = p.change.clone();
                    preview(s, change);
                    if let Some(p) = s.accounts_mut().planning.as_mut() {
                        p.result = Some(Err("The proxy changed since the preview. Check the new plan.".into()));
                    }
                }
                Err(error) => {
                    let (change, message) = (p.change.clone(), prefer::failure(&error));
                    preview(s, change);
                    if let Some(p) = s.accounts_mut().planning.as_mut() {
                        p.result = Some(Err(format!("{message} Check the plan again before retrying.")));
                    }
                    fetch(s);
                }
            }
        }
    }
}

const CHATS_SHOWN: usize = 5;
const USAGE_EVERY: Duration = Duration::from_secs(120);

pub fn drain<S: Reads>(s: &mut S) -> bool {
    let mut changed = false;
    while let Ok(done) = s.accounts_mut().rx.try_recv() {
        changed = true;
        settled(s, done);
    }
    if s.accounts_mut().open && s.client().is_some() && !s.accounts_mut().in_flight && s.accounts_mut().asked_at.is_none_or(|at| agenthail_ui::wake::due_after(at, USAGE_EVERY)) {
        fetch(s);
    }
    changed
}

const CARD_PAD: f32 = 10.0;
pub const GAP: f32 = 10.0;
const METER_GAP: f32 = 8.0;
const LABEL: f32 = 86.0;
const PERCENT: f32 = 36.0;
const RESETS: f32 = 110.0;
const RESETS_TOUCH: f32 = 124.0;
const BAR_LEAST: f32 = 120.0;
const LARGE: f32 = 1.2;

fn meter_row<S: Reads>(s: &S, m: &Meter, k: &Kit) -> El {
    let pct = m.percent;
    let color = if m.critical() { fail() } else { theme::ink() };
    let read = m.as_of.as_deref().and_then(feed::catalog::parse_time).map(|at| ((s.now() - at).whole_seconds() / 60).max(1));
    let resets = match (m.aged, read) {
        (true, Some(minutes)) => format!("read {} ago", span(minutes)),
        (true, None) => "an old reading".into(),
        (false, _) => m.resets_at.as_deref().and_then(feed::catalog::parse_time).map(|at| ((at - s.now()).whole_seconds() as f64 / 60.0).ceil() as i64).filter(|m| *m > 0).map(|m| format!("resets in {}", span(m))).unwrap_or_else(|| if m.not_started() { "not started".into() } else { String::new() }),
    };
    let track = row().h(4.0).radius(2.0).fill(k.c.border_base).child(el().w_frac((pct / 100.0).clamp(0.02, 1.0) as f32).h(4.0).radius(2.0).fill(color));
    let label = text(m.label.clone()).font(k.text(META)).color(ink2());
    let label = if form::touch() { label.wrap() } else { label.truncate() };
    let percent = text(format!("{pct:.0}%")).font(k.text(META)).color(color);
    let resets = text(resets).font(k.text(META)).color(ink3());
    let words = [LABEL, PERCENT, if form::touch() { RESETS_TOUCH } else { RESETS }].map(|w| k.text_size(w));
    let line = row().w_full().gap(METER_GAP).items_center();
    if crate::settings::parts::card_room(CARD_PAD) - words.iter().sum::<f32>() - 3.0 * METER_GAP < BAR_LEAST {
        let line = line.child(label.grow(1.0).min_w(0.0)).child(percent.shrink_by(0.0));
        if form::touch() && super::text_size::now() > LARGE {
            return col().w_full().gap(4.0).py(2.0).child(line).child(track.key("usage-bar").w_full()).child(resets.wrap());
        }
        let line = line.child(resets.shrink_by(0.0));
        return col().w_full().gap(4.0).py(2.0).child(line).child(track.key("usage-bar").w_full());
    }
    line.child(label.w(words[0])).child(track.key("usage-bar").grow(1.0)).child(percent.w(words[1])).child(resets.w(words[2]))
}

fn chats_line<S: Reads>(s: &S, set: &Set, k: &Kit) -> Option<El> {
    let count = s.chats().iter().filter(|x| !x.archived && set.runs(x)).count();
    if count == 0 {
        return None;
    }
    let id = format!("{}:{}", set.host_id, set.root);
    let open = s.accounts().chats_open.contains(&id);
    let words = if count == 1 { "1 chat".to_string() } else { format!("{count} chats") };
    let line = row()
        .key(format!("usage-chats-{id}"))
        .w_full()
        .h(form::TARGET)
        .gap(6.0)
        .items_center()
        .role("button")
        .label(words.clone())
        .expanded(open)
        .on_press(move |s: &mut S| {
            let shown = &mut s.accounts_mut().chats_open;
            if !shown.remove(&id) {
                shown.insert(id.clone());
            }
        })
        .child(text(words).font(k.text(META)).color(ink2()))
        .child(icon(if open { &agenthail_ui::icons::CHEVRON_DOWN } else { &agenthail_ui::icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(ink3()));
    Some(col().w_full().child(line).children(open.then(|| sessions_on(s, set, count, k)).into_iter().flatten()))
}

fn sessions_on<S: Reads>(s: &S, set: &Set, most: usize, k: &Kit) -> Vec<El> {
    s.chats()
        .iter()
        .filter(|x| !x.archived && set.runs(x))
        .take(most)
        .map(|x| {
            let id = x.id.clone();
            row()
                .key(format!("usage-session-{}", x.id))
                .gap(6.0)
                .items_center()
                .hover(agenthail_ui::theme::tone(0.06))
                .radius(6.0)
                .px(4.0)
                .min_h(form::target(0.0))
                .on_press(move |s: &mut S| s.show(&id))
                .child(el().size(6.0, 6.0).radius(3.0).fill(if x.limit(s.now()).is_some() { fail() } else { ink3() }))
                .child(text(x.title()).font(k.text(META)).color(ink2()).truncate())
        })
        .collect()
}

fn problem<S: Reads>(s: &S, id: String, told: Told, color: rune::Color, k: &Kit) -> El {
    let mut c = col().w_full().gap(4.0).child(crate::settings::parts::wrapped(text(told.line).font(k.text(META)).color(color)).w_full());
    let Some(detail) = told.detail else { return c };
    let showing = s.accounts().details_open.contains(&id);
    let key = format!("usage-details-{id}");
    let toggle = move |s: &mut S| {
        let shown = &mut s.accounts_mut().details_open;
        if !shown.remove(&id) {
            shown.insert(id.clone());
        }
    };
    c = c.child(row().child(Button::new("Details").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(toggle).build(k).key(key)));
    if showing { c.child(text(detail).font(k.text(META)).color(ink2()).wrap_anywhere().w_full().selectable(true)) } else { c }
}

fn card() -> El {
    col().w_full().gap(6.0).padding(CARD_PAD).radius(8.0).fill(theme::tone(0.04))
}

fn named(words: String, k: &Kit) -> El {
    let name = text(words).font(k.text(BODY_STRONG)).color(theme::ink());
    if form::touch() { name.wrap_anywhere() } else { name.truncate() }
}

fn whose(set: &Set, k: &Kit) -> Option<El> {
    if form::touch() {
        return match set.provider.is_empty() {
            true => None,
            false => Some(col().w_full().gap(2.0).child(named(set.title(), k)).children((!set.local).then(|| text(format!("On {}", set.host)).font(k.text(META)).color(ink2()).wrap_anywhere()))),
        };
    }
    Some(row().gap(8.0).items_center().child(named(set.title(), k)).child(el().grow(1.0)).child(text(set.host.clone()).font(k.text(META)).color(ink3())))
}

fn account_card<S: Reads>(s: &S, set: &Set, k: &Kit) -> El {
    let mut c = card().children(whose(set, k));
    c = c.children(set.meters.iter().map(|m| meter_row(s, m, k)));
    if let Some(told) = set.told() {
        c = c.child(problem(s, format!("{}:{}:{}", set.host_id, set.provider, set.root), told, ink2(), k));
    } else if let Some(proxy) = set.via() {
        c = c.child(text(format!("Runs through the {proxy} proxy; its accounts are below")).font(k.text(META)).color(ink2()).wrap());
    } else if set.meters.is_empty() {
        c = c.child(text("No current reading").font(k.text(META)).color(ink3()));
    }
    if form::touch() { c.children(chats_line(s, set, k)) } else { c.children(sessions_on(s, set, CHATS_SHOWN, k)) }
}

fn proxy_account<S: Reads>(s: &S, group: &ProxyGroup, a: &ProxyAccount, k: &Kit) -> El {
    let change = |set: Prefer| Change { proxy: group.proxy.id.clone(), account: a.id.clone(), label: a.label.clone(), set, now: false };
    let mut said = Vec::new();
    if a.routed {
        said.push(text("in use").font(k.text(META)).color(if form::touch() { ink2() } else { pass() }));
    }
    if !a.status.is_empty() && a.status != "active" {
        said.push(text(a.status.clone()).font(k.text(META)).color(if a.status == "unavailable" { fail() } else { ink2() }));
    }
    let head = if form::touch() {
        if group.only_preferred(a) {
            said.push(text("the only one preferred").font(k.text(META)).color(ink2()));
        }
        col().w_full().gap(2.0).child(named(a.label.clone(), k)).children((!said.is_empty()).then(|| row().w_full().flex_wrap().gaps(2.0, 12.0).children(said)))
    } else {
        row().gap(8.0).items_center().child(named(a.label.clone(), k)).children(said)
    };
    let mut c = card().child(head);
    c = c.children(a.meters.iter().map(|m| meter_row(s, m, k)));
    let on = a.set_to_prefer();
    let toggle = if on { change(Prefer::Off) } else { change(Prefer::On) };
    let help = if on && !a.preferred { "Set to prefer, though it doesn't lead routing now; turning it off changes only this account" } else { "Changes only this account's preference" };
    let mut actions = row().gap(8.0).items_center().child(
        Button::new(a.prefer_label())
            .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Neutral })
            .control_size(ControlSize::Small)
            .help(help)
            .disabled(s.away())
            .on_press(move |s: &mut S| preview(s, toggle.clone()))
            .build(k)
            .key(format!("prefer-{}-{}", group.proxy.id, a.id)),
    );
    if form::touch() {
        let at = (group.proxy.id.clone(), a.id.clone());
        let more = row()
            .key(format!("usage-more-{}-{}", group.proxy.id, a.id))
            .size(form::TARGET, form::TARGET)
            .center()
            .radius(theme::radius::CONTROL)
            .hover(theme::hover())
            .role("button")
            .label(format!("More for {}", a.label))
            .on_press(move |s: &mut S| s.accounts_mut().more = Some(at.clone()))
            .child(icon(&agenthail_ui::icons::MORE, k.text_size(18.0)).color(ink2()));
        actions = actions.child(el().grow(1.0)).child(more);
    } else {
        if group.has_peers(a) {
            let only = change(Prefer::Only);
            actions = actions.child(
                Button::new("Prefer only this")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .help(format!("Prefers this account and turns off the other {} accounts on this proxy", a.provider))
                    .disabled(s.away())
                    .on_press(move |s: &mut S| preview(s, only.clone()))
                    .build(k)
                    .key(format!("prefer-only-{}-{}", group.proxy.id, a.id)),
            );
        }
        let (status, label, help) = turn(a);
        let status = change(status);
        actions = actions.child(
            Button::new(label)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .help(help)
                .disabled(s.away())
                .on_press(move |s: &mut S| preview(s, status.clone()))
                .build(k)
                .key(format!("status-{}-{}", group.proxy.id, a.id)),
        );
    }
    if let Some(on) = a.set_on.as_ref().filter(|o| !o.is_empty()) {
        actions = actions.child(text(format!("set on {on}")).font(k.text(META)).color(ink3()));
    }
    c.child(if form::touch() { actions.w_full().flex_wrap() } else { actions })
}

fn turn(a: &ProxyAccount) -> (Prefer, &'static str, &'static str) {
    if a.disabled() { (Prefer::Enable, "Enable", "Lets the proxy send this account requests again") } else { (Prefer::Disable, "Disable", "Stops the proxy sending this account any requests until you enable it") }
}

pub fn more<S: Reads>(s: &S, layer: &mut Vec<El>, k: &Kit) {
    let (Some((proxy, account)), Some(Ok(sets))) = (&s.accounts().more, &s.accounts().sets) else { return };
    let groups = prefer::proxies(sets);
    let Some((group, a)) = groups.iter().find(|g| g.proxy.id == *proxy).and_then(|g| Some((g, g.accounts.iter().find(|a| a.id == *account)?))) else { return };
    let item = |set: Prefer, key: &str, label: &str, about: String| {
        let change = Change { proxy: proxy.clone(), account: account.clone(), label: a.label.clone(), set, now: false };
        MenuItem::new(label).key(format!("{key}-{proxy}-{account}")).description(about).disabled(s.away()).on_select(move |s: &mut S| {
            s.accounts_mut().more = None;
            preview(s, change.clone());
        })
    };
    let mut menu = Menu::new("usage-more").title(a.label.clone()).open(true).on_close(|s: &mut S| s.accounts_mut().more = None);
    if group.has_peers(a) {
        menu = menu.item(item(Prefer::Only, "prefer-only", "Prefer only this", format!("Prefers this account and turns off the other {} accounts on this proxy", a.provider)));
    }
    let (set, label, about) = turn(a);
    menu.item(item(set, "status", label, about.into())).build(k, layer);
}

pub fn list(blocks: Vec<El>) -> El {
    col().w_full().gap(GAP).children(blocks)
}

pub fn blocks<S: Reads>(s: &S, k: &Kit) -> (Vec<El>, usize) {
    let mut body = Vec::new();
    let mut first = None;
    let opening = if super::text_size::now() > LARGE { 1 } else { 2 };
    if let Some(error) = s.accounts().refresh_error.as_ref().filter(|_| !s.away()) {
        let stale = "Couldn't refresh usage, so these readings may be out of date";
        let mut told = Told::or(error, || format!("{stale}."));
        if form::touch() {
            told = Told { line: format!("{stale}."), detail: Some(error.clone()) };
        } else if told.detail.is_none() {
            told.line = format!("{stale}: {error}");
        }
        body.push(problem(s, "refresh".into(), told, fail(), k));
    }
    match &s.accounts().sets {
        None => body.push(text("Reading usage…").font(k.text(META)).color(ink2())),
        Some(Err(_)) if s.away() => {}
        Some(Err(error)) if form::touch() => body.push(problem(s, "refresh".into(), Told { line: format!("Couldn't read usage from {}.", crate::pairing::here()), detail: Some(error.clone()) }, fail(), k)),
        Some(Err(error)) => body.push(problem(s, "refresh".into(), Told::or(error, || "Couldn't read usage right now.".into()), fail(), k)),
        Some(Ok(sets)) => {
            let plain = prefer::accounts(sets);
            if !plain.is_empty() {
                first = Some(body.len() + opening);
                body.push(text("Accounts").font(k.text(BODY_STRONG)).color(theme::ink()));
                body.extend(plain.into_iter().map(|set| account_card(s, set, k)));
            }
            for group in prefer::proxies(sets) {
                first.get_or_insert(body.len() + opening);
                body.push(if form::touch() { named(group.heading(), k) } else { text(group.heading()).font(k.text(BODY_STRONG)).color(theme::ink()) }.pt(4.0));
                body.extend(group.accounts.iter().map(|a| proxy_account(s, &group, a, k)));
                if let Some(told) = group.told() {
                    body.push(problem(s, format!("proxy:{}", if group.proxy.id.is_empty() { &group.host } else { &group.proxy.id }), told, ink2(), k));
                }
            }
            if let Some(holder) = &s.accounts().pool {
                body.push(add_row(s, holder, k));
            }
            if sets.is_empty() {
                body.push(text("No usage has been read yet.").font(k.text(META)).color(ink2()));
            }
        }
    }
    let first = first.unwrap_or(body.len()).min(body.len());
    (body, first)
}

fn panel(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let scroll = col().key("usage-scroll").w_full().max_h(520.0).px(16.0).scroll(ScrollSpec { stick_bottom: false }).child(list(blocks(s, k).0));
    let buttons = row().w_full().px(16.0).py(12.0).child(el().grow(1.0)).child(Button::new("Done").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(close::<App>).build(k).key("usage-done"));
    Dialog::new("usage", "Usage").description("Each Claude account's limits, and which accounts a proxy prefers.").open(true).width(460.0).on_close(close::<App>).child(scroll).child(buttons).build(k, layer);
}

fn add_row<S: Reads>(s: &S, holder: &Holder, k: &Kit) -> El {
    if form::touch() {
        return text(format!("To add a Claude account to the pool on {}, open Agenthail on a computer.", holder.host_name)).key("pool-add-elsewhere").font(k.text(META)).color(ink2()).wrap();
    }
    let adding = s.accounts().adding.as_ref();
    let running = adding.is_some_and(|a| a.result.is_none());
    let (line, color) = match adding {
        None => (format!("Signs a Claude account into the pool on {} in your browser.", holder.host_name), ink2()),
        Some(Adding { result: Some(Ok(message)), .. }) => (message.clone(), pass()),
        Some(Adding { result: Some(Err(message)), .. }) => (message.clone(), fail()),
        Some(Adding { step: Some(Step::Finishing), .. }) => ("Adding the account to the pool…".into(), ink2()),
        Some(Adding { step: Some(Step::Browser), .. }) => ("Sign in in your browser; this waits up to 5 minutes.".into(), ink2()),
        Some(_) => (format!("Asking {} for a sign-in page…", holder.host_name), ink2()),
    };
    let button = if running {
        Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(stop_adding::<S>).build(k).key("pool-add-cancel")
    } else {
        Button::new("Add account").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).help("Opens the Claude sign-in page in your default browser").on_press(add_account::<S>).build(k).key("pool-add")
    };
    let mut r = row().w_full().gap(8.0).items_center().pt(4.0).child(button).child(text(line).font(k.text(META)).color(color).wrap().grow(1.0));
    if adding.is_some_and(|a| a.result.is_some()) {
        r = r.child(Button::new("Dismiss").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(stop_adding::<S>).build(k).key("pool-add-dismiss"));
    }
    r
}

fn title(c: &Change) -> String {
    match c.set {
        Prefer::On => format!("Prefer {}?", c.label),
        Prefer::Off => format!("Stop preferring {}?", c.label),
        Prefer::Only => format!("Prefer only {}?", c.label),
        Prefer::Disable => format!("Disable {}?", c.label),
        Prefer::Enable => format!("Enable {}?", c.label),
    }
}

pub fn sheet<S: Reads>(s: &S, p: &Planning, layer: &mut Vec<El>, k: &Kit) {
    let mut body = col().w_full().gap(6.0).px(16.0);
    let ready = match &p.plan {
        None => {
            body = body.child(text("Reading the proxy…").font(k.text(META)).color(ink2()));
            false
        }
        Some(Err(error)) => {
            let mut told = Told::or(error, || "Couldn't preview the change.".into());
            if told.detail.is_none() {
                told.line = format!("Couldn't preview the change: {error}");
            }
            body = body.child(problem(s, "change".into(), told, fail(), k));
            false
        }
        Some(Ok(plan)) => {
            body = body.children(plan.change_lines().into_iter().map(|l| text(l).font(k.text(META)).color(theme::ink()).wrap()));
            let affects = plan.affect_lines();
            if !affects.is_empty() {
                body = body.child(text("Affects").font(k.text(BODY_STRONG)).color(theme::ink()).pt(6.0)).children(affects.into_iter().map(|l| text(l).font(k.text(META)).color(ink2()).wrap()));
            }
            if plan.changes_anything() {
                body = body.children(plan.warnings.iter().map(|w| text(w.clone()).font(k.text(META)).color(you()).wrap()));
                body = body.children(plan.confirm.clone().filter(|c| !c.is_empty()).map(|c| text(c).font(k.text(META)).color(ink2()).wrap()));
            }
            plan.changes_anything()
        }
    };
    if p.change.set == Prefer::Only {
        let switch = Switch::new(p.change.now).label("Move running chats").description("Releases the chats on the accounts it turns off; each moves on its next request and rebuilds its prompt cache.").on_toggle(toggle_now::<S>).build(k).min_h(form::target(0.0));
        body = body.child(el().h(4.0)).child(switch);
    }
    if let Some(result) = &p.result {
        body = match result {
            Ok(message) => body.child(text(message.clone()).font(k.text(META)).color(pass()).wrap()),
            Err(message) => body.child(problem(s, "change".into(), Told::or(message, || "Couldn't change the proxy's accounts.".into()), fail(), k)),
        };
    }
    let finished = matches!(p.result, Some(Ok(_)));
    let apply_label = if p.applying {
        "Changing…"
    } else {
        match p.change.set {
            Prefer::On => "Prefer",
            Prefer::Off => "Stop preferring",
            Prefer::Only => "Prefer only this",
            Prefer::Disable => "Disable",
            Prefer::Enable => "Enable",
        }
    };
    let mut buttons = row().w_full().gap(8.0).px(16.0).py(14.0).child(el().grow(1.0));
    buttons = buttons.child(Button::new(if finished { "Done" } else { "Cancel" }).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).disabled(p.applying).on_press(close_sheet::<S>).build(k).key("prefer-cancel"));
    if !finished {
        buttons = buttons.child(Button::new(apply_label).variant(ButtonVariant::Contrast).control_size(ControlSize::Small).disabled(!ready || p.applying).on_press(apply::<S>).build(k).key("prefer-apply"));
    }
    Dialog::new("prefer", title(&p.change)).open(true).width(440.0).on_close(close_sheet::<S>).child(body).child(buttons).build(k, layer);
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    use super::window::{Kind, shows};
    if s.accounts.open && shows(s, Kind::Accounts) {
        panel(s, layer, k);
    }
    if let Some(p) = s.accounts.planning.as_ref().filter(|_| shows(s, Kind::AccountPlan)) {
        sheet(s, p, layer, k);
    }
}
