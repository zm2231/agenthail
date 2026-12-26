use rune_kit::Kit;
use super::*;
use feed::gone::{Fix, Gone, Lost};

const RETRY: f64 = 20.0;

static LOOKUPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(PartialEq)]
pub enum Look {
    Pending,
    Found(Box<Gone>),
    Deleted(String),
    Failed(String),
}

pub struct Missing {
    pub id: String,
    pub look: Look,
    asked: f64,
    asking: Option<u64>,
    pub fixing: Option<(Fix, u64)>,
    fresh: bool,
    stale: bool,
    pub error: Option<String>,
}

pub fn shown<'a>(s: &'a App, id: &str) -> Option<&'a Session> {
    session(s, id).or_else(|| match s.missing.get(id) {
        Some(Missing { look: Look::Found(g), .. }) => Some(&g.row),
        _ => None,
    })
}

fn not_found(id: String, why: String, at: f64) -> Missing {
    Missing { id, look: Look::Failed(why), asked: at, asking: None, fixing: None, fresh: false, stale: false, error: None }
}

fn due(m: &Missing, clock: f64) -> bool {
    if m.asking.is_some() || m.fixing.is_some() {
        return false;
    }
    if m.stale || m.asked == f64::NEG_INFINITY {
        return true;
    }
    match &m.look {
        Look::Found(g) => g.incomplete && agenthail_ui::wake::due_clock(m.asked + RETRY, clock),
        Look::Deleted(_) => false,
        Look::Pending | Look::Failed(_) => agenthail_ui::wake::due_clock(m.asked + RETRY, clock),
    }
}

pub fn watch(s: &mut App) -> bool {
    let shown = super::follow::ids(s, super::follow::ANY);
    let before = s.missing.len();
    s.missing.retain(|id, _| shown.contains(id));
    s.last_rows.retain(|id, _| shown.contains(id));
    let mut changed = s.missing.len() != before;
    for id in shown {
        changed |= watch_one(s, id);
    }
    changed
}

fn watch_one(s: &mut App, id: String) -> bool {
    if let Some(x) = session(s, &id).filter(|x| !x.archived)
        && s.missing.get(&id).is_none_or(|m| m.fixing.is_none())
    {
        if s.last_rows.get(&id) != Some(x) {
            s.last_rows.insert(id.clone(), x.clone());
        }
        if s.missing.remove(&id).is_none() {
            return false;
        }
        super::inspect::returned(s, &id);
        super::session_menu::changed(s, &id);
        return true;
    }
    if super::session_menu::changing(s, &id) {
        return false;
    }
    let Some(client) = s.hosts.client().cloned() else {
        if s.missing.contains_key(&id) {
            return false;
        }
        let why = if s.fixtures.is_some() { "This chat isn't in the recording.".to_string() } else { s.link.problem.as_ref().map_or_else(|| format!("Agenthail isn't connected: {}", s.status), |p| p.detail()) };
        s.missing.insert(id.clone(), not_found(id, why, s.clock));
        return true;
    };
    if s.snapshots == 0 && !s.status.starts_with("daemon:") {
        return false;
    }
    if s.missing.get(&id).is_some_and(|m| !due(m, s.clock)) {
        return false;
    }
    let seq = LOOKUPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let first = match s.missing.get_mut(&id) {
        Some(m) => {
            m.asked = s.clock;
            m.asking = Some(seq);
            m.stale = false;
            false
        }
        None => {
            s.missing.insert(id.clone(), Missing { id: id.clone(), look: Look::Pending, asked: s.clock, asking: Some(seq), fixing: None, fresh: false, stale: false, error: None });
            true
        }
    };
    let known = s.last_rows.get(&id).cloned().or_else(|| s.ov.d.session(&id).cloned());
    let tx = s.outbox.clone();
    std::thread::spawn(move || {
        let result = client.look_up(&id, known.as_ref());
        let _ = tx.send(Bg::Looked(id, seq, result));
    });
    first
}

pub fn looked(s: &mut App, id: &str, seq: u64, result: Result<Gone, Lost>) -> bool {
    if s.missing.get(id).is_none_or(|m| m.asking != Some(seq)) {
        return false;
    }
    let look = match result {
        Ok(g) => Look::Found(Box::new(g)),
        Err(Lost::Deleted(e)) => Look::Deleted(e),
        Err(Lost::Failed(e)) => Look::Failed(e),
        Err(Lost::Moved(now)) => {
            s.missing.remove(id);
            if !s.rekeyed.contains_key(id) {
                crate::follow_rekeys(s, [(id.to_string(), now)]);
            }
            return true;
        }
    };
    let Some(m) = s.missing.get_mut(id) else { return false };
    m.asking = None;
    let moved = !std::mem::replace(&mut m.fresh, true) || m.look != look;
    m.look = look;
    moved
}

pub fn settled(s: &App, id: &str) -> bool {
    s.missing.get(id).is_none_or(|m| m.fresh)
}

pub fn changed(s: &mut App, id: &str) {
    if let Some(m) = s.missing.get_mut(id) {
        m.stale = true;
    }
}

pub fn recheck(s: &mut App, id: &str) {
    if let Some(m) = s.missing.get_mut(id) {
        m.fresh = false;
        m.asking = None;
        m.asked = f64::NEG_INFINITY;
    }
}

fn fix(s: &mut App, id: &str, fix: Fix) {
    let Some(client) = s.hosts.client().cloned() else { return };
    if s.missing.get(id).is_none_or(|m| !m.fresh || m.fixing.is_some() || super::session_menu::changing(s, &m.id)) {
        return;
    }
    let Some(m) = s.missing.get_mut(id) else { return };
    s.menus.busy.insert((m.id.clone(), "menu"));
    let seq = LOOKUPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    m.fixing = Some((fix, seq));
    m.asking = None;
    m.error = None;
    let (id, tx) = (m.id.clone(), s.outbox.clone());
    std::thread::spawn(move || {
        let result = client.fix(&id, fix);
        let _ = tx.send(Bg::Fixed(id, seq, fix, result));
    });
}

pub fn fixed(s: &mut App, id: &str, seq: u64, fix: Fix, result: Result<(), feed::catalog::RespondError>) {
    s.menus.busy.remove(&(id.to_string(), "menu"));
    let asked_now = s.missing.get(id).is_some_and(|m| m.fixing.is_some_and(|(_, n)| n == seq));
    if asked_now && matches!(fix, Fix::Reopen | Fix::Unarchive) && result.as_ref().is_err_and(|e| e.code == feed::gone::RESUME_FAILED) {
        super::session_menu::land(s, id, feed::menu::Patch::Archived(false));
    }
    let said = result.err().map(|e| match e.code.as_str() {
        feed::gone::RESUME_FAILED => format!("{} didn't finish: {}", fix.doing(), e.message),
        _ if e.maybe_delivered => format!("{} may not have gone through: {}", fix.doing(), e.message),
        _ => format!("{} didn't work: {}", fix.doing(), e.message),
    });
    if let Some(e) = &said {
        crate::over::say_on(s, id, e.clone());
    }
    let Some(m) = s.missing.get_mut(id).filter(|m| m.fixing.is_some_and(|(_, n)| n == seq)) else { return };
    m.fixing = None;
    m.fresh = false;
    m.asked = f64::NEG_INFINITY;
    m.error = said;
}

fn banner(s: &App, m: &Missing, g: &Gone, k: &Kit) -> El {
    let mut text_col = col().grow(1.0).min_w(0.0).gap(3.0).child(text(g.note()).font(k.text(BODY_STRONG)).color(theme::ink()).wrap());
    if let Some(e) = &g.read_error {
        text_col = text_col.child(text(format!("Couldn't read all of its conversation: {e}")).font(k.text(META)).color(you()).wrap());
    }
    if let Some(e) = &m.error {
        text_col = text_col.child(text(e.clone()).font(k.text(META)).color(fail()).wrap());
    }
    let mut actions = Vec::new();
    if let Some(f) = g.fix {
        let label = match (m.fixing, m.fresh) {
            (Some(_), _) => format!("{}…", f.doing()),
            (None, false) => "Checking…".to_string(),
            (None, true) => f.label().to_string(),
        };
        let id = m.id.clone();
        actions.push(Button::new(label).variant(ButtonVariant::Ghost).build(k).key("gone-fix").on_press(move |s: &mut App| self::fix(s, &id, f)));
    }
    if crate::over::inbox::can_dismiss(s, &m.id, None) {
        let id = m.id.clone();
        actions.push(Button::new("Dismiss").variant(ButtonVariant::Ghost).build(k).key("waiting-dismiss").on_press(move |s: &mut App| crate::over::inbox::dismiss_in_session(s, &id, None)));
    }
    let said = row().w_full().gap(12.0).items_center().child(icon(&icons::CLOCK, k.text_size(16.0)).color(you())).child(text_col);
    let r = match agenthail_ui::form::compact() && !actions.is_empty() {
        true => col().w_full().gap(4.0).child(said).child(row().w_full().gap(8.0).justify_end().children(actions)),
        false => said.children(actions),
    };
    let r = r.key("gone-note").px(14.0).py(10.0).radius(12.0).fill(you().alpha(0.10)).border(1.0, you().alpha(0.25));
    col().w_full().px(agenthail_ui::form::gutter(32.0)).pb(12.0).child(r)
}

fn failed_view(message: &str, k: &Kit) -> El {
    col()
        .key("gone-failed")
        .w_full()
        .grow(1.0)
        .items_center()
        .justify_center()
        .gap(12.0)
        .px(agenthail_ui::form::gutter(24.0))
        .child(text(message.to_string()).font(k.text(BODY_STRONG)).color(ink2()).wrap())
        .child(Button::new("Go to Home").variant(ButtonVariant::Ghost).build(k).key("gone-now").on_press(|s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::home())))
        .child(el().h(80.0))
}

fn exchanges(g: &Gone, k: &Kit) -> El {
    let turn = |who: &str, body: &str, color: Color| col().w_full().gap(4.0).child(label(who, k)).child(text(body.to_string()).font(k.text(BODY)).color(color).wrap());
    let head = text(g.history.note()).font(k.text(META)).color(ink3()).wrap();
    let list = col().w_full().max_w(agenthail_ui::page::metrics().column_max).gap(18.0).px(agenthail_ui::form::gutter(32.0)).py(16.0).child(head).children(g.exchanges.iter().map(|e| {
        let mut c = col().w_full().gap(10.0);
        if !e.user.is_empty() {
            c = c.child(turn(&e.from, &e.user, theme::ink()));
        }
        if !e.assistant.is_empty() {
            c = c.child(turn("Agent", &e.assistant, ink2()));
        }
        c
    }));
    crate::shell::beside::scrolls("gone-exchanges", col().w_full().grow(1.0).min_h(0.0).items_center().scroll(ScrollSpec { stick_bottom: true }), 0.0).child(list)
}

pub fn list(s: &App, id: &str) -> Option<String> {
    let Look::Found(g) = &s.missing.get(id)?.look else { return None };
    if !g.exchanges.is_empty() {
        return Some("gone-exchanges".into());
    }
    s.panes.get(id).is_some_and(|p| !p.blocks.is_empty()).then(|| transcript::list(s, id))
}

pub fn screen(s: &App, id: &str, k: &Kit) -> El {
    let Some(m) = s.missing.get(id) else { return transcript::loading("Loading chats…".into(), k) };
    match &m.look {
        Look::Pending => transcript::loading("Looking for this chat…".into(), k),
        Look::Deleted(e) | Look::Failed(e) => failed_view(e, k),
        Look::Found(g) => {
            let center = col().grow(1.0).h_full().min_w(0.0).child(header(s, &g.row, k)).child(banner(s, m, g, k)).children(crate::over::session_ask(s, id).map(|d| super::session::card_region(crate::over::decision_card::placed(crate::over::decisions::ask_card(s, d, k)))));
            if !g.exchanges.is_empty() {
                center.child(exchanges(g, k))
            } else if s.panes.get(id).is_some_and(|p| !p.blocks.is_empty()) {
                conversation(s, id, center, k)
            } else {
                center.child(col().key("gone-empty").w_full().grow(1.0).px(agenthail_ui::form::gutter(24.0)).items_center().justify_center().child(text(g.empty_note()).font(k.text(BODY_STRONG)).color(ink3()).wrap()).child(el().h(80.0)))
            }
        }
    }
}

#[cfg(test)]
pub fn looked_for_test(id: &str, look: Look) -> Missing {
    Missing { id: id.into(), look, asked: f64::INFINITY, asking: Some(0), fixing: None, fresh: true, stale: false, error: None }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn missing(look: Look, asked: f64) -> Missing {
        Missing { id: "s1".into(), look, asked, asking: None, fixing: None, fresh: true, stale: false, error: None }
    }

    #[test]
    fn an_answered_lookup_waits_for_a_change_and_a_failed_one_retries() {
        let mut m = missing(Look::Deleted("gone".into()), 0.0);
        assert!(!due(&m, 1000.0), "an answer isn't looked up again on a timer");
        m.stale = true;
        assert!(due(&m, 1000.0), "a change to the chat looks it up again");
        m.stale = false;
        m.asked = f64::NEG_INFINITY;
        assert!(due(&m, 0.0), "an action on it looks it up again");
        let mut f = missing(Look::Failed("offline".into()), 0.0);
        assert!(!due(&f, RETRY - 1.0));
        assert!(due(&f, RETRY));
        f.stale = true;
        assert!(due(&f, 1.0), "a change after a failed lookup looks it up again at once");
        f.asking = Some(1);
        assert!(!due(&f, RETRY), "one lookup at a time");
        let gone = |incomplete| Gone { row: Session::default(), why: feed::gone::Why::Unlisted, fix: None, exchanges: Vec::new(), read_error: None, history: Default::default(), incomplete };
        assert!(!due(&missing(Look::Found(Box::new(gone(false))), 0.0), RETRY));
        let partial = missing(Look::Found(Box::new(gone(true))), 0.0);
        assert!(!due(&partial, RETRY - 1.0));
        assert!(due(&partial, RETRY), "a lookup that failed part way tries again");
    }

    #[test]
    fn a_reopen_that_failed_after_the_session_listed_again_still_says_so() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        let row: Session = serde_json::from_value(serde_json::json!({"id": "s1", "surface": "claude", "name": "Fix the importer", "status": "offline", "archived": true})).unwrap();
        s.sessions = vec![row].into();
        s.ov.live.take_sessions("2026-11-29T10:00:00Z", "e", 1, s.sessions.to_vec());
        s.sessions = s.ov.live.shared_sessions();
        let mut m = missing(Look::Pending, 0.0);
        m.fixing = Some((Fix::Reopen, 7));
        s.missing.insert("s1".into(), m);
        let e = feed::catalog::RespondError { message: "it's unarchived, but it couldn't start again: no Claude".into(), code: feed::gone::RESUME_FAILED.into(), maybe_delivered: false, reply: serde_json::Value::Null, answered: true, status: 200 };
        fixed(&mut s, "s1", 7, Fix::Reopen, Err(e));
        assert!(crate::session(&s, "s1").is_some_and(|x| !x.archived), "it was unarchived, so it shows unarchived at once");
        let said = "Reopening didn't finish: it's unarchived, but it couldn't start again: no Claude";
        assert_eq!(s.missing["s1"].error.as_deref(), Some(said), "the banner says it while it shows");
        assert_eq!(s.ov.notice.as_deref(), Some(said), "and so does the notice, which outlasts the banner");
        assert!(watch_one(&mut s, "s1".into()), "the chat lists again, so the live view replaces the banner");
        assert_eq!(s.ov.notice.as_deref(), Some(said));
        s.ov.notice = None;
        s.missing.insert("s1".into(), missing(Look::Pending, 0.0));
        let w = super::super::window::open(&mut s, "s1");
        let e = feed::catalog::RespondError { message: "no Claude".into(), code: "conflict".into(), maybe_delivered: false, reply: serde_json::Value::Null, answered: false, status: 409 };
        fixed(&mut s, "s1", 8, Fix::Reopen, Err(e));
        assert_eq!(s.ov.notice.as_deref(), Some("Reopening didn't work: no Claude"), "the person left and came back before it answered");
        super::super::window::within(&mut s, w, |s| assert_eq!(super::super::notice_here(s, false), Some("Reopening didn't work: no Claude"), "the chat's own window shows it too"));
        super::super::window::within(&mut s, w, |s| s.ov.notice = Some("Something else".into()));
        super::super::window::within(&mut s, w, |s| assert_eq!(super::super::notice_here(s, false), Some("Reopening didn't work: no Claude"), "another notice stays in the main window"));
    }

    #[test]
    fn a_session_found_under_another_id_is_followed_there_instead_of_called_unlisted() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        let row: Session = serde_json::from_value(serde_json::json!({"id": "hb::s1", "surface": "claude", "name": "Fix the importer", "status": "idle", "host": {"id": "hb", "name": "studio-b", "state": "connected"}})).unwrap();
        s.sessions = vec![row].into();
        crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("s1"));
        let mut m = missing(Look::Pending, 0.0);
        m.asking = Some(5);
        s.missing.insert("s1".into(), m);
        looked(&mut s, "s1", 4, Err(Lost::Moved("hb::s1".into())));
        assert_eq!(s.selected(), Some("s1"), "an older lookup's answer is ignored");
        looked(&mut s, "s1", 5, Err(Lost::Moved("hb::s1".into())));
        assert_eq!(s.selected(), Some("hb::s1"), "the open screen follows the chat to its new id");
        assert!(!s.missing.contains_key("s1"), "no note says the old id is gone");
        assert_eq!(s.chat().nav.tabs().iter().map(|t| t.route().cloned()).collect::<Vec<_>>(), [Some(agenthail_ui::nav::Route::session("hb::s1"))]);
        let mut back = missing(Look::Pending, 0.0);
        back.id = "hb::s1".into();
        back.asking = Some(6);
        s.missing.insert("hb::s1".into(), back);
        looked(&mut s, "hb::s1", 6, Err(Lost::Moved("s1".into())));
        assert_eq!(s.selected(), Some("s1"), "moved back, the screen follows it home");
        assert_eq!((feed::composer::current(&s.rekeyed, "s1"), feed::composer::current(&s.rekeyed, "hb::s1")), ("s1", "s1"), "no cycle: {:?}", s.rekeyed);
        assert_eq!(s.chat().nav.tabs().iter().map(|t| t.route().cloned()).collect::<Vec<_>>(), [Some(agenthail_ui::nav::Route::session("s1"))]);
    }

    #[test]
    fn a_lookup_answered_after_the_daemon_rekeyed_the_session_leaves_the_rekey_alone() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        let row: Session = serde_json::from_value(serde_json::json!({"id": "s1", "surface": "claude", "name": "Fix the importer", "status": "idle"})).unwrap();
        s.sessions = vec![row].into();
        crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("s1"));
        let mut m = missing(Look::Pending, 0.0);
        m.asking = Some(5);
        s.missing.insert("s1".into(), m);
        crate::follow_rekeys(&mut s, [("s1".to_string(), "s1b".to_string())]);
        assert_eq!(s.selected(), Some("s1b"));
        looked(&mut s, "s1", 5, Err(Lost::Moved("hb::s1".into())));
        assert_eq!(s.rekeyed.get("s1").map(String::as_str), Some("s1b"), "the daemon's rekey stands");
        assert_eq!(s.selected(), Some("s1b"));
        assert!(!s.missing.contains_key("s1"));
    }

    #[test]
    fn a_late_move_back_chains_through_a_newer_rekey_of_where_it_lands() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("hb::s1"));
        let mut m = missing(Look::Pending, 0.0);
        m.id = "hb::s1".into();
        m.asking = Some(5);
        s.missing.insert("hb::s1".into(), m);
        crate::follow_rekeys(&mut s, [("s1".to_string(), "s2".to_string())]);
        looked(&mut s, "hb::s1", 5, Err(Lost::Moved("s1".into())));
        assert_eq!(s.rekeyed.get("s1").map(String::as_str), Some("s2"), "the daemon's rekey stands");
        assert_eq!(feed::composer::current(&s.rekeyed, "hb::s1"), "s2");
        assert_eq!(s.selected(), Some("s2"), "the screen ends where the chat is now");
    }

    #[test]
    fn an_offline_sessions_open_ask_is_answerable_on_its_screen() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        let row: Session = serde_json::from_value(serde_json::json!({"id": "s1", "surface": "claude", "name": "Fix the importer", "status": "offline", "ended": true})).unwrap();
        let ask = serde_json::json!({"id": "ask-g1", "kind": "ask", "title": "Approve Claude account pool", "optionsOnly": true, "questions": [{"question": "Approve Claude account pool?", "options": [{"id": "approve", "label": "Approve"}, {"id": "decline", "label": "Decline"}]}]});
        let d: feed::decisions::Decision = serde_json::from_value(serde_json::json!({"group": "waiting", "sessionId": "s1", "kind": "ask", "reason": "Approve Claude account pool", "since": "2026-11-27T08:58:00Z", "answerable": true, "requests": [ask]})).unwrap();
        let card = format!("ask-card-{}", d.id());
        s.ov.inbox.inbox = Some(feed::decisions::Inbox { decisions: vec![d], read: vec![String::new()], decided: vec![String::new()], ..Default::default() });
        crate::rebuild(&mut s);
        crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("s1"));
        let gone = Gone { row, why: feed::gone::Why::Unlisted, fix: None, exchanges: Vec::new(), read_error: None, history: Default::default(), incomplete: false };
        s.missing.insert("s1".into(), missing(Look::Found(Box::new(gone)), 0.0));
        let size = (1200.0, 800.0);
        let spec = rune::AppSpec::<App> { ..rune::AppSpec::new("Agenthail", size, crate::init, crate::ui::view) };
        let mut rt = rune::App::new(spec).init(move || s).headless_runtime(size, rune::Env { system_dark: true, scale: 1.0 });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let said: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.or(e.label)).collect();
        assert!(rt.presented(&card).is_some(), "the ask shows as a card: {said:?}");
        assert!(said.iter().any(|t| t == "Approve") && said.iter().any(|t| t == "Decline"), "with its choices: {said:?}");
    }

    #[test]
    fn an_archived_session_on_screen_says_so_and_offers_reopen() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        let row: Session = serde_json::from_value(serde_json::json!({"id": "s1", "surface": "claude", "name": "Fix the importer", "alias": "fixer", "status": "idle", "archived": true})).unwrap();
        s.sessions = vec![row.clone()].into();
        crate::over::nav::go(&mut s, agenthail_ui::nav::Route::session("s1"));
        let gone = Gone { row, why: feed::gone::Why::Archived, fix: Some(Fix::Reopen), exchanges: Vec::new(), read_error: None, history: Default::default(), incomplete: false };
        s.missing.insert("s1".into(), missing(Look::Found(Box::new(gone)), 0.0));
        let size = (1200.0, 800.0);
        let spec = rune::AppSpec::<App> { ..rune::AppSpec::new("Agenthail", size, crate::init, crate::ui::view) };
        let mut rt = rune::App::new(spec).init(move || s).headless_runtime(size, rune::Env { system_dark: true, scale: 1.0 });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let said: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text.or(e.label)).collect();
        assert!(said.iter().any(|t| t == "This chat was archived. You're reading what it last had."), "{said:?}");
        assert!(rt.presented("gone-fix").is_some() && said.iter().any(|t| t == "Reopen"), "{said:?}");
    }
}
