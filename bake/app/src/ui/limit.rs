use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

use feed::catalog::{Client, RespondError, Session};
use feed::limit::{Stop, Target, targets};
use feed::settings::SessionSettings;
use feed::wake::Sender;
use rune::{El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit};

use agenthail_ui::wake::channel;
use super::spacer;
use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY_BOLD, LABEL, META, TITLE, attention, failed, faint, muted};
use crate::{App, session};

pub enum Done {
    Accounts(String, u64, Result<SessionSettings, String>),
    Resumed(String, String, Result<(), RespondError>),
    Switched(String, String, String, Result<(), RespondError>),
}

pub struct Limits {
    pub picking: Option<(String, String)>,
    pub accounts: HashMap<String, Result<SessionSettings, String>>,
    reading: HashMap<String, u64>,
    refresh_error: HashMap<String, String>,
    generation: u64,
    pub busy: HashSet<String>,
    pub note: HashMap<String, (String, bool, String)>,
    pub warnings: Vec<String>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Limits {
    pub fn new() -> Limits {
        let (tx, rx) = channel();
        Limits { picking: None, accounts: HashMap::new(), reading: HashMap::new(), refresh_error: HashMap::new(), generation: 0, busy: HashSet::new(), note: HashMap::new(), warnings: Vec::new(), tx, rx }
    }
}

fn spawn(s: &App, job: impl FnOnce(&Client, &Sender<Done>) + Send + 'static) {
    let Some(client) = s.client.clone() else { return };
    let tx = s.limits.tx.clone();
    std::thread::spawn(move || job(&client, &tx));
}

fn not_sent(s: &mut App) -> bool {
    if s.client.is_none() {
        s.ov.notice = Some("Fixture mode: not sent".into());
        return true;
    }
    false
}

fn failure(what: &str, error: &RespondError) -> String {
    if error.maybe_delivered { format!("{what} may not have gone through: {}", error.message) } else { format!("{what} didn't work: {}", error.message) }
}

fn since(s: &App, id: &str) -> String {
    session(s, id).and_then(|x| x.limit(s.now)).map(|stop| stop.since).unwrap_or_default()
}

fn waiting_since(s: &App, id: &str) -> Option<String> {
    session(s, id).filter(|x| !x.read_only).and_then(|x| x.limit(s.now)).filter(|stop| stop.held && stop.waiting).map(|stop| stop.since)
}

fn current(s: &App, id: &str, since: &str) -> bool {
    waiting_since(s, id).as_deref() == Some(since)
}

fn note(s: &mut App, id: &str, since: String, text: String, bad: bool) {
    if bad {
        s.limits.note.remove(id);
        let title = session(s, id).map(|x| x.title()).unwrap_or_default();
        s.limits.warnings.push(format!("{title}: {text}"));
        crate::over::tell_window(s, id, text);
        return;
    }
    s.limits.note.insert(id.to_string(), (text, bad, since));
}

fn resume(s: &mut App, id: &str) {
    if not_sent(s) || !s.limits.busy.insert(id.to_string()) {
        return;
    }
    s.limits.note.remove(id);
    let (id, stop) = (id.to_string(), since(s, id));
    spawn(s, move |c, tx| {
        let _ = tx.send(Done::Resumed(id.clone(), stop, c.limit_resume(&id)));
    });
}

fn open_picker(s: &mut App, id: &str) {
    let Some(stop) = waiting_since(s, id) else { return };
    if !super::window::may_open(s, super::window::Kind::LimitPick) {
        return;
    }
    s.limits.picking = Some((id.to_string(), stop));
    if s.client.is_none() {
        return;
    }
    s.limits.generation += 1;
    let generation = s.limits.generation;
    s.limits.reading.insert(id.to_string(), generation);
    let id = id.to_string();
    spawn(s, move |c, tx| {
        let settings = c.session_settings(&id).map_err(|e| e.to_string());
        let _ = tx.send(Done::Accounts(id, generation, settings));
    });
}

fn switch(s: &mut App, id: &str, since: &str, account: String, name: String) {
    use super::window::{Kind, shows};
    if shows(s, Kind::LimitPick) {
        s.limits.picking = None;
    }
    if !current(s, id, since) {
        crate::over::say_on(s, id, "The session's usage stop changed, so it kept its account. Check it again.".into());
        return;
    }
    if not_sent(s) || !s.limits.busy.insert(id.to_string()) {
        return;
    }
    let stop = since.to_string();
    note(s, id, stop.clone(), format!("Switching to {name}…"), false);
    let id = id.to_string();
    spawn(s, move |c, tx| {
        let result = c.limit_switch(&id, Some(&account));
        let _ = tx.send(Done::Switched(id, stop, name, result));
    });
}

fn settled(s: &mut App, done: Done) {
    match done {
        Done::Accounts(id, generation, _) if s.limits.reading.get(&id) != Some(&generation) => {}
        Done::Accounts(id, _, settings) => {
            s.limits.reading.remove(&id);
            match settings {
                Err(error) if matches!(s.limits.accounts.get(&id), Some(Ok(_))) => {
                    s.limits.refresh_error.insert(id, error);
                }
                settings => {
                    s.limits.refresh_error.remove(&id);
                    s.limits.accounts.insert(id, settings);
                }
            }
        }
        Done::Resumed(id, stop, result) => {
            s.limits.busy.remove(&id);
            if result.is_ok() {
                super::session_menu::changed(s, &id);
            }
            let (text, bad) = match result {
                Ok(()) => ("Asked it to continue".to_string(), false),
                Err(error) => (failure("Resuming", &error), true),
            };
            note(s, &id, stop, text, bad);
        }
        Done::Switched(id, stop, name, result) => {
            s.limits.busy.remove(&id);
            s.limits.accounts.remove(&id);
            s.limits.refresh_error.remove(&id);
            match result {
                Ok(()) => {
                    super::session_menu::changed(s, &id);
                    note(s, &id, stop, format!("Switched to {name}"), false);
                }
                Err(error) => note(s, &id, stop, failure("Switching", &error), true),
            }
        }
    }
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    while let Ok(done) = s.limits.rx.try_recv() {
        changed = true;
        settled(s, done);
    }
    if s.limits.picking.as_ref().is_some_and(|(id, since)| !current(s, id, since)) {
        s.limits.picking = None;
        changed = true;
    }
    changed
}

fn button(label: impl Into<String>, variant: ButtonVariant, disabled: bool) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Small).disabled(disabled)
}

pub(crate) fn card(s: &App, x: &Session, stop: &Stop, k: &Kit) -> El {
    let busy = s.limits.busy.contains(&x.id);
    let mut body = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(text("USAGE LIMIT").font(k.text(LABEL)).color(attention()))
        .child(text(stop.label.clone()).font(k.text(TITLE)).color(theme::text()).wrap());
    if !x.display.detail.is_empty() && x.display.detail != stop.label {
        body = body.child(text(x.display.detail.clone()).font(k.text(META)).color(muted()).wrap());
    }
    if stop.held && !x.read_only {
        let mut actions = row().gap(8.0).pt(4.0).items_center().flex_wrap();
        let id = x.id.clone();
        actions = actions.child(button("Resume now", ButtonVariant::Submit, busy).icon(&icons::ROTATE).help("Send the session its queued messages, or ask it to continue, now").on_press(move |s: &mut App| resume(s, &id)).build(k).key("limit-resume"));
        if let Some(offer) = stop.offer.as_ref().filter(|_| stop.waiting) {
            let (id, since, account, name) = (x.id.clone(), stop.since.clone(), offer.account.clone(), offer.name());
            let help = match offer.reason.as_deref().filter(|r| !r.is_empty()) {
                Some(reason) => format!("Continue this session under {name}: {reason}"),
                None => format!("Continue this session under {name}"),
            };
            actions = actions.child(
                button(format!("Switch to {name}"), ButtonVariant::Neutral, busy)
                    .icon(&icons::ARROW_RIGHT)
                    .help(help)
                    .on_press(move |s: &mut App| switch(s, &id, &since, account.clone(), name.clone()))
                    .build(k)
                    .key("limit-switch"),
            );
        }
        let id = x.id.clone();
        actions = actions.children(stop.waiting.then(|| button("Another account…", ButtonVariant::Ghost, busy).help("Pick the account of its proxy this session continues under").on_press(move |s: &mut App| open_picker(s, &id)).build(k).key("limit-pick")));
        actions = actions.child(spacer()).child(Button::new("Usage").variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small).icon(&icons::ACTIVITY).on_press(super::accounts::open).build(k).key("limit-usage"));
        body = body.child(actions);
    }
    if let Some((note, bad, _)) = s.limits.note.get(&x.id).filter(|n| n.2 == stop.since) {
        body = body.child(text(note.clone()).font(k.text(META)).color(if *bad { failed() } else { muted() }).wrap());
    }
    let card_el = row()
        .key("limit-card")
        .w_full()
        .max_w(agenthail_ui::page::metrics().column_max)
        .gap(14.0)
        .items_start()
        .px(18.0)
        .py(16.0)
        .radius(16.0)
        .linear_gradient(135.0, [(0.0, attention().alpha(0.14)), (1.0, attention().alpha(0.03))])
        .border_gradient(1.0, attention().alpha(0.5), attention().alpha(0.12))
        .child(col().size(34.0, 34.0).radius(10.0).items_center().justify_center().fill(attention().alpha(0.18)).child(icon(&icons::GAUGE, k.text_size(17.0)).color(attention())))
        .child(body);
    col().w_full().items_center().px(32.0).pb(12.0).child(card_el)
}

fn target_row(id: &str, since: &str, t: &Target, busy: bool, k: &Kit) -> El {
    let usable = !t.full && !busy;
    let mut name = row().gap(8.0).items_center().child(text(t.name.clone()).font(k.text(BODY_BOLD)).color(if usable { theme::text() } else { faint() }).truncate());
    if t.offered {
        name = name.child(row().px(7.0).py(2.0).radius(6.0).fill(attention().alpha(0.2)).child(text("Suggested").font(k.text(META)).color(attention())));
    }
    let detail = if t.full { Some("Out of usage".to_string()) } else { t.detail.clone() };
    let mut r = row()
        .key(format!("limit-target-{}", t.account))
        .w_full()
        .gap(12.0)
        .items_center()
        .px(12.0)
        .py(9.0)
        .radius(10.0)
        .fill(agenthail_ui::theme::ink(0.04))
        .border(1.0, agenthail_ui::theme::ink(0.08))
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(name).children(detail.map(|d| text(d).font(k.text(META)).color(muted()).truncate())));
    if usable {
        let (id, since, account, name) = (id.to_string(), since.to_string(), t.account.clone(), t.name.clone());
        r = r.hover(agenthail_ui::theme::ink(0.09)).on_press(move |s: &mut App| switch(s, &id, &since, account.clone(), name.clone()));
        r = r.child(icon(&icons::ARROW_RIGHT, k.text_size(13.0)).color(faint()));
    } else {
        r = r.opacity(0.6);
    }
    r
}

fn picker(s: &App, id: &str, since: &str, layer: &mut Vec<El>, k: &Kit) {
    let Some(x) = session(s, id) else { return };
    let busy = s.limits.busy.contains(id);
    let mut body = col().w_full().gap(6.0).px(16.0).pb(16.0);
    let mut now_on = None;
    match s.limits.accounts.get(id) {
        None if s.client.is_some() => body = body.child(text("Reading the accounts of its proxy…").font(k.text(META)).color(muted())),
        None => {}
        Some(Err(error)) => body = body.child(text(format!("Couldn't read the accounts: {error}")).font(k.text(META)).color(failed()).wrap()),
        Some(Ok(settings)) => match &settings.account {
            None => {
                let why = settings.unavailable.get("account").cloned().unwrap_or_else(|| "it doesn't run through an account proxy".into());
                body = body.child(text(format!("This session can't switch accounts: {why}")).font(k.text(META)).color(muted()).wrap());
            }
            Some(account) => {
                let offer = x.limit(s.now).and_then(|stop| stop.offer);
                let list = targets(&Stop { label: String::new(), waiting: true, held: true, offer, since: since.to_string() }, account);
                if list.is_empty() {
                    body = body.child(text("Its proxy has no other account.").font(k.text(META)).color(muted()).wrap());
                }
                body = body.children(list.iter().map(|t| target_row(id, since, t, busy, k)));
                now_on = Some(account.current.label.clone()).filter(|l| !l.is_empty());
            }
        },
    }
    if let Some(error) = s.limits.refresh_error.get(id) {
        body = body.child(text(format!("Couldn't refresh the accounts, so this list may be out of date: {error}")).font(k.text(META)).color(failed()).wrap());
    } else if s.limits.reading.contains_key(id) && s.limits.accounts.contains_key(id) {
        body = body.child(text("Checking for changes…").font(k.text(META)).color(faint()));
    }
    if let Some(label) = now_on {
        body = body.child(text(format!("Now under {label}")).font(k.text(META)).color(faint()).pt(4.0));
    }
    body = body.child(row().w_full().pt(6.0).child(el().grow(1.0)).child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.limits.picking = None).build(k).key("limit-pick-cancel")));
    Dialog::new("limit-pick", format!("Switch {} to another account", x.title()))
        .description("It continues here under the account you pick, through the same proxy.")
        .open(true)
        .fit()
        .width(440.0)
        .on_close(|s: &mut App| s.limits.picking = None)
        .child(body)
        .build(k, layer);
}

fn warnings(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let mut stack = col().gap(8.0).w(420.0);
    for (i, warning) in s.limits.warnings.iter().enumerate() {
        let toast = rune_kit::Toast::new(format!("switch-warning-{i}"), warning.clone()).icon(k, &icons::GAUGE).on_close(move |s: &mut App| {
            if i < s.limits.warnings.len() {
                s.limits.warnings.remove(i);
            }
        });
        stack = stack.child(toast.closable().build(k));
    }
    layer.push(col().absolute(0.0, 0.0).w_full().h_full().items_end().justify_start().padding(24.0).child(stack));
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit, main: bool) {
    use super::window::{Kind, shows};
    if main && !s.limits.warnings.is_empty() {
        warnings(s, layer, k);
    }
    if let Some((id, since)) = s.limits.picking.as_ref().filter(|_| shows(s, Kind::LimitPick)) {
        picker(s, id, since, layer, k);
    }
}
