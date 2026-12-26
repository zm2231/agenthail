use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

use feed::catalog::Session;
use feed::queue::{Op, Queued, undelivered};
use feed::delivery::{Outcome, Tone, outcomes};
use feed::search::Entry;
use feed::wake::Sender;
use rune::{El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use agenthail_ui::wake::channel;
use super::rail::rail_section;
use agenthail_ui::icons;
use agenthail_ui::theme::{self, BODY, META, CAPTION, ink, you, fail, ink3, ink2};
use crate::App;

pub enum Asked {
    TakeBack(Box<Queued>),
    Answer { session: String, ask: String },
    ShowSurface(String),
    ShowChat(String),
    AddComputer,
}

thread_local! {
    static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
}

pub fn ask(what: Asked) {
    ASKED.with_borrow_mut(|list| list.push(what));
    agenthail_ui::wake::poke();
}

#[derive(Default)]
struct Panel {
    sig: String,
    asked: Option<u64>,
    again: bool,
    history: Option<Result<Vec<Entry>, String>>,
    expanded: HashSet<i64>,
}

pub struct Delivery {
    panels: HashMap<String, Panel>,
    seq: u64,
    tx: Sender<(String, u64, Result<Vec<Entry>, String>)>,
    rx: Receiver<(String, u64, Result<Vec<Entry>, String>)>,
}

impl Default for Delivery {
    fn default() -> Self {
        let (tx, rx) = channel();
        Delivery { panels: HashMap::new(), seq: 0, tx, rx }
    }
}

fn shown(s: &App) -> Vec<Session> {
    let mut out: Vec<Session> = Vec::new();
    for id in super::follow::ids(s, super::follow::FACTS) {
        if super::follow::has(s, &id, super::follow::FACTS)
            && !out.iter().any(|x| x.id == id)
            && let Some(x) = super::gone::shown(s, &id)
        {
            out.push(x.clone());
        }
    }
    out
}

fn signature(s: &App, x: &Session) -> String {
    let mut parts: Vec<String> = s.queue_rows.iter().filter(|r| r.session_id == x.id).map(|r| format!("{}:{}", r.id, r.status)).collect();
    parts.push(format!("{}|{}|{}", x.queue_count, x.status, x.display.kind));
    parts.join(",")
}

pub fn stale(s: &mut App) {
    for panel in s.delivery.panels.values_mut() {
        panel.again = true;
    }
}

pub fn session_changed(s: &mut App, id: &str) {
    if let Some(panel) = s.delivery.panels.get_mut(id) {
        panel.again = true;
    }
}

#[cfg(test)]
pub fn shown_ids(s: &App, session: &str) -> Vec<i64> {
    s.delivery.panels.get(session).and_then(|p| p.history.as_ref()).and_then(|r| r.as_ref().ok()).map(|h| h.iter().map(|e| e.id).collect()).unwrap_or_default()
}

fn read(s: &mut App, x: &Session) {
    let Some(panel) = s.delivery.panels.get_mut(&x.id) else { return };
    if panel.asked.is_some() {
        panel.again = true;
        return;
    }
    super::queue::invalidate(s, &x.id);
    super::queue::fetch(s, &x.id);
    let Some(client) = s.hosts.client().cloned() else { return };
    s.delivery.seq += 1;
    let seq = s.delivery.seq;
    if let Some(panel) = s.delivery.panels.get_mut(&x.id) {
        panel.again = false;
        panel.asked = Some(seq);
    }
    let (id, tx) = (x.id.clone(), s.delivery.tx.clone());
    std::thread::spawn(move || {
        let history = client.session_history(&id);
        let _ = tx.send((id, seq, history));
    });
}

pub fn answer(s: &mut App, session: &str, ask: &str) {
    let decision = s.ov.inbox.inbox.as_ref().and_then(|i| i.decisions.iter().find(|d| super::answers::open_of(s, d).iter().any(|r| r.id == ask))).map(|d| d.id());
    match decision {
        Some(id) => {
            crate::over::nav::go(s, agenthail_ui::nav::Route::home());
            s.ov.inbox.open = Some(id);
        }
        None => crate::over::nav::go(s, agenthail_ui::nav::Route::session(session)),
    }
}

fn waits_on_decision(s: &App, ask: &str) -> bool {
    !ask.is_empty() && s.ov.inbox.inbox.as_ref().is_some_and(|i| i.decisions.iter().any(|d| super::answers::open_of(s, d).iter().any(|r| r.id == ask)))
}

#[cfg(test)]
pub fn asked() -> usize {
    ASKED.with_borrow(Vec::len)
}

pub fn forget_asked() {
    ASKED.take();
}

fn take_asked(s: &mut App) -> bool {
    let list = ASKED.with_borrow_mut(std::mem::take);
    for what in &list {
        crate::menubar::front(s);
        match what {
            Asked::TakeBack(row) => {
                let id = feed::composer::current(&s.rekeyed, &row.session_id).to_string();
                crate::over::nav::go(s, agenthail_ui::nav::Route::session(&id));
                super::queue::run(s, &id, (**row).clone(), Op::TakeBack);
            }
            Asked::Answer { session, ask } => {
                let id = feed::composer::current(&s.rekeyed, session).to_string();
                answer(s, &id, ask);
            }
            Asked::ShowSurface(surface) => crate::over::sessions::show_surface(s, surface),
            Asked::AddComputer => {
                crate::pairing::add_from_settings(s);
                continue;
            }
            Asked::ShowChat(id) => {
                let id = feed::composer::current(&s.rekeyed, id).to_string();
                crate::over::nav::go(s, agenthail_ui::nav::Route::session(&id));
            }
        }
        crate::shell::narrow::picked(s);
    }
    !list.is_empty()
}

pub fn poll(s: &mut App) -> bool {
    let mut changed = super::window::asked(s, take_asked);
    while let Ok((id, seq, history)) = s.delivery.rx.try_recv() {
        if let Some(panel) = s.delivery.panels.get_mut(&id)
            && panel.asked == Some(seq)
        {
            panel.asked = None;
            changed |= crate::differs::set(&mut panel.history, Some(history));
        }
    }
    let shown = shown(s);
    let before = s.delivery.panels.len();
    s.delivery.panels.retain(|id, _| shown.iter().any(|x| &x.id == id));
    changed |= s.delivery.panels.len() != before;
    for x in shown {
        let sig = signature(s, &x);
        changed |= !s.delivery.panels.contains_key(&x.id);
        let panel = s.delivery.panels.entry(x.id.clone()).or_default();
        if sig != panel.sig || (panel.again && panel.asked.is_none()) {
            panel.sig = sig;
            read(s, &x);
        }
    }
    changed
}

fn small(label: &str, key: String, disabled: bool, help: &str, on: impl Fn(&mut App) + 'static, k: &Kit) -> El {
    Button::new(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).disabled(disabled).help(help.to_string()).on_press(on).build(k).key(key)
}

fn queued_row(s: &App, x: &Session, item: &Queued, k: &Kit) -> El {
    let working = s.queue_working.contains(&(item.host.clone(), item.id));
    let problem = item.stuck();
    let mut actions = row().gap(4.0).items_center();
    if item.can_take_back() && !x.read_only {
        let (id, it) = (x.id.clone(), item.clone());
        actions = actions.child(small("Take back", format!("delivery-take-{}-{}", item.host, item.id), working, "Cancel this queued message and put its text back in the composer", move |s: &mut App| super::queue::run(s, &id, it.clone(), Op::TakeBack), k));
    }
    if item.can_cancel() {
        let (id, it) = (x.id.clone(), item.clone());
        actions = actions.child(small("Cancel", format!("delivery-cancel-{}-{}", item.host, item.id), working, "Cancel this queued message", move |s: &mut App| super::queue::run(s, &id, it.clone(), Op::Remove), k));
    }
    if waits_on_decision(s, &item.ask_id) {
        let (id, ask) = (x.id.clone(), item.ask_id.clone());
        actions = actions.child(small("Answer", format!("delivery-answer-{}-{}", item.host, item.id), false, "Open the decision this message is waiting on", move |s: &mut App| answer(s, &id, &ask), k));
    }
    let tone = if problem { you() } else { ink2() };
    let title = if item.target.trim().is_empty() { x.title() } else { feed::delivery::who(&item.target) };
    col()
        .key(format!("delivery-q-{}-{}", item.host, item.id))
        .w_full()
        .gap(3.0)
        .px(10.0)
        .py(8.0)
        .radius(10.0)
        .fill(if problem { you().alpha(0.08) } else { theme::tone(0.03) })
        .border(1.0, if problem { you().alpha(0.35) } else { theme::tone(0.07) })
        .child(row().w_full().gap(8.0).items_center().child(text(title).font(k.text(CAPTION)).color(theme::ink()).truncate().grow(1.0).min_w(0.0)).child(text(item.status_label()).font(k.text(META)).color(tone)))
        .child(text(item.headline()).font(k.text(META)).color(ink2()).truncate())
        .child(text(if working { "Working…".to_string() } else { item.summary(s.now) }).font(k.text(META)).color(tone).wrap().max_lines(3))
        .child(actions)
}

fn history_row(s: &App, session: &str, o: &Outcome, k: &Kit) -> El {
    let problem = o.tone == Tone::Problem;
    let open = s.delivery.panels.get(session).is_some_and(|p| p.expanded.contains(&o.id));
    let id = o.id;
    let session = session.to_string();
    let mut c = col()
        .key(format!("delivery-h-{id}"))
        .w_full()
        .gap(3.0)
        .py(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(el().size(6.0, 6.0).radius(3.0).fill(if problem { fail() } else { ink3() }))
                .child(text(o.label.clone()).font(k.text(CAPTION)).color(theme::ink()).truncate().grow(1.0).min_w(0.0))
                .child(text(feed::catalog::ago(&o.created_at, s.now)).font(k.text(META)).color(ink3())),
        )
        .child(text(o.route.clone()).font(k.text(META)).color(ink2()).truncate());
    if let Some(why) = &o.problem {
        c = c.child(text(why.clone()).font(k.text(META)).color(fail()).wrap());
    }
    let Some(detail) = o.detail.clone() else { return c };
    let toggle = row()
        .key(format!("delivery-more-{id}"))
        .gap(4.0)
        .items_center()
        .on_press(move |s: &mut App| {
            if let Some(panel) = s.delivery.panels.get_mut(&session)
                && !panel.expanded.remove(&id)
            {
                panel.expanded.insert(id);
            }
        })
        .child(icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(11.0)).color(ink()))
        .child(text(if open { "Hide message" } else { "Show message" }.to_string()).font(k.text(META)).color(ink()));
    c = c.child(toggle);
    if open {
        c = c.child(text(detail).font(k.text(BODY)).color(theme::ink()).wrap_anywhere().max_lines(20));
    }
    c
}

fn caption(label: &str, k: &Kit) -> El {
    text(label.to_string()).font(k.text(agenthail_ui::theme::BODY_STRONG)).color(agenthail_ui::theme::ink()).pt(4.0)
}

pub(crate) fn section(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let panel = s.delivery.panels.get(&x.id)?;
    let mut body = col().w_full().gap(6.0);
    let queued = s.queue.get(&x.id).map(|rows| undelivered(rows, &s.rekeyed, &x.id)).unwrap_or_default();
    let history: Vec<Outcome> = panel.history.as_ref().and_then(|r| r.as_ref().ok()).map(|h| outcomes(h)).unwrap_or_default().into_iter().filter(|o| o.queue_id.is_none_or(|q| !queued.iter().any(|w| w.id == q && w.host.is_empty()))).collect();
    if !queued.is_empty() {
        body = body.child(caption("Undelivered", k)).children(queued.iter().map(|q| queued_row(s, x, q, k)));
    }
    let queue_failed = s.queue_note.get(&x.id).filter(|n| n.starts_with(feed::queue::READ_FAILED));
    for problem in queue_failed.into_iter().chain(panel.history.as_ref().and_then(|r| r.as_ref().err())) {
        body = body.child(text(problem.clone()).font(k.text(META)).color(you()).wrap());
    }
    match &panel.history {
        None => body = body.child(text("Loading…".to_string()).font(k.text(META)).color(ink3())),
        Some(Ok(_)) if queued.is_empty() && history.is_empty() && queue_failed.is_none() => body = body.child(text("No deliveries for this chat yet.".to_string()).font(k.text(META)).color(ink2())),
        _ if !history.is_empty() => body = body.child(caption("Recent", k)).children(history.iter().map(|e| history_row(s, &x.id, e, k))),
        _ => {}
    }
    Some(rail_section("Delivery", body, k))
}
