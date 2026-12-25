use feed::decisions::Decision;

use crate::App;
use crate::over::{Need, NeedKind, Target};

pub(crate) fn first_for<'a>(s: &'a App, session: &str) -> Option<&'a Decision> {
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|d| d.session_id == session && !d.is_review())
}

pub fn answering<'a>(s: &'a App, n: &Need) -> Option<&'a feed::decisions::Decision> {
    if !matches!(n.target, Target::Session(_)) || !matches!(n.kind, NeedKind::Question | NeedKind::Approval) {
        return None;
    }
    backing(s, n).filter(|d| answers(d))
}

fn current(s: &App, session: &str, d: &Decision) -> bool {
    if !crate::over::request_led(s, session) {
        return true;
    }
    if crate::ui::answers::over(s, d) {
        return false;
    }
    // One whose answer isn't confirmed stays, and its card says so.
    let held: Vec<&feed::catalog::OpenRequest> = crate::ui::answers::open_or_unsure(s, session);
    let listed = crate::ui::answers::open_of(s, d);
    let sorted = |ids: Vec<&str>| -> Vec<String> {
        let mut ids: Vec<String> = ids.into_iter().map(String::from).collect();
        ids.sort();
        ids
    };
    sorted(held.iter().filter(|r| r.kind == "ask").map(|r| r.id.as_str()).collect()) == sorted(listed.iter().filter(|r| r.kind == "ask").map(|r| r.id.as_str()).collect())
        && listed.iter().filter(|r| r.kind != "ask").all(|r| held.iter().any(|h| h.id == r.id))
}

pub fn stale(s: &App, d: &Decision) -> bool {
    !d.session_id.is_empty() && !d.is_review() && !current(s, &d.session_id, d)
}

pub fn backing<'a>(s: &'a App, n: &Need) -> Option<&'a Decision> {
    match &n.target {
        Target::Session(session) => first_for(s, session).filter(|d| current(s, session, d)),
        Target::Work(key) => crate::over::listed_review(s, key),
        Target::Project(_) => None,
    }
}

pub fn replies(s: &App, d: &Decision) -> bool {
    d.is_parked() && !d.session_id.is_empty() && !crate::closed(s, &d.session_id)
}

pub(crate) fn answers(d: &Decision) -> bool {
    !d.is_review() && d.answerable && !d.requests.is_empty()
}
