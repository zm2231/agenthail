use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use feed::catalog::{Client, RespondError};
use feed::limit::span;
use feed::pool_signin::{Callback, CALLBACK_PORT, Holder, Step};
use feed::prefer::{self, Meter, Plan, Prefer, ProxyAccount, ProxyGroup, Set};
use feed::wake::Sender;
use rune::{El, ScrollSpec, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Switch};

use agenthail_ui::theme::{self, BODY_BOLD, LABEL, META, attention, done, failed, faint, muted};
use crate::{App, select};
use agenthail_ui::wake::channel;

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
    seq: u64,
    sets_seq: u64,
    pub refresh_error: Option<String>,
    asked_at: Option<Instant>,
    in_flight: bool,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Accounts {
    pub fn new() -> Accounts {
        let (tx, rx) = channel();
        Accounts { open: false, sets: None, planning: None, pool: None, adding: None, seq: 0, sets_seq: 0, refresh_error: None, asked_at: None, in_flight: false, tx, rx }
    }
}

fn spawn(s: &App, job: impl FnOnce(&Client) -> Done + Send + 'static) {
    let Some(client) = s.client.clone() else { return };
    let tx = s.accounts.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job(&client));
    });
}

fn fetch(s: &mut App) {
    s.accounts.sets_seq += 1;
    s.accounts.asked_at = Some(Instant::now());
    s.accounts.in_flight = true;
    let seq = s.accounts.sets_seq;
    spawn(s, move |c| Done::Sets(seq, c.usage_sets().map_err(|e| e.to_string())));
}

pub fn open(s: &mut App) {
    if !super::window::may_open(s, super::window::Kind::Accounts) {
        return;
    }
    s.accounts.open = true;
    if s.client.is_none() {
        let recorded = s.fixtures.as_ref().and_then(|f| std::fs::read_to_string(format!("{}/usage.json", f.dir)).ok()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        s.accounts.sets = Some(match recorded {
            Some(value) => feed::reply::parse(value["sets"].clone()).map_err(|e| e.to_string()),
            None => Err("Fixture mode: usage is read from the daemon".into()),
        });
        return;
    }
    fetch(s);
    spawn(s, |c| Done::Pool(c.pool_holder().ok().flatten()));
}

fn close(s: &mut App) {
    if s.accounts.planning.as_ref().is_some_and(|p| p.applying) {
        return;
    }
    s.accounts.open = false;
    s.accounts.planning = None;
    if let Some(adding) = s.accounts.adding.take() {
        adding.cancel.store(true, Ordering::Relaxed);
    }
}

fn add_account(s: &mut App) {
    if s.accounts.adding.as_ref().is_some_and(|a| a.result.is_none()) {
        return;
    }
    let (Some(client), Some(holder)) = (s.client.clone(), s.accounts.pool.clone()) else { return };
    s.accounts.seq += 1;
    let seq = s.accounts.seq;
    let cancel = Arc::new(AtomicBool::new(false));
    let callback = match Callback::bind(CALLBACK_PORT) {
        Ok(callback) => callback,
        Err(error) => {
            s.accounts.adding = Some(Adding { seq, step: None, result: Some(Err(error)), cancel });
            return;
        }
    };
    s.accounts.adding = Some(Adding { seq, step: None, result: None, cancel: cancel.clone() });
    let tx = s.accounts.tx.clone();
    std::thread::spawn(move || {
        let steps = tx.clone();
        let done = client.pool_sign_in(&holder, callback, crate::open_link, cancel, move |step| {
            let _ = steps.send(Done::AddStep(seq, step));
        });
        let _ = tx.send(Done::Added(seq, done));
    });
}

fn stop_adding(s: &mut App) {
    match s.accounts.adding.as_ref() {
        Some(a) if a.result.is_none() => a.cancel.store(true, Ordering::Relaxed),
        _ => s.accounts.adding = None,
    }
}

fn close_sheet(s: &mut App) {
    if !s.accounts.planning.as_ref().is_some_and(|p| p.applying) {
        s.accounts.planning = None;
    }
}

fn preview(s: &mut App, change: Change) {
    if s.accounts.planning.as_ref().is_some_and(|p| p.applying) || !super::window::may_open(s, super::window::Kind::AccountPlan) {
        return;
    }
    s.accounts.seq += 1;
    let seq = s.accounts.seq;
    s.accounts.planning = Some(Planning { change: change.clone(), plan: None, applying: false, result: None, seq });
    if s.client.is_none() {
        let recorded = s.fixtures.as_ref().and_then(|f| std::fs::read_to_string(format!("{}/prefer-plan.json", f.dir)).ok());
        let plan = recorded.map(|t| serde_json::from_str::<Plan>(&t).map_err(|e| e.to_string())).unwrap_or_else(|| Err("Fixture mode: the proxy is read from the daemon".into()));
        if let Some(p) = s.accounts.planning.as_mut() {
            p.plan = Some(plan);
        }
        return;
    }
    spawn(s, move |c| Done::Plan(seq, c.prefer_plan(&change.proxy, &change.account, change.set, change.now).map_err(|e| e.to_string())));
}

fn toggle_now(s: &mut App) {
    let Some(p) = s.accounts.planning.as_ref().filter(|p| !p.applying) else { return };
    let mut change = p.change.clone();
    change.now = !change.now;
    preview(s, change);
}

fn apply(s: &mut App) {
    let Some(p) = s.accounts.planning.as_mut() else { return };
    let Some(Ok(plan)) = &p.plan else { return };
    if p.applying {
        return;
    }
    if s.client.is_none() {
        p.result = Some(Err("Fixture mode: not sent".into()));
        return;
    }
    p.applying = true;
    let (change, plan_id, seq) = (p.change.clone(), plan.plan_id.clone(), p.seq);
    spawn(s, move |c| Done::Applied(seq, c.prefer_apply(&change.proxy, &change.account, change.set, change.now, &plan_id)));
}

fn settled(s: &mut App, done: Done) {
    match done {
        Done::Sets(seq, sets) => {
            if seq == s.accounts.sets_seq {
                s.accounts.in_flight = false;
                s.accounts.asked_at = Some(Instant::now());
                match sets {
                    Err(error) if matches!(s.accounts.sets, Some(Ok(_))) => s.accounts.refresh_error = Some(error),
                    sets => {
                        s.accounts.refresh_error = None;
                        s.accounts.sets = Some(sets);
                    }
                }
            }
        }
        Done::Pool(holder) => s.accounts.pool = holder,
        Done::AddStep(seq, step) => {
            if let Some(a) = s.accounts.adding.as_mut().filter(|a| a.seq == seq) {
                a.step = Some(step);
            }
        }
        Done::Added(seq, result) => {
            let Some(a) = s.accounts.adding.as_mut().filter(|a| a.seq == seq) else { return };
            a.result = Some(result.map(|account| match account {
                Some(account) => format!("Added {account}. It isn't preferred yet, so the proxy uses it after the preferred accounts."),
                None => "Signed in. The account shows above once usage is read again.".into(),
            }));
            fetch(s);
        }
        Done::Plan(seq, plan) => {
            if let Some(p) = s.accounts.planning.as_mut().filter(|p| p.seq == seq) {
                p.plan = Some(plan);
            }
        }
        Done::Applied(seq, result) => {
            let Some(p) = s.accounts.planning.as_mut().filter(|p| p.seq == seq) else { return };
            p.applying = false;
            match result {
                Ok(message) => {
                    p.result = Some(Ok(if message.is_empty() { "Done.".into() } else { message }));
                    fetch(s);
                }
                Err(error) if error.code == "plan_stale" => {
                    let change = p.change.clone();
                    preview(s, change);
                    if let Some(p) = s.accounts.planning.as_mut() {
                        p.result = Some(Err("The proxy changed since the preview. Check the new plan.".into()));
                    }
                }
                Err(error) => {
                    let (change, message) = (p.change.clone(), prefer::failure(&error));
                    preview(s, change);
                    if let Some(p) = s.accounts.planning.as_mut() {
                        p.result = Some(Err(format!("{message} Check the plan again before retrying.")));
                    }
                    fetch(s);
                }
            }
        }
    }
}

const USAGE_EVERY: Duration = Duration::from_secs(120);

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    while let Ok(done) = s.accounts.rx.try_recv() {
        changed = true;
        settled(s, done);
    }
    if s.accounts.open && s.client.is_some() && !s.accounts.in_flight && s.accounts.asked_at.is_none_or(|at| agenthail_ui::wake::due_after(at, USAGE_EVERY)) {
        fetch(s);
    }
    changed
}

fn meter_row(s: &App, m: &Meter, k: &Kit) -> El {
    let pct = m.percent;
    let color = if m.critical() { failed() } else if pct >= 60.0 || m.severity == "warning" { attention() } else { theme::text() };
    let read = m.as_of.as_deref().and_then(feed::catalog::parse_time).map(|at| ((s.now - at).whole_seconds() / 60).max(1));
    let resets = match (m.aged, read) {
        (true, Some(minutes)) => format!("read {} ago", span(minutes)),
        (true, None) => "an old reading".into(),
        (false, _) => m.resets_at.as_deref().and_then(feed::catalog::parse_time).map(|at| ((at - s.now).whole_seconds() as f64 / 60.0).ceil() as i64).filter(|m| *m > 0).map(|m| format!("resets in {}", span(m))).unwrap_or_else(|| if m.not_started() { "not started".into() } else { String::new() }),
    };
    let bar = row().grow(1.0).h(4.0).radius(2.0).fill(k.c.border_base).child(el().w_frac((pct / 100.0).clamp(0.02, 1.0) as f32).h(4.0).radius(2.0).fill(color));
    row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(text(m.label.clone()).font(k.text(META)).color(muted()).w(86.0).truncate())
        .child(bar)
        .child(text(format!("{pct:.0}%")).font(k.text(META)).color(color).w(36.0))
        .child(text(resets).font(k.text(META)).color(faint()).w(110.0))
}

fn sessions_on(s: &App, set: &Set, k: &Kit) -> Vec<El> {
    s.sessions
        .iter()
        .filter(|x| !x.archived && set.runs(x))
        .take(5)
        .map(|x| {
            let id = x.id.clone();
            row()
                .key(format!("usage-session-{}", x.id))
                .gap(6.0)
                .items_center()
                .hover(agenthail_ui::theme::ink(0.06))
                .radius(6.0)
                .px(4.0)
                .on_press(move |s: &mut App| {
                    close(s);
                    select(s, &id);
                })
                .child(el().size(6.0, 6.0).radius(3.0).fill(if x.limit(s.now).is_some() { attention() } else { faint() }))
                .child(text(x.title()).font(k.text(META)).color(muted()).truncate())
        })
        .collect()
}

fn account_card(s: &App, set: &Set, k: &Kit) -> El {
    let mut c = col()
        .w_full()
        .gap(6.0)
        .padding(10.0)
        .radius(8.0)
        .fill(agenthail_ui::theme::ink(0.04))
        .child(row().gap(8.0).items_center().child(text(set.title()).font(k.text(BODY_BOLD)).color(theme::text()).truncate()).child(el().grow(1.0)).child(text(set.host.clone()).font(k.text(META)).color(faint())));
    c = c.children(set.meters.iter().map(|m| meter_row(s, m, k)));
    if !set.problem.is_empty() {
        c = c.child(text(set.problem.clone()).font(k.text(META)).color(attention()).wrap());
    } else if let Some(proxy) = set.via() {
        c = c.child(text(format!("Runs through the {proxy} proxy; its accounts are below")).font(k.text(META)).color(muted()));
    } else if set.meters.is_empty() {
        c = c.child(text("No current reading").font(k.text(META)).color(faint()));
    }
    c.children(sessions_on(s, set, k))
}

fn proxy_account(s: &App, group: &ProxyGroup, a: &ProxyAccount, k: &Kit) -> El {
    let change = |set: Prefer| Change { proxy: group.proxy.id.clone(), account: a.id.clone(), label: a.label.clone(), set, now: false };
    let mut head = row().gap(8.0).items_center().child(text(a.label.clone()).font(k.text(BODY_BOLD)).color(theme::text()).truncate());
    if a.routed {
        head = head.child(text("in use").font(k.text(META)).color(done()));
    }
    if !a.status.is_empty() && a.status != "active" {
        head = head.child(text(a.status.clone()).font(k.text(META)).color(attention()));
    }
    let mut c = col().w_full().gap(6.0).padding(10.0).radius(8.0).fill(agenthail_ui::theme::ink(0.04)).child(head);
    c = c.children(a.meters.iter().map(|m| meter_row(s, m, k)));
    let on = a.set_to_prefer();
    let toggle = if on { change(Prefer::Off) } else { change(Prefer::On) };
    let help = if on && !a.preferred { "Set to prefer, though it doesn't lead routing now; turning it off changes only this account" } else { "Changes only this account's preference" };
    let mut actions = row().gap(8.0).items_center().child(
        Button::new(a.prefer_label())
            .variant(if on { ButtonVariant::Submit } else { ButtonVariant::Neutral })
            .control_size(ControlSize::Small)
            .help(help)
            .on_press(move |s: &mut App| preview(s, toggle.clone()))
            .build(k)
            .key(format!("prefer-{}-{}", group.proxy.id, a.id)),
    );
    if group.has_peers(a) {
        let only = change(Prefer::Only);
        actions = actions.child(
            Button::new("Prefer only this")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .help(format!("Prefers this account and turns off the other {} accounts on this proxy", a.provider))
                .on_press(move |s: &mut App| preview(s, only.clone()))
                .build(k)
                .key(format!("prefer-only-{}-{}", group.proxy.id, a.id)),
        );
    }
    let (status, label, help) = if a.disabled() { (Prefer::Enable, "Enable", "Lets the proxy send this account requests again") } else { (Prefer::Disable, "Disable", "Stops the proxy sending this account any requests until you enable it") };
    let status = change(status);
    actions = actions.child(
        Button::new(label)
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .help(help)
            .on_press(move |s: &mut App| preview(s, status.clone()))
            .build(k)
            .key(format!("status-{}-{}", group.proxy.id, a.id)),
    );
    if let Some(on) = a.set_on.as_ref().filter(|o| !o.is_empty()) {
        actions = actions.child(text(format!("set on {on}")).font(k.text(META)).color(faint()));
    }
    c.child(actions)
}

fn panel(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let mut body = col().w_full().gap(10.0);
    if let Some(error) = &s.accounts.refresh_error {
        body = body.child(text(format!("Couldn't refresh usage, so these readings may be out of date: {error}")).font(k.text(META)).color(failed()).wrap());
    }
    match &s.accounts.sets {
        None => body = body.child(text("Reading usage…").font(k.text(META)).color(muted())),
        Some(Err(error)) => body = body.child(text(error.clone()).font(k.text(META)).color(failed()).wrap()),
        Some(Ok(sets)) => {
            let plain = prefer::accounts(sets);
            if !plain.is_empty() {
                body = body.child(text("ACCOUNTS").font(k.text(LABEL)).color(faint())).children(plain.into_iter().map(|set| account_card(s, set, k)));
            }
            for group in prefer::proxies(sets) {
                let heading = if group.local { format!("{} PROXY", group.proxy.name.to_uppercase()) } else { format!("{} PROXY · READ FROM {}", group.proxy.name.to_uppercase(), group.host.to_uppercase()) };
                body = body.child(text(heading).font(k.text(LABEL)).color(faint()).pt(4.0));
                body = body.children(group.accounts.iter().map(|a| proxy_account(s, &group, a, k)));
                if !group.problem.is_empty() {
                    body = body.child(text(group.problem.clone()).font(k.text(META)).color(attention()).wrap());
                }
            }
            if let Some(holder) = &s.accounts.pool {
                body = body.child(add_row(s, holder, k));
            }
            if sets.is_empty() {
                body = body.child(text("No usage has been read yet.").font(k.text(META)).color(muted()));
            }
        }
    }
    let scroll = col().key("usage-scroll").w_full().max_h(520.0).px(16.0).scroll(ScrollSpec { stick_bottom: false }).child(body);
    let buttons = row().w_full().px(16.0).py(12.0).child(el().grow(1.0)).child(Button::new("Done").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(close).build(k).key("usage-done"));
    Dialog::new("usage", "Usage").description("Each Claude account's limits, and which accounts a proxy prefers.").open(true).fit().width(460.0).on_close(close).child(scroll).child(buttons).build(k, layer);
}

fn add_row(s: &App, holder: &Holder, k: &Kit) -> El {
    let adding = s.accounts.adding.as_ref();
    let running = adding.is_some_and(|a| a.result.is_none());
    let (line, color) = match adding {
        None => (format!("Signs a Claude account into the pool on {} in your browser.", holder.host_name), muted()),
        Some(Adding { result: Some(Ok(message)), .. }) => (message.clone(), done()),
        Some(Adding { result: Some(Err(message)), .. }) => (message.clone(), failed()),
        Some(Adding { step: Some(Step::Finishing), .. }) => ("Adding the account to the pool…".into(), muted()),
        Some(Adding { step: Some(Step::Browser), .. }) => ("Sign in in your browser; this waits up to 5 minutes.".into(), muted()),
        Some(_) => (format!("Asking {} for a sign-in page…", holder.host_name), muted()),
    };
    let button = if running {
        Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(stop_adding).build(k).key("pool-add-cancel")
    } else {
        Button::new("Add account").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).help("Opens the Claude sign-in page in your default browser").on_press(add_account).build(k).key("pool-add")
    };
    let mut r = row().w_full().gap(8.0).items_center().pt(4.0).child(button).child(text(line).font(k.text(META)).color(color).wrap().grow(1.0));
    if adding.is_some_and(|a| a.result.is_some()) {
        r = r.child(Button::new("Dismiss").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(stop_adding).build(k).key("pool-add-dismiss"));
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

fn sheet(p: &Planning, layer: &mut Vec<El>, k: &Kit) {
    let mut body = col().w_full().gap(6.0).px(16.0);
    let ready = match &p.plan {
        None => {
            body = body.child(text("Reading the proxy…").font(k.text(META)).color(muted()));
            false
        }
        Some(Err(error)) => {
            body = body.child(text(format!("Couldn't preview the change: {error}")).font(k.text(META)).color(failed()).wrap());
            false
        }
        Some(Ok(plan)) => {
            body = body.children(plan.change_lines().into_iter().map(|l| text(l).font(k.text(META)).color(theme::text()).wrap()));
            let affects = plan.affect_lines();
            if !affects.is_empty() {
                body = body.child(text("AFFECTS").font(k.text(LABEL)).color(faint()).pt(6.0)).children(affects.into_iter().map(|l| text(l).font(k.text(META)).color(muted()).wrap()));
            }
            if plan.changes_anything() {
                body = body.children(plan.warnings.iter().map(|w| text(w.clone()).font(k.text(META)).color(attention()).wrap()));
                body = body.children(plan.confirm.clone().filter(|c| !c.is_empty()).map(|c| text(c).font(k.text(META)).color(muted()).wrap()));
            }
            plan.changes_anything()
        }
    };
    if p.change.set == Prefer::Only {
        let switch = Switch::new(p.change.now).label("Move running sessions").description("Releases the sessions on the accounts it turns off; each moves on its next request and rebuilds its prompt cache.").on_toggle(toggle_now).build(k);
        body = body.child(el().h(4.0)).child(switch);
    }
    if let Some(result) = &p.result {
        body = match result {
            Ok(message) => body.child(text(message.clone()).font(k.text(META)).color(done()).wrap()),
            Err(message) => body.child(text(message.clone()).font(k.text(META)).color(failed()).wrap()),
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
    buttons = buttons.child(Button::new(if finished { "Done" } else { "Cancel" }).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).disabled(p.applying).on_press(close_sheet).build(k).key("prefer-cancel"));
    if !finished {
        buttons = buttons.child(Button::new(apply_label).variant(ButtonVariant::Contrast).control_size(ControlSize::Small).disabled(!ready || p.applying).on_press(apply).build(k).key("prefer-apply"));
    }
    Dialog::new("prefer", title(&p.change)).open(true).fit().width(440.0).on_close(close_sheet).child(body).child(buttons).build(k, layer);
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    use super::window::{Kind, shows};
    if s.accounts.open && shows(s, Kind::Accounts) {
        panel(s, layer, k);
    }
    if let Some(p) = s.accounts.planning.as_ref().filter(|_| shows(s, Kind::AccountPlan)) {
        sheet(p, layer, k);
    }
}
