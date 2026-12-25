use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use feed::catalog::{RespondError, Session};
use feed::inspect::{self, GoalAct, LifecycleAct, LifecycleResult, Metadata};
use feed::wake::Sender;
use rune::{El, ScrollSpec, TextEdit, Tx, col, el, icon, row, text, text_input};
use agenthail_ui::dialog::Dialog;
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use time::OffsetDateTime;

use agenthail_ui::wake::channel;
use super::rail::rail_section;
use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY, META, CAPTION, ink, you, fail, ink3, ink2, hover};
use crate::{App, session};

pub enum Done {
    Goal(String, u64, GoalAct, Result<bool, RespondError>),
    Life(String, u64, LifecycleAct, bool, super::window::Id, Result<LifecycleResult, RespondError>),
    Status(String, u64, Result<LifecycleResult, RespondError>),
}

#[derive(Default)]
struct Process {
    running: HashMap<u64, LifecycleAct>,
    status: Option<LifecycleResult>,
    outcome: Option<String>,
    logs: Option<String>,
    error: Option<String>,
}

const CATCH_UP: std::time::Duration = std::time::Duration::from_secs(30);

struct Missed {
    after: u64,
    asked: Option<std::time::Instant>,
    kinds: std::collections::HashSet<&'static str>,
}

pub struct Editing {
    pub session: String,
    pub act: GoalAct,
    pub text: TextEdit,
}

pub struct Inspect {
    meta: HashMap<String, Metadata>,
    reads: inspect::Reads,
    process: HashMap<String, Process>,
    goal_busy: HashMap<String, std::collections::HashSet<u64>>,
    goal_note: HashMap<String, (bool, String)>,
    overlay: inspect::Overlay,
    expanded: std::collections::HashSet<String>,
    missed: HashMap<String, Missed>,
    merged: HashMap<String, (u64, u64)>,
    pub editing: Option<Editing>,
    pub logs: Option<(String, String)>,
    seq: u64,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Inspect {
    pub fn new() -> Inspect {
        let (tx, rx) = channel();
        Inspect { meta: HashMap::new(), reads: inspect::Reads::default(), process: HashMap::new(), goal_busy: HashMap::new(), goal_note: HashMap::new(), overlay: inspect::Overlay::default(), expanded: Default::default(), missed: Default::default(), merged: HashMap::new(), editing: None, logs: None, seq: 0, tx, rx }
    }
}

fn showing(s: &App, id: &str) -> bool {
    super::follow::has(s, id, super::follow::FACTS)
}

fn spawn(s: &App, job: impl FnOnce(&feed::catalog::Client) -> Done + Send + 'static) -> bool {
    let Some(client) = s.hosts.client().cloned() else { return false };
    let tx = s.inspect.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job(&client));
    });
    true
}

pub fn load(s: &mut App, id: &str) {
    keep_shown(s);
    s.inspect.overlay.hold(id);
}

pub(crate) fn rekey(s: &mut App, old: &str, new: &str) {
    let collided = s.inspect.overlay.rekey(old, new);
    if collided {
        s.inspect.merged.insert(old.to_string(), (s.inspect.reads.issued(), s.inspect.seq));
    }
    s.inspect.reads.rekey(old, new);
    carry(&mut s.inspect.meta, old, new, collided);
    if let Some(gone) = s.inspect.process.remove(old) {
        let into = s.inspect.process.entry(new.to_string()).or_default();
        into.running.extend(gone.running);
        if !collided {
            into.status = into.status.take().or(gone.status);
            into.outcome = into.outcome.take().or(gone.outcome);
            into.logs = into.logs.take().or(gone.logs);
            into.error = into.error.take().or(gone.error);
        }
    }
    if let Some(gone) = s.inspect.goal_busy.remove(old) {
        s.inspect.goal_busy.entry(new.to_string()).or_default().extend(gone);
    }
    carry(&mut s.inspect.goal_note, old, new, collided);
    crate::move_member(&mut s.inspect.expanded, old, new);
    if let Some(gone) = s.inspect.missed.remove(old) {
        let miss = s.inspect.missed.entry(new.to_string()).or_insert_with(|| Missed { after: gone.after, asked: None, kinds: Default::default() });
        miss.after = miss.after.max(gone.after);
        miss.asked = None;
        miss.kinds.extend(gone.kinds);
    }
    if let Some(editing) = s.inspect.editing.as_mut().filter(|e| e.session == old) {
        editing.session = new.to_string();
        if collided {
            s.inspect.editing = None;
        }
    }
    if let Some(logs) = s.inspect.logs.as_mut().filter(|(id, _)| id == old) {
        logs.0 = new.to_string();
        if collided {
            s.inspect.logs = None;
        }
    }
    super::session_menu::rekey_context(s, old, new, collided);
    if collided {
        miss(s, new, &["goal", "context"]);
    }
}

pub(crate) fn carry<V>(map: &mut HashMap<String, V>, old: &str, new: &str, collided: bool) {
    match collided {
        true => drop(map.remove(old)),
        false => crate::move_key(map, old, new),
    }
}

pub(crate) fn asked_before_merge(s: &App, asked: &str, ticket: u64) -> bool {
    s.inspect.merged.get(asked).is_some_and(|(read, _)| ticket <= *read)
}

fn acted_before_merge(s: &App, asked: &str, token: u64) -> bool {
    s.inspect.merged.get(asked).is_some_and(|(_, act)| token <= *act)
}

fn current(s: &App, id: &str) -> String {
    feed::composer::current(&s.rekeyed, id).to_string()
}

fn catch_up(s: &mut App) {
    let due: Vec<String> = s.inspect.missed.iter().filter(|(id, m)| showing(s, id) && !s.missing.contains_key(*id) && m.asked.is_none_or(|at| agenthail_ui::wake::due_after(at, CATCH_UP))).map(|(id, _)| id.clone()).collect();
    for id in due {
        if let Some(miss) = s.inspect.missed.get_mut(&id) {
            let now = std::time::Instant::now();
            miss.asked = Some(now);
            agenthail_ui::wake::by(now + CATCH_UP);
        }
        metadata_moved(s, &id);
    }
}

pub(crate) fn caught_up(s: &mut App, id: &str, kind: &str, ticket: u64) -> bool {
    let Some(miss) = s.inspect.missed.get_mut(id).filter(|m| ticket > m.after) else { return false };
    let moved = miss.kinds.remove(kind);
    if miss.kinds.is_empty() {
        s.inspect.missed.remove(id);
    }
    moved
}

pub fn keep_shown(s: &mut App) {
    let held = super::window::held_anywhere(s);
    s.inspect.overlay.keep(&held);
    s.inspect.meta.retain(|k, _| held.contains(k));
    s.inspect.reads.keep_only(&held);
    s.inspect.expanded.retain(|k| held.contains(k));
    s.inspect.missed.retain(|k, _| held.contains(k));
    s.inspect.merged.retain(|old, _| s.rekeyed.contains_key(old));
}

pub(crate) fn ticket(s: &mut App) -> u64 {
    s.inspect.reads.ticket()
}

pub(crate) fn read(s: &mut App, id: &str, ticket: u64, result: Result<Metadata, String>) -> bool {
    let stale = asked_before_merge(s, id, ticket);
    let id = &current(s, id);
    let held = super::window::held_anywhere(s).iter().any(|x| x == id);
    let mut moved = false;
    if held && !stale && s.inspect.reads.accept(id, ticket) {
        let old = s.inspect.meta.get(id);
        let data = match result {
            Ok(data) => data.after(old),
            Err(error) => Metadata::failed(old, error),
        };
        let data = if streamed_since(s, id, "goal", ticket) { data.keep_goal(s.inspect.meta.get(id)) } else { data };
        let goal = !data.goal_failed;
        moved |= crate::differs::put(&mut s.inspect.meta, id.to_string(), data);
        if goal {
            moved |= caught_up(s, id, "goal", ticket);
        }
    }
    if s.inspect.reads.landed(id, ticket) {
        metadata_moved(s, id);
    }
    moved
}

pub(crate) fn streamed(s: &mut App, id: &str, x: feed::wire::Streamed) {
    let shown = showing(s, id) && !s.missing.contains_key(id);
    let kind = match x {
        feed::wire::Streamed::Context(_) => "context",
        feed::wire::Streamed::Goal(_) => "goal",
    };
    let at = s.inspect.reads.issued();
    if !s.inspect.overlay.stream(id, kind, shown, at) {
        if !shown {
            miss(s, id, &[kind]);
        }
        return;
    }
    caught_up(s, id, kind, at + 1);
    match x {
        feed::wire::Streamed::Context(usage) => super::session_menu::streamed_context(s, id, usage),
        feed::wire::Streamed::Goal(goal) => {
            let meta = s.inspect.meta.entry(id.to_string()).or_default();
            meta.goal = goal;
            meta.goal_failed = false;
        }
    }
}

fn miss(s: &mut App, id: &str, kinds: &[&'static str]) {
    if !super::window::held_anywhere(s).iter().any(|x| x == id) {
        return;
    }
    let after = s.inspect.reads.issued();
    let miss = s.inspect.missed.entry(id.to_string()).or_insert_with(|| Missed { after, asked: None, kinds: Default::default() });
    miss.after = after;
    miss.asked = None;
    miss.kinds.extend(kinds);
}

pub(crate) fn streamed_since(s: &App, id: &str, kind: &str, ticket: u64) -> bool {
    s.inspect.overlay.streamed_since(id, kind, ticket)
}

#[cfg(test)]
pub fn is_streamed(s: &App, id: &str, kind: &str) -> bool {
    s.inspect.overlay.holds(id, kind)
}

#[cfg(test)]
pub fn goal_of(s: &App, id: &str) -> Option<String> {
    s.inspect.meta.get(id).and_then(|m| m.goal.as_ref()).map(|g| g.objective.clone())
}

#[cfg(test)]
pub fn settle(s: &mut App, done: Done) {
    settled(s, done);
}

#[cfg(test)]
pub fn start(s: &mut App, id: &str, life: Option<LifecycleAct>) -> u64 {
    s.inspect.seq += 1;
    let token = s.inspect.seq;
    match life {
        Some(act) => drop(s.inspect.process.entry(id.to_string()).or_default().running.insert(token, act)),
        None => drop(s.inspect.goal_busy.entry(id.to_string()).or_default().insert(token)),
    }
    token
}

#[cfg(test)]
pub fn busy(s: &App, id: &str) -> (bool, bool) {
    (s.inspect.goal_busy.contains_key(id), s.inspect.process.get(id).is_some_and(|p| !p.running.is_empty()))
}

#[cfg(test)]
pub fn status_of(s: &App, id: &str) -> Option<String> {
    s.inspect.process.get(id).and_then(|p| p.status.as_ref()).and_then(|r| r.state.clone())
}

#[cfg(test)]
pub fn note_of(s: &App, id: &str) -> Option<String> {
    s.inspect.goal_note.get(id).map(|(_, n)| n.clone())
}

#[cfg(test)]
pub fn holds_any(s: &App, id: &str) -> bool {
    s.inspect.overlay.holds(id, "goal") || s.inspect.overlay.holds(id, "context")
}

#[cfg(test)]
pub fn missed(s: &App, id: &str) -> bool {
    s.inspect.missed.contains_key(id)
}

#[cfg(test)]
pub fn has_meta(s: &App, id: &str) -> bool {
    s.inspect.meta.contains_key(id)
}

#[cfg(test)]
pub fn expanded(s: &App, id: &str) -> bool {
    s.inspect.expanded.contains(id)
}

#[cfg(test)]
pub fn expand(s: &mut App, id: &str) {
    s.inspect.expanded.insert(id.to_string());
}

pub(crate) fn returned(s: &mut App, id: &str) {
    miss(s, id, &["goal", "context"]);
}

pub(crate) fn context_moved(s: &mut App, id: &str) {
    if s.missing.contains_key(id) {
        return;
    }
    if showing(s, id) {
        metadata_moved(s, id);
    } else {
        miss(s, id, &["context"]);
    }
}

pub(crate) fn metadata_moved(s: &mut App, id: &str) {
    if !showing(s, id) || s.hosts.client().is_none() || !s.inspect.reads.want(id) {
        return;
    }
    let ticket = super::session_menu::reread(s, id);
    s.inspect.reads.started(id, ticket);
}

fn goal_act(s: &mut App, id: &str, act: GoalAct, typed: &str) -> bool {
    if s.hosts.client().is_none() {
        s.ov.notice = Some("Fixture mode: not sent".into());
        return false;
    }
    if s.inspect.goal_busy.contains_key(id) || !session(s, id).is_some_and(|x| inspect::goal_controls(x).editable) {
        return false;
    }
    s.inspect.seq += 1;
    let token = s.inspect.seq;
    s.inspect.goal_busy.entry(id.to_string()).or_default().insert(token);
    s.inspect.goal_note.remove(id);
    let (id, typed) = (id.to_string(), typed.to_string());
    spawn(s, move |c| Done::Goal(id.clone(), token, act, c.goal(&id, act, &typed)))
}

fn press_goal(s: &mut App, id: &str, act: GoalAct) {
    if !act.takes_text() {
        goal_act(s, id, act, "");
        return;
    }
    let goal = s.inspect.meta.get(id).and_then(|d| d.goal.clone());
    let start = match act {
        GoalAct::Edit => goal.map(|g| g.objective).unwrap_or_default(),
        GoalAct::Budget => goal.and_then(|g| g.token_budget).map(|b| b.to_string()).unwrap_or_default(),
        _ => String::new(),
    };
    if !super::window::may_open(s, super::window::Kind::Editor) {
        return;
    }
    let mut text = TextEdit::new(&start);
    text.focused = true;
    s.chat_mut().composer.focused = false;
    s.inspect.editing = Some(Editing { session: id.to_string(), act, text });
}

fn close_editor(s: &mut App) {
    s.inspect.editing = None;
}

fn budget_of(s: &App, id: &str) -> Option<i64> {
    s.inspect.meta.get(id).and_then(|d| d.goal.as_ref()).and_then(|g| g.token_budget)
}

fn save_editor(s: &mut App) {
    let Some(editing) = s.inspect.editing.as_ref() else { return };
    let (id, act, typed) = (editing.session.clone(), editing.act, editing.text.text.clone());
    if !showing(s, &id) || !inspect::can_save(act, &typed, budget_of(s, &id)) {
        if !showing(s, &id) {
            close_editor(s);
        }
        return;
    }
    goal_act(s, &id, act, &typed);
    close_editor(s);
}

pub(crate) fn run(s: &mut App, id: &str, act: LifecycleAct, tell: bool) {
    if s.hosts.client().is_none() {
        s.ov.notice = Some("Fixture mode: not sent".into());
        return;
    }
    if !session(s, id).is_some_and(|x| act.offered(inspect::lifecycle(x))) {
        return;
    }
    let asker = s.windows.current();
    s.inspect.seq += 1;
    let fresh = s.inspect.seq;
    let p = s.inspect.process.entry(id.to_string()).or_default();
    if !p.running.is_empty() {
        return;
    }
    p.running.insert(fresh, act);
    p.outcome = None;
    let id = id.to_string();
    spawn(s, move |c| Done::Life(id.clone(), fresh, act, tell, asker, c.lifecycle(&id, act)));
}

pub(crate) fn acting(s: &App, id: &str) -> (bool, Option<String>) {
    let p = s.inspect.process.get(id);
    (p.is_some_and(|p| !p.running.is_empty()), p.and_then(|p| p.error.clone()))
}

fn failure(error: &RespondError) -> String {
    if error.maybe_delivered { format!("It may have gone through: {}", error.message) } else { error.message.clone() }
}

fn settled(s: &mut App, done: Done) {
    match done {
        Done::Goal(id, token, act, result) => {
            let stale = acted_before_merge(s, &id, token);
            let id = current(s, &id);
            if let Some(busy) = s.inspect.goal_busy.get_mut(&id) {
                busy.remove(&token);
                if busy.is_empty() {
                    s.inspect.goal_busy.remove(&id);
                }
            }
            if stale {
                return;
            }
            let note = match result {
                Ok(true) => None,
                Ok(false) => Some((false, format!("{} was sent, not confirmed yet.", act.doing()))),
                Err(error) => Some((true, format!("{} didn't work: {}", act.doing(), failure(&error)))),
            };
            if let Some(note) = note {
                if note.0 {
                    crate::over::tell_window(s, &id, note.1.clone());
                }
                s.inspect.goal_note.insert(id.clone(), note);
            }
            metadata_moved(s, &id);
        }
        Done::Life(id, ticket, act, tell, asker, result) => {
            let stale = acted_before_merge(s, &id, ticket);
            let id = current(s, &id);
            let to = super::window::asker_or_showing(s, asker, &id);
            let elsewhere = (to.is_none() || super::window::is_open(s, super::window::Kind::Logs)).then(|| session(s, &id).map(|x| x.title()).unwrap_or_default());
            let restart_title = (act == LifecycleAct::Restart).then(|| session(s, &id).map(|x| x.title()).unwrap_or_default());
            let Some(p) = s.inspect.process.get_mut(&id).filter(|p| p.running.contains_key(&ticket)) else { return };
            p.running.remove(&ticket);
            if stale {
                return;
            }
            let mut told = result.as_ref().err().map(|error| (id.clone(), format!("{} didn't work: {}", act.label(), failure(error)), false));
            if tell || elsewhere.is_some() {
                let line = match &result {
                    Ok(r) if act == LifecycleAct::Status => Some(r.line()).filter(|l| !l.is_empty()),
                    Ok(r) if act == LifecycleAct::Resume && r.unchanged == Some(true) => Some(inspect::RESUME_UNCHANGED.to_string()),
                    Ok(_) if act == LifecycleAct::Logs && elsewhere.is_some() => Some("Logs are ready in its Process section.".to_string()),
                    Ok(_) => act.done().map(str::to_string),
                    Err(error) => Some(format!("{} didn't work: {}", act.label(), failure(error))),
                };
                if let Some(line) = line {
                    let named = elsewhere.clone().or_else(|| restart_title.clone());
                    let said = match &named {
                        Some(title) if !title.is_empty() => format!("{title}: {line}"),
                        _ => line,
                    };
                    told = Some((id.clone(), said, true));
                }
            }
            match result {
                Ok(result) => {
                    p.error = None;
                    p.outcome = if act == LifecycleAct::Resume && result.unchanged == Some(true) { Some(inspect::RESUME_UNCHANGED.to_string()) } else { act.done().map(str::to_string) };
                    match act {
                        LifecycleAct::Status => p.status = Some(result),
                        LifecycleAct::Logs if elsewhere.is_some() => p.logs = Some(result.output.unwrap_or_default()),
                        LifecycleAct::Logs => {
                            s.inspect.logs = Some((id.clone(), result.output.unwrap_or_default()));
                            if let Some(w) = to {
                                super::window::give(s, super::window::Kind::Logs, w);
                            }
                        }
                        _ if session(s, &id).is_some_and(|x| inspect::lifecycle(x).status) => {
                            s.inspect.seq += 1;
                            let fresh = s.inspect.seq;
                            if let Some(p) = s.inspect.process.get_mut(&id) {
                                p.running.insert(fresh, LifecycleAct::Status);
                            }
                            spawn(s, move |c| Done::Status(id.clone(), fresh, c.lifecycle(&id, LifecycleAct::Status)));
                        }
                        _ => {}
                    }
                }
                Err(error) => p.error = Some(failure(&error)),
            }
            match told {
                Some((id, said, true)) => crate::over::say_on(s, &id, said),
                Some((id, said, false)) => crate::over::tell_window(s, &id, said),
                None => {}
            }
        }
        Done::Status(id, ticket, result) => {
            let stale = acted_before_merge(s, &id, ticket);
            let id = current(s, &id);
            let Some(p) = s.inspect.process.get_mut(&id).filter(|p| p.running.contains_key(&ticket)) else { return };
            p.running.remove(&ticket);
            if stale {
                return;
            }
            match result {
                Ok(result) => p.status = Some(result),
                Err(error) => p.error = Some(format!("Couldn't read its status: {}", failure(&error))),
            }
        }
    }
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    while let Ok(done) = s.inspect.rx.try_recv() {
        changed = true;
        settled(s, done);
    }
    catch_up(s);
    if let Some(editing) = &s.inspect.editing
        && (!showing(s, &editing.session) || !session(s, &editing.session).is_some_and(|x| inspect::goal_controls(x).editable))
    {
        close_editor(s);
        changed = true;
    }
    if let Some((id, output)) = s.inspect.logs.as_ref().filter(|(id, _)| !showing(s, id)).cloned() {
        s.inspect.logs = None;
        s.inspect.process.entry(id).or_default().logs = Some(output);
        changed = true;
    }
    changed
}

fn small(label: &str, key: String, variant: ButtonVariant, disabled: bool, on: impl Fn(&mut App) + 'static, k: &Kit) -> El {
    Button::new(label).variant(variant).control_size(ControlSize::Small).disabled(disabled).on_press(on).build(k).key(key)
}

fn goal_section(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let can = inspect::goal_controls(x);
    let data = s.inspect.meta.get(&x.id);
    let goal = data.and_then(|d| d.goal.as_ref());
    let unknown = super::complete::unknown_goals(s, &x.id);
    if goal.is_none() && unknown.is_empty() && (!can.editable || data.is_none_or(|d| d.goal_failed)) {
        return None;
    }
    let busy = s.inspect.goal_busy.contains_key(&x.id);
    let buttons = row().w_full().flex_wrap().gap(6.0).children(inspect::goal_buttons(goal, can).into_iter().map(|(act, label)| {
        let id = x.id.clone();
        let variant = if act == GoalAct::Clear { ButtonVariant::Ghost } else { ButtonVariant::Neutral };
        small(label, format!("goal-{}", act.action()), variant, busy, move |s: &mut App| press_goal(s, &id, act), k)
    }));
    let interrupted: Vec<El> = unknown
        .into_iter()
        .enumerate()
        .map(|(i, again)| {
            let (id, shown) = (x.id.clone(), again.clone());
            col().w_full().gap(4.0).key(format!("goal-interrupted-{i}")).child(text(shown).font(k.text(META)).color(theme::ink()).wrap().w_full()).child(small(super::complete::GOAL_AS_NEW, format!("goal-again-as-new-{i}"), ButtonVariant::Neutral, busy, move |s: &mut App| super::complete::goal_as_new(s, &id, &again), k))
        })
        .collect();
    let mut body = col().w_full().gap(8.0);
    if let Some(goal) = goal {
        let tint = if goal.needs_attention() { you() } else { ink2() };
        let status = row().gap(5.0).items_center().px(7.0).py(2.0).radius(9.0).fill(hover()).child(icon(&icons::TARGET, k.text_size(11.0)).color(tint)).child(text(goal.display_status()).font(k.text(META)).color(tint));
        let long = goal.objective.len() > 240 || goal.objective.lines().count() > 4;
        let expanded = s.inspect.expanded.contains(&x.id);
        let objective = text(goal.objective.clone()).font(k.text(BODY)).color(theme::ink()).wrap().w_full();
        body = body.child(row().w_full().child(el().grow(1.0)).child(status)).child(if expanded || !long { objective } else { objective.max_lines(4) });
        if long {
            let id = x.id.clone();
            body = body.child(
                text(if expanded { "Less" } else { "More" })
                    .font(k.text(META))
                    .color(ink())
                    .key("goal-more")
                    .help(if expanded { "Show less of the goal" } else { "Show the whole goal" })
                    .on_press(move |s: &mut App| {
                        if !s.inspect.expanded.remove(&id) {
                            s.inspect.expanded.insert(id.clone());
                        }
                    }),
            );
        }
        let now = OffsetDateTime::now_utc();
        let clock = super::background::clock();
        let times = goal.times(now, clock, local_offset);
        for line in [goal.reason().map(str::to_string), Some(goal.usage()), Some(times)].into_iter().flatten().filter(|l| !l.is_empty()) {
            body = body.child(text(line).font(k.text(META)).color(ink2()).wrap());
        }
    }
    body = body.children(interrupted).child(buttons);
    if let Some((bad, note)) = s.inspect.goal_note.get(&x.id) {
        body = body.child(text(note.clone()).font(k.text(META)).color(if *bad { fail() } else { ink2() }).wrap());
    }
    Some(rail_section("Goal", body, k))
}

fn show_logs(s: &mut App, id: &str) {
    if !super::window::may_open(s, super::window::Kind::Logs) {
        return;
    }
    if let Some(output) = s.inspect.process.get_mut(id).and_then(|p| p.logs.take()) {
        s.inspect.logs = Some((id.to_string(), output));
    }
}

fn local_offset(at: OffsetDateTime) -> i32 {
    super::session_ops::offset(at).whole_seconds()
}

fn process_section(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let lifecycle = inspect::lifecycle(x);
    if !inspect::lifecycle_any(lifecycle) {
        return None;
    }
    let p = s.inspect.process.get(&x.id);
    let busy = p.is_some_and(|p| !p.running.is_empty());
    let mut body = col().w_full().gap(8.0);
    match p.and_then(|p| p.status.as_ref()) {
        Some(status) => body = body.child(text(status.line()).font(k.text(META)).color(theme::ink()).wrap()),
        None => body = body.child(text(inspect::lifecycle_detail(x)).font(k.text(META)).color(ink2()).wrap()),
    }
    if let Some(outcome) = p.and_then(|p| p.outcome.clone()) {
        body = body.child(text(outcome).font(k.text(META)).color(ink2()));
    }
    if p.is_some_and(|p| p.logs.is_some()) {
        let id = x.id.clone();
        body = body.child(small("Show logs", "process-show-logs".into(), ButtonVariant::Ghost, false, move |s: &mut App| show_logs(s, &id), k));
    }
    let buttons = row().w_full().flex_wrap().gap(6.0).items_center().children(LifecycleAct::ALL.into_iter().filter(|a| a.offered(lifecycle)).map(|act| {
        let id = x.id.clone();
        small(act.label(), format!("process-{}", act.name()), ButtonVariant::Neutral, busy, move |s: &mut App| run(s, &id, act, false), k)
    }));
    body = body.child(if busy { buttons.child(text("Working…").font(k.text(META)).color(ink3())) } else { buttons });
    if let Some(error) = p.and_then(|p| p.error.clone()) {
        body = body.child(text(error).font(k.text(META)).color(fail()).wrap());
    }
    Some(rail_section(inspect::lifecycle_title(x), body, k))
}

fn runs_section(s: &App, x: &Session, k: &Kit) -> Vec<El> {
    let Some(data) = s.inspect.meta.get(&x.id) else { return Vec::new() };
    let mut out = Vec::new();
    if let Some(runs) = &data.runs {
        let now = OffsetDateTime::now_utc();
        let clock = super::background::clock();
        let mut body = col().w_full().gap(8.0);
        if runs.is_empty() {
            body = body.child(text(inspect::NO_RUNS).font(k.text(META)).color(ink2()));
        }
        for run in runs {
            let facts = run.lines(now, clock, local_offset);
            let mut entry = col().w_full().gap(2.0).child(text(format!("Job: {}", run.job_id)).font(k.text(CAPTION)).color(theme::ink()).wrap_anywhere());
            if !facts.is_empty() {
                entry = entry.child(text(facts.join(" · ")).font(k.text(META)).color(ink2()).wrap_anywhere());
            }
            body = body.child(entry);
        }
        out.push(rail_section("Claude runs", body, k));
    }
    if !data.warnings.is_empty() {
        out.push(rail_section("Not available right now", col().w_full().gap(4.0).children(data.warnings.iter().map(|w| text(w.clone()).font(k.text(META)).color(ink2()).wrap_anywhere())), k));
    }
    out
}

pub(crate) fn above(s: &App, x: &Session, k: &Kit) -> Vec<El> {
    goal_section(s, x, k).into_iter().chain(process_section(s, x, k)).collect()
}

pub(crate) fn below(s: &App, x: &Session, k: &Kit) -> Vec<El> {
    runs_section(s, x, k)
}

fn editor(s: &App, editing: &Editing, layer: &mut Vec<El>, k: &Kit) {
    let budget = editing.act == GoalAct::Budget;
    let ok = inspect::can_save(editing.act, &editing.text.text, budget_of(s, &editing.session));
    let mut input = text_input(&editing.text, k.text(BODY)).key("goal-editor-input").grow(1.0).min_w(0.0).color(theme::ink()).on_edit(|s: &mut App| &mut s.inspect.editing.as_mut().expect("goal editor is open").text);
    input = if budget { input.single_line().label("Tokens").placeholder("Tokens", ink3()).on_submit(|s: &mut App, _: &mut Tx| save_editor(s)) } else { input.label("Goal").min_h(100.0) };
    let field = row().w_full().px(10.0).py(7.0).radius(8.0).fill(hover()).border(1.0, theme::line()).child(input);
    let mut body = col().w_full().gap(10.0).px(16.0).pb(16.0).child(field);
    if budget {
        body = body.child(text("Leave empty to remove the budget.").font(k.text(META)).color(ink2()));
    }
    let buttons = row()
        .w_full()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(close_editor).build(k).key("goal-editor-cancel"))
        .child(Button::new("Save").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).disabled(!ok).on_press(save_editor).build(k).key("goal-editor-save"));
    Dialog::new("goal-editor", editing.act.title()).open(true).width(400.0).on_close(close_editor).child(body.child(buttons)).build(k, layer);
}

fn logs(s: &App, id: &str, output: &str, layer: &mut Vec<El>, k: &Kit) {
    let title = session(s, id).map(|x| x.title()).unwrap_or_default();
    let shown = if output.is_empty() { inspect::NO_LOGS.to_string() } else { output.to_string() };
    let copy = output.to_string();
    let body = col()
        .w_full()
        .gap(10.0)
        .px(16.0)
        .pb(16.0)
        .child(col().key("logs-scroll").w_full().h(300.0).px(10.0).py(8.0).radius(8.0).fill(hover()).border(1.0, theme::line()).scroll(ScrollSpec { stick_bottom: true }).child(text(shown).font(k.text(META.mono())).color(theme::ink()).wrap_anywhere().w_full()))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(Button::new("Copy").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut App, tx: &mut Tx| tx.copy(copy.clone())).build(k).key("logs-copy"))
                .child(el().grow(1.0))
                .child(Button::new("Done").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).on_press(|s: &mut App| s.inspect.logs = None).build(k).key("logs-done")),
        );
    Dialog::new("session-logs", format!("Logs for {title}")).open(true).width(560.0).on_close(|s: &mut App| s.inspect.logs = None).child(body).build(k, layer);
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    use super::window::{Kind, shows};
    if let Some(editing) = s.inspect.editing.as_ref().filter(|_| shows(s, Kind::Editor)) {
        editor(s, editing, layer, k);
    }
    if let Some((id, output)) = s.inspect.logs.as_ref().filter(|_| shows(s, Kind::Logs)) {
        logs(s, id, output, layer, k);
    }
}
