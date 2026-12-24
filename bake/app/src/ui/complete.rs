use rune_kit::Kit;
use std::collections::{HashMap, HashSet};

use feed::catalog::{RespondError, Session};
use feed::composer::GoalWait;
use feed::complete::{self, Can, Found, History, Input, Item, Prompt, RuntimeCommands, SessionFiles, Slash, Token, Trigger};
use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, row, text, text_input};

use agenthail_ui::theme::{self, BODY, META, CAPTION, SPRING, ink, fail, ink3, ink2, hover};
use crate::{App, Bg, session};

const SHOWN: usize = 8;

pub enum Done {
    Commands(String, Result<RuntimeCommands, String>),
    Files(u64, String, String, Result<SessionFiles, String>),
    Prompts(u64, String, Result<Vec<Prompt>, String>),
    Found(u64, Result<Found, String>),
    Forked(String, String, String, String, super::window::Id, Result<String, RespondError>),
    ForkRead(String, String, super::window::Id, Box<Result<Session, String>>),
    Goal(String, String, String, String, super::window::Id, Option<String>, Result<feed::composer::Delivered, RespondError>),
}

pub struct Search {
    session: String,
    pub query: TextEdit,
    all: bool,
    ix: usize,
    seq: u64,
    asked: Option<(String, bool)>,
    results: Option<Result<Vec<Prompt>, String>>,
    problems: Vec<String>,
    more: bool,
}

struct GoalQueued {
    queue_id: i64,
    host: Option<String>,
    at: u64,
}

#[derive(Default)]
pub struct Complete {
    commands: HashMap<String, Result<RuntimeCommands, String>>,
    commands_asked: HashSet<String>,
    history: HashMap<String, History>,
    recorded: HashMap<String, Vec<Prompt>>,
    prompts_asked: HashMap<String, u64>,
    goal_pending: HashSet<String>,
    goal_queued: HashMap<String, Vec<GoalQueued>>,
    goal_reads: HashMap<(String, String), (u64, Vec<feed::queue::Queued>)>,
    model_typed: HashMap<String, String>,
    goal_keys: HashMap<(String, String), (String, String)>,
    local: HashMap<String, Vec<(String, time::OffsetDateTime)>>,
    seq: u64,
    forking: bool,
    fork_keys: HashMap<String, (String, String)>,
    told_unknown: HashSet<String>,
    pub keys: super::composer_keys::State,
}

#[derive(Default)]
pub struct Popup {
    session: Option<String>,
    highlighted: usize,
    dismissed: Option<String>,
    pub search: Option<Search>,
    shown_ids: Vec<String>,
    files: Option<(String, String, Result<SessionFiles, String>)>,
    files_asked: Option<(u64, String, String)>,
}

impl Popup {
    pub fn searching(&self, seq: u64) -> bool {
        self.search.as_ref().is_some_and(|x| x.seq == seq)
    }

    pub fn asked_files(&self, seq: u64) -> bool {
        self.files_asked.as_ref().is_some_and(|(asked, _, _)| *asked == seq)
    }
}

fn spawn(s: &App, job: impl FnOnce(&feed::catalog::Client) -> Done + Send + 'static) {
    let Some(client) = s.hosts.client().cloned() else { return };
    let out = s.outbox.clone();
    std::thread::spawn(move || {
        let _ = out.send(Bg::Complete(job(&client)));
    });
}

fn can(s: &App, x: &Session) -> Can {
    Can { stop: crate::can_stop(s, &x.id), steer: crate::busy_now(s, &x.id) && x.capabilities.steer, catch_up: led_project(s, &x.id).is_some() }
}

fn led_project(s: &App, id: &str) -> Option<String> {
    let current = feed::composer::current(&s.rekeyed, id);
    s.ov.d.projects.iter().find(|p| p.lead.as_deref().is_some_and(|l| feed::composer::current(&s.rekeyed, l) == current)).map(|p| p.key.clone())
}

fn models(s: &App, id: &str) -> Option<(Vec<(String, String)>, String)> {
    let chip = crate::ui::session_menu::chips_for(s, id).into_iter().find(|c| c.key == "model" && c.changeable)?;
    Some((chip.choices.iter().map(|c| (c.id.clone(), c.label.clone())).collect(), chip.value))
}

fn token(s: &App) -> Option<Token> {
    let edit = &s.chat().composer;
    (edit.anchor == edit.focus).then(|| Token::at(&edit.text, edit.focus)).flatten()
}

fn files_for<'a>(c: &'a Popup, id: &str, query: &str) -> Option<&'a Result<SessionFiles, String>> {
    c.files.as_ref().filter(|(s, q, _)| s == id && q == query).map(|(_, _, r)| r)
}

fn model_mode<'a>(s: &'a App, x: &Session) -> Option<&'a str> {
    let plain = !super::attach::has(s, &x.id);
    if plain && x.capabilities.model { complete::model_query(&s.chat().composer.text) } else { None }
}

fn picking_model(s: &App) -> bool {
    s.chat().composer_for.as_deref().and_then(|id| session(s, id)).is_some_and(|x| model_mode(s, x).is_some())
}

fn shown(s: &App, x: &Session) -> (Vec<Item>, Option<String>) {
    let text = s.chat().composer.text.as_str();
    if s.chat().popup.dismissed.as_deref() == Some(text) || s.chat().popup.search.as_ref().is_some_and(|q| q.session == x.id) {
        return (Vec::new(), None);
    }
    let plain = !super::attach::has(s, &x.id);
    if let Some(query) = model_mode(s, x) {
        return match models(s, &x.id) {
            Some((list, current)) => (complete::model_items(query, &list, &current), None),
            None => (Vec::new(), Some(models_note(s, &x.id))),
        };
    }
    let Some(token) = token(s) else { return (Vec::new(), None) };
    let app: Vec<Item> = if plain { Slash::available(&x.capabilities, can(s, x)).into_iter().map(Slash::item).collect() } else { Vec::new() };
    let runtime = s.complete.commands.get(&x.id);
    let commands = runtime.and_then(|r| r.as_ref().ok());
    let mentioning = token.trigger == Trigger::Mention;
    let sessions = if mentioning { complete::sessions(&s.sessions, x) } else { Vec::new() };
    let files = if mentioning { files_for(&s.chat().popup, &x.id, &token.query) } else { None };
    let listed = files.and_then(|r| r.as_ref().ok()).map(|f| f.files.as_slice()).unwrap_or_default();
    let items = complete::items(&token, &app, commands, &sessions, listed);
    let notice = match (token.trigger, runtime, files) {
        (Trigger::Mention, _, Some(Err(error))) => Some(format!("Couldn't list files: {error}")),
        (Trigger::Command | Trigger::Skill, Some(Err(error)), _) => Some(format!("Couldn't list this chat's commands: {error}")),
        (Trigger::Command | Trigger::Skill, None, _) if items.is_empty() && s.hosts.client().is_some() => Some("Loading this chat's commands…".into()),
        _ => complete::notice(&token, commands),
    };
    (items, notice)
}

pub fn menu(s: &App, x: &Session, k: &Kit) -> Option<El> {
    if crate::shell::swipe::peeking(s) {
        return None;
    }
    let (items, notice) = shown(s, x);
    if items.is_empty() && notice.is_none() {
        return None;
    }
    let at = s.chat().popup.highlighted.min(items.len().saturating_sub(1));
    let first = at.saturating_sub(SHOWN - 1);
    let mut list = col().key("completions").w_full().gap(1.0).px(8.0).pt(8.0).label("Completions");
    for (i, item) in items.iter().enumerate().skip(first).take(SHOWN) {
        let on = i == at;
        let picked = item.clone();
        let mut r = row()
            .key(format!("completion-{}", item.id))
            .w_full()
            .gap(10.0)
            .items_center()
            .px(10.0)
            .py(5.0)
            .radius(8.0)
            .motion(SPRING)
            .hover(agenthail_ui::theme::tone(0.06))
            .label(format!("{} {}", item.title, item.detail))
            .on_press(super::chat_pane::act(s.chat().id, move |s, _| accept(s, &picked)))
            .child(text(item.title.clone()).font(k.text(CAPTION)).color(if on { theme::ink() } else { ink2() }).truncate().max_w(320.0))
            .child(text(item.detail.clone()).font(k.text(META)).color(ink3()).truncate().grow(1.0).min_w(0.0));
        if on {
            r = r.fill(theme::selected());
        }
        list = list.child(r);
    }
    if items.len() > SHOWN {
        list = list.child(text(format!("{} of {}", at + 1, items.len())).font(k.text(META)).color(ink3()).px(10.0));
    }
    if let Some(note) = notice {
        list = list.child(text(note).font(k.text(META)).color(ink3()).px(10.0).py(4.0).key("completion-notice"));
    }
    Some(list)
}

fn line_start(t: &str, caret: usize) -> bool {
    !t[..caret.min(t.len())].contains('\n')
}

fn line_end(t: &str, caret: usize) -> bool {
    !t[caret.min(t.len())..].contains('\n')
}

pub fn browse_origins(s: &App) -> Vec<(String, String)> {
    let shown = |id: &str| crate::shown_text(s, id);
    s.complete
        .history
        .iter()
        .filter(|&(id, h)| h.current().is_some_and(|c| super::paste::expand(c) == super::paste::expand(&shown(id))))
        .map(|(id, h)| (id.clone(), h.origin().unwrap_or_default().to_string()))
        .collect()
}

pub(super) fn replace_composer(s: &mut App, text: &str) {
    super::paste::set_composer(s, text);
}

pub fn key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(x) = s.chat().composer_for.as_deref().and_then(|id| session(s, id)).cloned() else { return false };
    let (items, notice) = shown(s, &x);
    let bare = !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    if !items.is_empty() && bare {
        let n = items.len();
        let at = s.chat().popup.highlighted.min(n - 1);
        match ev.key {
            Key::Up if !ev.mods.shift => {
                s.chat_mut().popup.highlighted = (at + n - 1) % n;
                return true;
            }
            Key::Down if !ev.mods.shift => {
                s.chat_mut().popup.highlighted = (at + 1) % n;
                return true;
            }
            Key::Tab | Key::Enter if !ev.mods.shift => {
                let item = &items[at];
                if completed(s, item) {
                    return ev.key == Key::Tab;
                }
                accept(s, item);
                return true;
            }
            _ => {}
        }
    }
    if (!items.is_empty() || notice.is_some()) && ev.key == Key::Escape {
        s.chat_mut().popup.dismissed = Some(s.chat().composer.text.clone());
        s.complete.keys.escape_handled();
        return true;
    }
    if super::composer_keys::key(s, &x, ev, tx) {
        return true;
    }
    if !bare || ev.mods.shift || s.chat().composer.anchor != s.chat().composer.focus {
        return false;
    }
    let id = x.id.clone();
    let draft = super::paste::draft(s);
    if let Some(h) = s.complete.history.get_mut(&id).filter(|h| h.browsing() && h.current() != Some(draft.as_str())) {
        h.stop();
        return false;
    }
    match ev.key {
        Key::Up if line_start(&s.chat().composer.text, s.chat().composer.focus) => {
            let current = draft;
            let history = s.complete.history.entry(id).or_default();
            match history.older(&current) {
                Some(text) => {
                    replace_composer(s, &text);
                    true
                }
                None => history.browsing(),
            }
        }
        Key::Down if line_end(&s.chat().composer.text, s.chat().composer.focus) => {
            let Some(text) = s.complete.history.get_mut(&id).filter(|h| h.browsing()).and_then(History::newer) else { return false };
            replace_composer(s, &text);
            true
        }
        _ => false,
    }
}

pub(super) fn clear_into_history(s: &mut App, id: &str) -> bool {
    let text = super::paste::draft(s);
    if !s.complete.history.entry(id.to_string()).or_default().clear(&text) {
        return false;
    }
    replace_composer(s, "");
    true
}

fn completed(s: &App, item: &Item) -> bool {
    if picking_model(s) {
        return s.chat().composer.text.trim() == item.insertion;
    }
    token(s).is_some_and(|t| complete::completes(item, &s.chat().composer.text, &t))
}

pub fn submit(s: &mut App, id: &str, tx: &mut Tx) {
    let open = session(s, id).filter(|_| s.chat().composer_for.as_deref() == Some(id)).map(|x| shown(s, x).0).unwrap_or_default();
    if let Some(item) = open.get(s.chat().popup.highlighted.min(open.len().saturating_sub(1))).filter(|item| !completed(s, item)).cloned() {
        accept(s, &item);
        return;
    }
    crate::send_to(s, id, tx);
}

fn accept(s: &mut App, item: &Item) {
    let offered = s.chat().composer_for.as_deref().and_then(|id| session(s, id)).is_some_and(|x| shown(s, x).0.iter().any(|i| i.id == item.id));
    if !offered {
        return;
    }
    s.chat_mut().popup.highlighted = 0;
    s.chat_mut().composer.focused = true;
    if picking_model(s) {
        replace_composer(s, &item.insertion);
        return;
    }
    let Some(token) = token(s) else { return };
    let (range, replacement, caret) = complete::edit(item, &s.chat().composer.text, &token);
    s.chat_mut().composer.anchor = range.start;
    s.chat_mut().composer.focus = range.end;
    s.chat_mut().composer.insert(&replacement);
    s.chat_mut().composer.set_caret(caret);
}

pub fn pump(s: &mut App) -> bool {
    let (busy, confirm, rekeyed) = (&s.menus.busy, &s.menus.confirm, &s.rekeyed);
    s.complete.model_typed.retain(|id, _| busy.iter().any(|(k, w)| *w == "model" && feed::composer::current(rekeyed, k) == id) || confirm.as_ref().is_some_and(|c| c.key == "model" && feed::composer::current(rekeyed, &c.session) == id));
    if s.selected().is_none()
        && let Some(id) = s.chat().composer_for.clone()
    {
        super::session_menu::ensure_models(s, &id);
    }
    if s.chat().popup.search.as_ref().is_some_and(|q| s.chat().composer_for.as_deref() != Some(q.session.as_str())) {
        s.chat_mut().popup.search = None;
        super::chat_pane::take_cursor(s);
    }
    let Some(id) = s.chat().composer_for.clone() else {
        if let Some(left) = s.chat_mut().popup.session.take() {
            leave_history(s, &left);
        }
        return false;
    };
    let mut changed = false;
    if s.chat().popup.session.as_deref() != Some(id.as_str()) {
        if let Some(left) = s.chat().popup.session.clone() {
            leave_history(s, &left);
        }
        s.chat_mut().popup.session = Some(id.clone());
        s.chat_mut().popup.highlighted = 0;
        s.chat_mut().popup.dismissed = None;
        if matches!(s.complete.commands.get(&id), Some(Err(_))) {
            s.complete.commands.remove(&id);
            s.complete.commands_asked.remove(&id);
        }
        refresh(s, &id);
        changed = true;
    }
    if s.chat().popup.dismissed.as_deref().is_some_and(|d| d != s.chat().composer.text) {
        s.chat_mut().popup.dismissed = None;
        s.chat_mut().popup.highlighted = 0;
    }
    match token(s) {
        Some(t) if t.trigger != Trigger::Mention && s.hosts.client().is_some() && s.complete.commands_asked.insert(id.clone()) => {
            let asked = id.clone();
            spawn(s, move |c| Done::Commands(asked.clone(), c.session_commands(&asked)));
        }
        Some(t) if t.trigger == Trigger::Mention && s.chat().popup.files_asked.as_ref().is_none_or(|(_, i, q)| *i != id || *q != t.query) => {
            s.complete.seq += 1;
            let (seq, asked, query) = (s.complete.seq, id.clone(), t.query);
            s.chat_mut().popup.files_asked = Some((seq, asked.clone(), query.clone()));
            spawn(s, move |c| Done::Files(seq, asked.clone(), query.clone(), c.session_files(&asked, &query)));
        }
        Some(t) if t.trigger == Trigger::Mention => {}
        _ => s.chat_mut().popup.files_asked = None,
    }
    if let Some(search) = s.chats.current_mut().popup.search.as_mut() {
        let wanted = (search.query.text.trim().to_string(), search.all);
        if search.asked.as_ref() != Some(&wanted) {
            s.complete.seq += 1;
            search.seq = s.complete.seq;
            search.asked = Some(wanted.clone());
            search.ix = 0;
            search.problems.clear();
            search.more = false;
            search.results = s.hosts.client().is_none().then(|| Err("Fixture mode: searching needs the daemon".to_string()));
            let (seq, session) = (search.seq, (!wanted.1).then(|| search.session.clone()));
            spawn(s, move |c| {
                let found = match &session {
                    Some(id) => c.search_session(Some(id), &wanted.0),
                    None => c.prompts_everywhere(&wanted.0),
                };
                Done::Found(seq, found)
            });
            changed = true;
        }
    }
    if let Some(x) = session(s, &id).cloned() {
        let ids: Vec<String> = shown(s, &x).0.into_iter().map(|i| i.id).collect();
        if ids != s.chat().popup.shown_ids {
            s.chat_mut().popup.shown_ids = ids;
            s.chat_mut().popup.highlighted = 0;
        }
    }
    changed
}

fn leave_history(s: &mut App, left: &str) {
    if super::window::writing_to(s, left) {
        return;
    }
    let Some(h) = s.complete.history.get_mut(left) else { return };
    let recalled = h.current().map(super::paste::expand);
    if let Some(draft) = h.leave()
        && recalled == Some(super::paste::expand(s.drafts.get(left)))
    {
        s.drafts.set(left, &draft);
    }
}

/// Puts the unsent draft for `id` back if an older prompt is showing in its place.
pub fn stop_recall(s: &mut App, id: &str) {
    if let Some((_, origin)) = browse_origins(s).into_iter().find(|(chat, _)| chat == id)
        && !super::chat_pane::fill(s, id, &origin, false)
    {
        s.drafts.set(id, &origin);
    }
    if let Some(h) = s.complete.history.get_mut(id) {
        h.leave();
    }
}

pub fn leave_all_history(s: &mut App) {
    for (id, origin) in browse_origins(s) {
        if !super::chat_pane::fill(s, &id, &origin, false) {
            s.drafts.set(&id, &origin);
        }
    }
    for h in s.complete.history.values_mut() {
        h.leave();
    }
}

pub fn refresh(s: &mut App, id: &str) {
    s.complete.seq += 1;
    let (seq, asked) = (s.complete.seq, id.to_string());
    s.complete.prompts_asked.insert(feed::composer::current(&s.rekeyed, id).to_string(), seq);
    spawn(s, move |c| Done::Prompts(seq, asked.clone(), c.sent_before(&asked, &HISTORY_WAITS)));
}

const HISTORY_NOTE: &str = "Couldn't load what you sent before";

#[cfg(not(test))]
const HISTORY_WAITS: [std::time::Duration; 5] = [std::time::Duration::from_secs(1), std::time::Duration::from_secs(2), std::time::Duration::from_secs(4), std::time::Duration::from_secs(8), std::time::Duration::from_secs(16)];
#[cfg(test)]
const HISTORY_WAITS: [std::time::Duration; 5] = [std::time::Duration::from_millis(1); 5];

fn rebuild(s: &mut App, id: &str) {
    let texts = complete::sent_texts(s.complete.local.get(id).map(Vec::as_slice).unwrap_or_default(), s.complete.recorded.get(id).map(Vec::as_slice).unwrap_or_default());
    s.complete.history.entry(id.to_string()).or_default().replace(texts);
}

pub fn sending(s: &mut App, id: &str) {
    super::notice::message_settled(s, id);
    s.chat_mut().popup.dismissed = None;
    s.complete.history.entry(id.to_string()).or_default().stop();
    super::composer_keys::restore_after_send(s, id);
}

pub fn delivered(s: &mut App, id: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let local = s.complete.local.entry(id.to_string()).or_default();
    local.retain(|(t, _)| t != text);
    local.insert(0, (text.to_string(), time::OffsetDateTime::now_utc()));
    s.complete.history.entry(id.to_string()).or_default().sent_again(text);
    rebuild(s, id);
}

pub fn rekey(s: &mut App, old: &str, new: &str) {
    let c = &mut s.complete;
    if let Some(moving) = c.local.remove(old) {
        let local = c.local.entry(new.to_string()).or_default();
        local.extend(moving);
        local.sort_by_key(|e| std::cmp::Reverse(e.1));
    }
    if let Some(prompts) = c.recorded.remove(old) {
        c.recorded.entry(new.to_string()).or_insert(prompts);
    }
    if let Some(history) = c.history.remove(old) {
        c.history.insert(new.to_string(), history);
    }
    c.keys.rekey(old, new);
    let prefix = format!("{old}/");
    let moving: Vec<String> = c.fork_keys.keys().filter(|k| k.starts_with(&prefix)).cloned().collect();
    for point in moving {
        if let Some(request) = c.fork_keys.remove(&point) {
            c.fork_keys.insert(format!("{new}/{}", &point[prefix.len()..]), request);
        }
    }
    let goals: Vec<(String, String)> = c.goal_keys.keys().filter(|(sess, _)| sess == old).cloned().collect();
    for point in goals {
        if let Some(request) = c.goal_keys.remove(&point) {
            c.goal_keys.insert((new.to_string(), point.1), request);
        }
    }
    if let Some(typed) = c.model_typed.remove(old) {
        c.model_typed.insert(new.to_string(), typed);
    }
    if c.goal_pending.remove(old) {
        c.goal_pending.insert(new.to_string());
    }
    let far = c.goal_queued.get(old).is_some_and(|list| list.iter().any(|g| g.host.is_some())) || c.goal_reads.keys().any(|(sess, _)| sess == old);
    if far {
        c.goal_reads.retain(|(sess, _), _| sess != old && sess != new);
    }
    if let Some(waiting) = c.goal_queued.remove(old) {
        c.goal_queued.entry(new.to_string()).or_default().extend(waiting);
    }
    let asked = c.prompts_asked.remove(old).is_some() || c.prompts_asked.contains_key(new);
    c.commands.remove(old);
    c.commands_asked.remove(old);
    for popup in s.chats.iter_mut().map(|p| &mut p.popup) {
        if popup.session.as_deref() == Some(old) {
            popup.session = Some(new.to_string());
        }
        if let Some(search) = popup.search.as_mut().filter(|q| q.session == old) {
            search.session = new.to_string();
            search.asked = None;
            search.results = None;
        }
    }
    rebuild(s, new);
    if asked || s.chat().popup.session.as_deref() == Some(new) {
        refresh(s, new);
    }
    if far {
        super::queue::invalidate(s, new);
        let at = s.queue_epoch;
        for g in s.complete.goal_queued.get_mut(new).into_iter().flatten().filter(|g| g.host.is_some()) {
            g.at = at;
        }
    }
}

pub fn done(s: &mut App, done: Done) {
    match done {
        Done::Commands(id, result) => {
            s.complete.commands.insert(id, result);
        }
        Done::Files(seq, id, query, result) => {
            if !s.chats.iter().any(|p| p.popup.asked_files(seq))
                && let Some(w) = super::window::holder(s, |l| l.popups().any(|p| p.asked_files(seq)))
            {
                super::window::within(s, w, |s| crate::ui::complete::done(s, Done::Files(seq, id, query, result)));
                return;
            }
            if let Some(pane) = s.chats.iter_mut().find(|p| p.popup.asked_files(seq)) {
                pane.popup.files = Some((id, query, result));
            }
        }
        Done::Prompts(seq, asked, result) => {
            let id = feed::composer::current(&s.rekeyed, &asked).to_string();
            if s.complete.prompts_asked.get(&id) != Some(&seq) {
                return;
            }
            match result {
                Ok(prompts) => {
                    if s.status_line.get(&id).is_some_and(|l| l.starts_with(HISTORY_NOTE)) {
                        s.status_line.remove(&id);
                    }
                    s.complete.recorded.insert(id.clone(), prompts);
                    rebuild(s, &id);
                }
                Err(error) if s.status_line.get(&id).is_none_or(|l| l.starts_with(HISTORY_NOTE)) => crate::note(s, &id, format!("{HISTORY_NOTE}: {error}")),
                Err(_) => {}
            }
        }
        Done::Found(seq, result) => {
            if !s.chats.iter().any(|p| p.popup.searching(seq))
                && let Some(w) = super::window::holder(s, |l| l.popups().any(|p| p.searching(seq)))
            {
                super::window::within(s, w, |s| crate::ui::complete::done(s, Done::Found(seq, result)));
                return;
            }
            if let Some(search) = s.chats.iter_mut().find_map(|p| p.popup.search.as_mut().filter(|x| x.seq == seq)) {
                search.ix = 0;
                match result {
                    Ok(found) => {
                        search.results = Some(Ok(if search.all { complete::distinct(found.prompts) } else { found.prompts }));
                        search.problems = found.problems;
                        search.more = found.more;
                    }
                    Err(error) => search.results = Some(Err(error)),
                }
            }
        }
        Done::Forked(from, point, prompt, key, asker, result) => {
            s.complete.forking = false;
            if result.as_ref().is_err_and(RespondError::outcome_unknown) {
                s.complete.told_unknown.insert(key);
            }
            if !result.as_ref().is_err_and(|e| e.maybe_delivered) {
                s.complete.fork_keys.remove(&point);
                if let Some((sess, item)) = point.split_once('/') {
                    let moved = format!("{}/{item}", feed::composer::current(&s.rekeyed, sess));
                    s.complete.fork_keys.remove(&moved);
                }
            }
            let from = feed::composer::current(&s.rekeyed, &from).to_string();
            let to = super::window::asker_or_showing(s, asker, &from).unwrap_or(super::window::MAIN);
            super::window::within(s, to, |s| forked(s, &from, &point, &prompt, asker, result));
        }
        Done::ForkRead(from, id, asker, read) => {
            s.complete.forking = false;
            let from = feed::composer::current(&s.rekeyed, &from).to_string();
            let id = feed::composer::current(&s.rekeyed, &id).to_string();
            let to = super::window::asker_or_showing(s, asker, &from).unwrap_or(super::window::MAIN);
            super::window::within(s, to, |s| match *read {
                _ if session(s, &id).is_some() => ready(s, &id, None),
                Ok(mut row) => {
                    row.id = id.clone();
                    ready(s, &id, Some(row));
                }
                Err(error) => {
                    let line = format!("The fork was made, but couldn't be opened: {error}");
                    if s.chat().composer_for.as_deref() == Some(from.as_str()) {
                        say(s, &from, line);
                    } else {
                        crate::over::say_on(s, &from, line);
                    }
                }
            });
        }
        Done::Goal(asked, typed, goal, key, asker, far, result) => {
            let id = feed::composer::current(&s.rekeyed, &asked).to_string();
            let to = super::window::asker_or_showing(s, asker, &id).unwrap_or(super::window::MAIN);
            if to != s.windows.current() {
                super::window::within(s, to, |s| crate::ui::complete::done(s, Done::Goal(asked, typed, goal, key, to, far, result)));
                return;
            }
            if result.as_ref().is_err_and(RespondError::outcome_unknown) {
                s.complete.told_unknown.insert(key);
            }
            s.complete.goal_pending.remove(&id);
            super::inspect::metadata_moved(s, &id);
            let unsure = match &result {
                Ok(d) => *d == feed::composer::Delivered::Unconfirmed,
                Err(e) => e.maybe_delivered,
            };
            if !unsure {
                s.complete.goal_keys.retain(|(_, text), (_, sent)| *text != goal || feed::composer::current(&s.rekeyed, sent) != id);
            }
            if result.as_ref().is_ok_and(|d| *d != feed::composer::Delivered::Unconfirmed) && !super::attach::has(s, &id) {
                let same = super::paste::expand(&crate::shown_text(s, &id)).trim() == super::paste::expand(&typed).trim();
                if same && !super::chat_pane::fill(s, &id, "", false) {
                    s.drafts.set(&id, "");
                }
            }
            if let Ok(receipt @ (feed::composer::Delivered::Queued(_) | feed::composer::Delivered::QueuedUntilAnswer(_))) = result {
                s.status_line.remove(&id);
                if let Some(queue_id) = receipt.queue_id().flatten() {
                    let host = far.or_else(|| remote(s, &id));
                    if host.is_some() {
                        super::queue::invalidate(s, &id);
                    }
                    let at = if host.is_some() { s.queue_epoch } else { s.snapshots };
                    if host.is_some() {
                        super::queue::fetch(s, &id);
                    }
                    s.complete.goal_queued.entry(id.clone()).or_default().push(GoalQueued { queue_id, host, at });
                }
                super::connect::confirm(s);
                return;
            }
            let line = match result {
                Ok(feed::composer::Delivered::Unconfirmed) => "Goal sent, not confirmed yet. Sending the same /goal again checks it; it won't set it twice.".to_string(),
                Ok(_) => "Goal set".to_string(),
                Err(error) if error.outcome_unknown() => format!("{} {GOAL_AS_NEW} sends a new request.", feed::catalog::unknown_outcome(&error.message)),
                Err(error) if error.maybe_delivered => format!("Goal sent, not confirmed: {}. Sending the same /goal again checks it; it won't set it twice.", error.message),
                Err(error) => format!("Couldn't set the goal: {}", error.message),
            };
            crate::note(s, &id, line);
        }
    }
}

pub fn run(s: &mut App, id: &str, tx: &mut Tx) -> bool {
    if super::attach::has(s, id) {
        return false;
    }
    let Some(x) = session(s, id).cloned() else { return false };
    super::paste::finish(s);
    let draft = super::paste::draft(s);
    let available = Slash::available(&x.capabilities, can(s, &x));
    let input = Input::parse(&super::paste::expand(&draft), &available);
    if let Some(problem) = input.problem() {
        crate::note(s, id, problem);
        return true;
    }
    let Input::Command(command, argument) = input else { return false };
    let typed_argument = match Input::parse(&draft, &available) {
        Input::Command(typed, kept) if typed == command => kept,
        _ => super::paste::tokenized(&argument),
    };
    if command == Slash::Name
        && let Some(problem) = feed::menu::rename_problem(&argument, super::session_menu::current_alias(s, id).as_deref())
    {
        crate::note(s, id, problem.to_string());
        return true;
    }
    if command == Slash::Steer && crate::sending(s, id) {
        crate::note(s, id, "Wait for the message being sent, then steer.".into());
        return true;
    }
    if s.hosts.client().is_none() {
        crate::note(s, id, "Fixture mode: not sent".into());
        return true;
    }
    if command == Slash::Goal {
        if unknown_goals(s, id).contains(&argument) {
            crate::note(s, id, GOAL_ASKED_UNKNOWN.into());
            return true;
        }
        send_goal(s, id, argument, draft.trim().to_string());
        return true;
    }
    let busy = |what: &str| s.menus.busy.iter().any(|(k, w)| *w == what && feed::composer::current(&s.rekeyed, k) == id);
    let picker = super::session_menu::chips_for(s, id).iter().any(|c| c.key == "model" && c.changeable);
    let pending = match command {
        Slash::Model if busy("model") => Some("The last model change is still on its way.".to_string()),
        Slash::Model if argument.is_empty() && s.selected().is_none() => Some("Type a model after /model, or open the chat to pick one.".to_string()),
        Slash::Model if argument.is_empty() && !picker => Some(models_note(s, id)),
        Slash::Model => None,
        Slash::Compact => busy("compact").then(|| "Compacting is already on its way.".to_string()),
        Slash::Stop => s.stopping.contains(id).then(|| "Stopping is already on its way.".to_string()),
        Slash::Name => (s.menus.rename_saving || super::session_menu::changing(s, id)).then(|| "Another change to this chat is still on its way.".to_string()),
        Slash::Steer | Slash::Goal => None,
        Slash::Catchup => led_project(s, id).filter(|p| s.ov.inbox.briefs.get(p).is_some_and(|b| b.asking)).map(|_| "A catch-up is already on its way.".to_string()),
    };
    if let Some(wait) = pending {
        crate::note(s, id, wait);
        return true;
    }
    s.chat_mut().popup.dismissed = None;
    replace_composer(s, "");
    match command {
        Slash::Name => super::session_menu::rename_to(s, id, &argument),
        Slash::Compact => super::session_menu::compact(s, id),
        Slash::Stop => crate::stop(s, id),
        Slash::Steer => crate::steer_text(s, id, typed_argument, tx),
        Slash::Model => pick_model(s, id, &argument),
        Slash::Goal => {}
        Slash::Catchup => {
            if let Some(project) = led_project(s, id) {
                crate::over::inbox::ask_brief(s, &project);
            }
        }
    }
    true
}

fn pick_model(s: &mut App, id: &str, query: &str) {
    let chip = super::session_menu::chips_for(s, id).into_iter().find(|c| c.key == "model" && c.changeable);
    match (chip, query.is_empty()) {
        (Some(_), true) => {
            s.menus.open = None;
            super::panel::select(s, super::panel::OVERVIEW);
            s.menus.chip = Some((id.to_string(), "model"));
        }
        (Some(chip), false) => {
            let list: Vec<(String, String)> = chip.choices.iter().map(|c| (c.id.clone(), c.label.clone())).collect();
            let wanted = complete::resolve_model(query, &list);
            let choice = chip.choices.iter().find(|c| c.id == wanted).cloned();
            if choice.as_ref().is_none_or(|c| chip.pick(&c.id) != feed::settings::Pick::Unchanged) {
                s.complete.model_typed.insert(id.to_string(), format!("/model {query}"));
            }
            match choice {
                Some(choice) => super::session_menu::choose(s, id, &chip, &choice),
                None => super::session_menu::set(s, id, "model", &wanted),
            }
        }
        (None, false) => {
            s.complete.model_typed.insert(id.to_string(), format!("/model {query}"));
            super::session_menu::set(s, id, "model", query);
        }
        (None, true) => {
            let line = models_note(s, id);
            crate::note(s, id, line);
        }
    }
}

pub fn model_settled(s: &mut App, id: &str, failed: bool) {
    let id = feed::composer::current(&s.rekeyed, id).to_string();
    let Some(typed) = s.complete.model_typed.remove(&id).filter(|_| failed) else { return };
    if crate::shown_text(s, &id).trim().is_empty() && !super::chat_pane::fill(s, &id, &typed, false) {
        s.drafts.set(&id, &typed);
    }
}

fn models_note(s: &App, id: &str) -> String {
    match s.menus.models_error.get(id) {
        Some(error) => format!("Couldn't load this chat's models: {error}"),
        None => "This chat's models are still loading.".into(),
    }
}

pub(crate) fn open_search(s: &mut App, id: &str) {
    let mut query = TextEdit::new("");
    query.focused = true;
    s.chat_mut().composer.focused = false;
    s.chat_mut().popup.search = Some(Search { session: id.to_string(), query, all: false, ix: 0, seq: 0, asked: None, results: None, problems: Vec::new(), more: false });
}

fn close_search(s: &mut App) {
    s.chat_mut().popup.search = None;
    s.chat_mut().composer.focused = true;
}

fn use_prompt(s: &mut App, text: &str) {
    close_search(s);
    if let Some(id) = s.chat().composer_for.clone() {
        s.complete.history.entry(id).or_default().stop();
    }
    replace_composer(s, text);
}

impl Search {
    fn current(&self) -> Option<&Result<Vec<Prompt>, String>> {
        let asked = self.asked.as_ref()?;
        (asked.0 == self.query.text.trim() && asked.1 == self.all).then_some(self.results.as_ref()).flatten()
    }
}

fn results(s: &App) -> &[Prompt] {
    match s.chat().popup.search.as_ref().and_then(Search::current) {
        Some(Ok(list)) => list,
        _ => &[],
    }
}

fn search_key(s: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    let n = results(s).len();
    let Some(search) = s.chat_mut().popup.search.as_mut() else { return false };
    match ev.key {
        Key::Escape => close_search(s),
        Key::Down => search.ix = (search.ix + 1).min(n.saturating_sub(1)),
        Key::Up => search.ix = search.ix.saturating_sub(1),
        Key::Tab => search.all = !search.all,
        Key::Enter => {
            let at = search.ix;
            if let Some(text) = results(s).get(at).map(|p| p.text.clone()) {
                use_prompt(s, &text);
            }
        }
        _ => return false,
    }
    true
}

pub fn forking(s: &App) -> bool {
    s.complete.forking
}

pub fn fork_unknown(s: &App, from: &str, item: &str) -> bool {
    s.complete.fork_keys.get(&format!("{from}/{item}")).is_some_and(|(key, _)| s.complete.told_unknown.contains(key))
}

fn say(s: &mut App, from: &str, line: String) {
    if s.windows.current() == super::window::MAIN {
        crate::over::say_on(s, from, line);
    } else {
        crate::note(s, from, line);
    }
}

fn ready(s: &mut App, id: &str, row: Option<Session>) {
    let main = s.windows.current() == super::window::MAIN;
    match row {
        Some(row) if main => crate::over::search::open_read(s, row),
        Some(row) => {
            crate::over::search::pin_read(s, row);
            super::window::show(s, id);
        }
        None if main => crate::over::nav::go(s, agenthail_ui::nav::Route::session(id)),
        None => {
            super::window::show(s, id);
        }
    }
}

fn forked(s: &mut App, from: &str, point: &str, prompt: &str, asker: super::window::Id, result: Result<String, RespondError>) {
    let tell = |s: &mut App, line: String| say(s, from, line);
    match result {
        Ok(id) if !id.is_empty() => {
            let id = feed::composer::current(&s.rekeyed, &id).to_string();
            s.drafts.set(&id, prompt);
            if session(s, &id).is_some() {
                return ready(s, &id, None);
            }
            let from = from.to_string();
            s.complete.forking = true;
            spawn(s, move |c| {
                let read = c.session_for_link(&id);
                Done::ForkRead(from.clone(), id.clone(), asker, Box::new(read))
            });
        }
        Ok(_) => tell(s, "The fork started, but the daemon didn't say which chat it made.".into()),
        Err(error) if error.outcome_unknown() => {
            crate::note(s, from, format!("{} {} sends a new request.", feed::catalog::unknown_outcome(&error.message), feed::menu::FORK_AS_NEW));
        }
        Err(error) if error.maybe_delivered => {
            let again = if point.ends_with('/') { "Fork" } else { "Fork from here" };
            crate::note(s, from, format!("Fork sent, not confirmed: {}. {again} again checks the same request; it won't make a second copy.", error.message));
        }
        Err(error) => tell(s, format!("Couldn't fork: {}", error.message)),
    }
}

pub const GOAL_AS_NEW: &str = "Set goal again as new";

const GOAL_WAITING: &str = "The goal is set once the chat is idle";

const GOAL_STUCK: &str = "The goal wasn't confirmed set; it needs a decision in Delivery";

fn remote(s: &App, id: &str) -> Option<String> {
    session(s, id).filter(|x| !x.host.state.is_empty() && x.host.state != "local").map(|x| if x.host.id.is_empty() { x.host.name.clone() } else { x.host.id.clone() })
}

fn goal_waits(s: &App, id: &str) -> Vec<GoalWait> {
    let waiting = s.complete.goal_queued.get(id).map(Vec::as_slice).unwrap_or_default();
    waiting
        .iter()
        .map(|g| match &g.host {
            Some(host) => {
                let (read_at, rows) = s.complete.goal_reads.get(&(id.to_string(), host.clone())).map_or((None, &[][..]), |(asked, rows)| (Some(*asked), rows.as_slice()));
                feed::composer::goal_wait_on(rows, host, g.queue_id, read_at.is_some_and(|asked| asked >= g.at))
            }
            None => feed::composer::goal_wait(&s.queue_rows, &s.rekeyed, id, g.queue_id, s.snapshots >= g.at + 2),
        })
        .collect()
}

pub fn queue_read(s: &mut App, id: &str, asked: u64, whole: Option<(String, Vec<feed::queue::Queued>)>) -> bool {
    if let Some((host, rows)) = whole {
        let key = (id.to_string(), host);
        if s.complete.goal_reads.get(&key).is_none_or(|(at, _)| *at <= asked) {
            s.complete.goal_reads.insert(key, (asked, rows));
        }
    }
    settle_goals(s)
}

pub fn goal_note(s: &App, id: &str) -> Option<&'static str> {
    let waits = goal_waits(s, id);
    if waits.contains(&GoalWait::Stuck) {
        Some(GOAL_STUCK)
    } else if waits.contains(&GoalWait::Waiting) {
        Some(GOAL_WAITING)
    } else {
        None
    }
}

pub fn goals_waiting(s: &App) -> bool {
    !s.complete.goal_queued.is_empty()
}

pub fn goals_moved(s: &mut App) -> bool {
    let moved = settle_goals(s);
    let far: Vec<String> = s.complete.goal_queued.iter().filter(|(_, list)| list.iter().any(|g| g.host.is_some())).map(|(id, _)| id.clone()).collect();
    for id in far {
        super::queue::fetch(s, &id);
    }
    moved
}

fn settle_goals(s: &mut App) -> bool {
    let ids: Vec<String> = s.complete.goal_queued.keys().cloned().collect();
    let mut moved = false;
    for id in ids {
        let waits = goal_waits(s, &id);
        let Some(waiting) = s.complete.goal_queued.get_mut(&id) else { continue };
        let before = waiting.len();
        let mut wait = waits.iter();
        waiting.retain(|_| wait.next().is_some_and(|w| *w != GoalWait::Done));
        let ran = waiting.len() < before;
        if waiting.is_empty() {
            s.complete.goal_queued.remove(&id);
        }
        if ran {
            super::inspect::metadata_moved(s, &id);
        }
        moved |= ran;
    }
    moved
}

const GOAL_ASKED_UNKNOWN: &str = "Agenthail can't tell whether this goal was set, and sending it the same way gets the same answer. Check the chat, then use Set goal again as new in its Goal section.";

pub fn unknown_goals(s: &App, id: &str) -> Vec<String> {
    let mut goals: Vec<String> = s.complete.goal_keys.iter().filter(|((sess, _), (key, _))| sess == id && s.complete.told_unknown.contains(key)).map(|((_, goal), _)| goal.clone()).collect();
    goals.sort();
    goals
}

pub fn goal_as_new(s: &mut App, id: &str, goal: &str) {
    if s.hosts.client().is_none() || s.complete.goal_pending.contains(id) || !unknown_goals(s, id).iter().any(|g| g == goal) {
        return;
    }
    let goal = goal.to_string();
    if let Some((key, _)) = s.complete.goal_keys.remove(&(id.to_string(), goal.clone())) {
        s.complete.told_unknown.remove(&key);
    }
    let typed = format!("/goal {goal}");
    send_goal(s, id, goal, typed);
}

fn send_goal(s: &mut App, id: &str, argument: String, typed: String) {
    if !s.complete.goal_pending.insert(id.to_string()) {
        crate::note(s, id, "The goal is still being set.".into());
        return;
    }
    let (key, asked) = s.complete.goal_keys.entry((id.to_string(), argument.clone())).or_insert_with(|| (feed::catalog::request_key(), id.to_string())).clone();
    let asker = s.windows.current();
    let far = remote(s, id);
    crate::note(s, id, "Setting the goal…".into());
    spawn(s, move |c| {
        let result = c.goal_set(&asked, &argument, &key);
        Done::Goal(asked.clone(), typed.clone(), argument.clone(), key.clone(), asker, far.clone(), result)
    });
}

fn fork(s: &mut App, from: &str, prompt: &Prompt) {
    fork_at(s, from, &prompt.item_id, prompt.turn_id.clone(), prompt.text.clone());
}

pub fn fork_session(s: &mut App, from: &str) {
    fork_at(s, from, "", None, String::new());
}

fn fork_at(s: &mut App, from: &str, item: &str, turn: Option<String>, text: String) {
    if s.complete.forking {
        return;
    }
    if s.hosts.client().is_none() {
        crate::note(s, from, "Fixture mode: not forked".into());
        return;
    }
    s.complete.forking = true;
    let point = format!("{from}/{item}");
    if s.complete.fork_keys.get(&point).is_some_and(|(key, _)| s.complete.told_unknown.remove(key)) {
        s.complete.fork_keys.remove(&point);
    }
    let (key, sent_from) = s.complete.fork_keys.entry(point.clone()).or_insert_with(|| (feed::catalog::request_key(), from.to_string())).clone();
    let from = sent_from;
    let asker = s.windows.current();
    spawn(s, move |c| {
        let result = c.fork(&from, turn.as_deref(), &key);
        Done::Forked(from.clone(), point.clone(), text.clone(), key.clone(), asker, result)
    });
}

pub fn search(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let search = s.chat().popup.search.as_ref().filter(|q| q.session == x.id && !crate::shell::swipe::peeking(s))?;
    let pane = s.chat().id;
    let input = text_input(&search.query, k.text(BODY))
        .single_line()
        .key("prompt-search")
        .label("Search what you sent")
        .grow(1.0)
        .shrink()
        .color(theme::ink())
        .placeholder("Search what you sent".to_string(), ink3())
        .on_edit(move |s: &mut App| s.chats.edit(pane, |p| p.popup.search.as_mut().map(|q| &mut q.query)))
        .on_input_key(super::chat_pane::keyed(pane, search_key))
        .chain_on_focus_change(super::chat_pane::focused(pane));
    let scope = |label: &'static str, all: bool| {
        let on = search.all == all;
        row()
            .key(format!("prompt-scope-{}", if all { "all" } else { "session" }))
            .px(8.0)
            .py(3.0)
            .radius(7.0)
            .fill(if on { hover() } else { Color::TRANSPARENT })
            .hover(agenthail_ui::theme::tone(0.06))
            .on_press(super::chat_pane::act(pane, move |s, _| {
                if let Some(q) = s.chat_mut().popup.search.as_mut() {
                    q.all = all;
                    q.query.focused = true;
                }
            }))
            .child(text(label).font(k.text(CAPTION)).color(if on { theme::ink() } else { ink3() }))
    };
    let head = row().w_full().gap(8.0).items_center().child(input).child(scope("This chat", false)).child(scope("All chats", true)).child(text("esc").font(k.text(META)).color(ink3()));
    let mut list = col().key("prompt-results").w_full().gap(1.0);
    let forks = !search.all && complete::can_fork(x);
    match search.current() {
        None => list = list.child(text("Searching…").font(k.text(META)).color(ink3()).px(10.0).py(4.0)),
        Some(Err(error)) => list = list.child(text(format!("Couldn't search what you sent: {error}")).font(k.text(META)).color(fail()).px(10.0).py(4.0)),
        Some(Ok(found)) if found.is_empty() => {
            let empty = match (search.more, search.query.text.trim().is_empty()) {
                _ if !search.problems.is_empty() => "Nothing found where the search could look.",
                (true, _) => "Nothing among the newest prompts. Type more to narrow the search.",
                (false, true) => "Nothing sent yet.",
                (false, false) => "No sent prompt matches.",
            };
            list = list.child(text(empty).font(k.text(META)).color(ink3()).px(10.0).py(4.0));
        }
        Some(Ok(found)) => {
            let at = search.ix.min(found.len() - 1);
            for (i, p) in found.iter().enumerate().skip(at.saturating_sub(SHOWN - 1)).take(SHOWN) {
                let chosen = p.text.clone();
                let mut body = col().grow(1.0).min_w(0.0).gap(2.0).child(text(p.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string()).font(k.text(META)).color(theme::ink()).truncate());
                if search.all {
                    let title = session(s, &p.session_id).map(|x| x.title()).unwrap_or_else(|| "Another chat".into());
                    body = body.child(text(title).font(k.text(META)).color(ink3()).truncate());
                }
                let mut r = row()
                    .key(format!("prompt-{}-{}", p.session_id, p.item_id))
                    .w_full()
                    .gap(10.0)
                    .items_center()
                    .px(10.0)
                    .py(5.0)
                    .radius(8.0)
                    .hover(agenthail_ui::theme::tone(0.06))
                    .on_press(super::chat_pane::act(pane, move |s, _| use_prompt(s, &chosen)))
                    .child(body);
                if forks && p.session_id == x.id && complete::forkable(p) {
                    let (from, prompt) = (x.id.clone(), p.clone());
                    let label = if s.complete.forking {
                        "Forking…"
                    } else if fork_unknown(s, &x.id, &p.item_id) {
                        feed::menu::FORK_AS_NEW
                    } else {
                        "Fork from here"
                    };
                    r = r.child(
                        text(label)
                            .font(k.text(CAPTION))
                            .color(ink())
                            .key(format!("fork-{}", p.item_id))
                            .label("Start a new conversation with everything before this prompt, and this prompt in its composer")
                            .on_press(super::chat_pane::act(pane, move |s, _| fork(s, &from, &prompt))),
                    );
                }
                if i == at {
                    r = r.fill(theme::selected());
                }
                list = list.child(r);
            }
        }
    }
    if search.more && search.current().is_some_and(|r| r.as_ref().is_ok_and(|l| !l.is_empty())) {
        list = list.child(text("Showing the newest matches. Type more to narrow the search.").font(k.text(META)).color(ink3()).px(10.0).py(2.0));
    }
    for problem in &search.problems {
        list = list.child(text(problem.clone()).font(k.text(META)).color(fail()).px(10.0).py(2.0));
    }
    Some(col().key("prompt-search-panel").w_full().gap(6.0).px(12.0).pt(10.0).child(head).child(list))
}

#[cfg(test)]
mod goal_tests {
    use super::*;

    #[test]
    fn sent_history_that_loads_clears_an_earlier_failure_and_a_real_failure_still_says_so() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        s.complete.prompts_asked.insert("a".into(), 1);
        done(&mut s, Done::Prompts(1, "a".into(), Err("Agenthail didn't answer".into())));
        assert_eq!(s.status_line.get("a").map(String::as_str), Some("Couldn't load what you sent before: Agenthail didn't answer"));
        s.complete.prompts_asked.insert("a".into(), 2);
        done(&mut s, Done::Prompts(2, "a".into(), Ok(Vec::new())));
        assert_eq!(s.status_line.get("a"), None, "a later load takes the note away");
        crate::note(&mut s, "a", "Sent, not confirmed".into());
        s.complete.prompts_asked.insert("a".into(), 3);
        done(&mut s, Done::Prompts(3, "a".into(), Ok(Vec::new())));
        assert_eq!(s.status_line.get("a").map(String::as_str), Some("Sent, not confirmed"), "and leaves other notes alone");
        s.complete.prompts_asked.insert("a".into(), 4);
        done(&mut s, Done::Prompts(4, "a".into(), Err("Agenthail didn't answer".into())));
        assert_eq!(s.status_line.get("a").map(String::as_str), Some("Sent, not confirmed"), "a late failure doesn't cover a newer note");
    }

    #[test]
    fn an_interrupted_goal_keeps_its_key_until_set_again_as_new() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        s.hosts.connected(feed::catalog::Client::new("http://127.0.0.1:1", "t"));
        let point = ("a".to_string(), "ship it".to_string());
        send_goal(&mut s, "a", "ship it".into(), "/goal ship it".into());
        let key = s.complete.goal_keys[&point].0.clone();
        let interrupted = RespondError::from_status("goal-set", 409, r#"{"error":{"code":"action_outcome_unknown","message":"This request was interrupted before its outcome was recorded, so it may have happened."}}"#);
        done(&mut s, Done::Goal("a".into(), "/goal ship it".into(), "ship it".into(), key.clone(), super::super::window::MAIN, None, Err(interrupted)));
        assert_eq!(unknown_goals(&s, "a"), ["ship it"]);
        assert_eq!(s.complete.goal_keys[&point].0, key, "the interrupted goal keeps its key");
        assert!(s.status_line.get("a").is_some_and(|l| l.ends_with("Set goal again as new sends a new request.")));
        goal_as_new(&mut s, "a", "other");
        assert_eq!(s.complete.goal_keys[&point].0, key, "a goal that wasn't interrupted isn't sent from here");
        goal_as_new(&mut s, "a", "ship it");
        assert_ne!(s.complete.goal_keys[&point].0, key, "only the labeled control takes a fresh key");
        assert!(unknown_goals(&s, "a").is_empty());
        s.complete.goal_pending.clear();
        for goal in ["Ship: update docs", "Ship: deploy service"] {
            send_goal(&mut s, "a", goal.into(), format!("/goal {goal}"));
            let key = s.complete.goal_keys[&("a".to_string(), goal.to_string())].0.clone();
            let interrupted = RespondError::from_status("goal-set", 409, r#"{"error":{"code":"action_outcome_unknown","message":"may have happened"}}"#);
            done(&mut s, Done::Goal("a".into(), format!("/goal {goal}"), goal.into(), key, super::super::window::MAIN, None, Err(interrupted)));
        }
        assert_eq!(unknown_goals(&s, "a"), ["Ship: deploy service", "Ship: update docs"], "each interrupted goal is listed whole");
        goal_as_new(&mut s, "a", "Ship: update docs");
        assert_eq!(unknown_goals(&s, "a"), ["Ship: deploy service"], "only the chosen goal goes again");
    }
}
