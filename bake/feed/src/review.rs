use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::catalog::{Client, Pr, RespondError};
use crate::decisions::{Decision, Inbox, LeadHandled};
use crate::derive::{Entry, Work, WorkKey};

pub const RELEASE: &str = "v0.2.173";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Approve,
    Reject,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Approve => "approve",
            Verdict::Reject => "reject",
        }
    }

    pub fn outcome(self) -> &'static str {
        match self {
            Verdict::Approve => "Approved",
            Verdict::Reject => "Asked for changes",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub ledger_key: String,
    pub work_item: String,
    pub host: String,
}

pub fn key(ledger_key: &str, work_item: &str) -> String {
    format!("review:{ledger_key}:{work_item}")
}

pub fn target(d: &Decision) -> Option<Target> {
    if !d.is_review() || d.work_item.is_empty() {
        return None;
    }
    let ledger_key = if d.ledger_key.is_empty() { d.key.strip_prefix("review:")?.strip_suffix(d.work_item.as_str())?.strip_suffix(':')?.to_string() } else { d.ledger_key.clone() };
    (!ledger_key.is_empty()).then(|| Target { ledger_key, work_item: d.work_item.clone(), host: d.host.clone() })
}

pub fn of_work(listed: &[Decision], w: &Work) -> Option<Decision> {
    find_of_work(listed, w).cloned()
}

pub fn find_of_work<'a>(listed: &'a [Decision], w: &Work) -> Option<&'a Decision> {
    find_of_key(listed, &w.key())
}

pub fn find_of_key<'a>(listed: &'a [Decision], k: &WorkKey) -> Option<&'a Decision> {
    let review = key(&k.ledger, &k.id);
    listed.iter().find(|d| d.is_review() && (d.key == review || d.work_item == k.id && target(d).is_some_and(|t| t.ledger_key == k.ledger)))
}

pub fn lead_of<'a>(handled: &'a [LeadHandled], w: &Work) -> Option<&'a LeadHandled> {
    handled.iter().find(|h| h.work_item == w.id && h.ledger_key == w.ledger_key())
}

pub fn current(d: &Decision, w: &Work) -> bool {
    let (listed, loaded) = (crate::catalog::parse_time(&d.since), crate::catalog::parse_time(&w.submitted_at()));
    w.state == "in_review" && listed.zip(loaded).is_none_or(|(listed, loaded)| loaded == listed)
}

pub fn answers_for(inbox: &Inbox, w: &Work) -> bool {
    inbox.read.iter().any(String::is_empty) && (inbox.notes.is_empty() && !inbox.pending || w.ledger_key().starts_with("project:"))
}

pub const UNLISTED: &str = "Your reviews don't list this item, so it can't be reviewed here.";

pub fn unlisted_note(inbox: Option<&Inbox>, w: &Work, name_of: impl Fn(&str) -> String) -> String {
    let Some(inbox) = inbox else { return "Looking for this review…".into() };
    if let Some(h) = lead_of(&inbox.lead_handling, w) {
        return format!("{} is handling this first. It comes to you once they pass it on or stop to wait on you.", name_of(&h.held_by));
    }
    if inbox.parts.iter().any(|p| p.host.is_empty() && !p.read) {
        return "This computer's decisions couldn't be read, so this review can't be found yet.".into();
    }
    if !inbox.read.iter().any(String::is_empty) {
        return "Looking for this review…".into();
    }
    if !inbox.notes.is_empty() && !w.ledger_key().starts_with("project:") {
        return format!("This review can't be found yet. {}", inbox.notes.join(" "));
    }
    if inbox.pending && !w.ledger_key().starts_with("project:") {
        return "Looking for this review…".into();
    }
    UNLISTED.into()
}

pub fn note_problem(note: &str) -> Option<&'static str> {
    note.trim().is_empty().then_some("Say what it still needs.")
}

pub fn needs_newer(e: &RespondError) -> bool {
    e.answered && (e.status == 404 || e.code == "not_found" || e.message == "unsupported dashboard action" || e.message == "sessionId is required")
}

pub fn needs_newer_note() -> String {
    format!("Update Agenthail to review this. It needs {RELEASE} or later.")
}

pub fn submits(d: &Decision, verdict: Verdict) -> BTreeMap<String, u64> {
    match d.submit {
        None => BTreeMap::new(),
        Some(_) if verdict == Verdict::Approve && !d.submits.is_empty() => d.submits.clone(),
        Some(submit) => BTreeMap::from([(d.work_item.clone(), submit)]),
    }
}

pub fn moved_on(e: &RespondError) -> bool {
    e.answered && e.code == "moved_on"
}

pub fn moved_note(message: &str) -> String {
    let what = message.trim().trim_end_matches('.');
    if what.is_empty() { "Nothing was decided because it changed since you looked. Look at it again before you decide.".into() } else { format!("Nothing was decided because it changed since you looked: {what}.") }
}

pub fn refusal(e: &RespondError) -> String {
    match e.code.as_str() {
        "stale" => "It's no longer waiting for review.".into(),
        "moved_on" => moved_note(&e.message),
        "forbidden" => "Only you can review here, and the daemon didn't take this as you.".into(),
        _ => e.message.clone(),
    }
}

pub fn from_outcome(outcome: &str) -> Option<Verdict> {
    [Verdict::Approve, Verdict::Reject].into_iter().find(|v| v.outcome() == outcome)
}

pub fn decided(w: &Work, verdict: Verdict, at: &str) -> Work {
    let (state, phase) = match verdict {
        Verdict::Approve => ("done", "ship"),
        Verdict::Reject => ("in_progress", "build"),
    };
    let mut w = w.clone();
    w.state = state.into();
    w.phase = phase.into();
    w.timeline.push(Entry { at: at.into(), actor: crate::ledger::PERSON.into(), kind: "state".into(), state: Some(state.into()), ..Default::default() });
    w
}

pub fn pr_link<'a>(prs: impl IntoIterator<Item = &'a Pr>, number: Option<&str>) -> Option<&'a Pr> {
    let prs: Vec<&Pr> = prs.into_iter().filter(|p| p.url.starts_with("https://") || p.url.starts_with("http://")).collect();
    match number.and_then(|n| n.parse::<u64>().ok()) {
        Some(n) => prs.iter().find(|p| p.number == n || p.url.ends_with(&format!("/pull/{n}"))).or(prs.first()).copied(),
        None => prs.first().copied(),
    }
}

impl Client {
    pub fn work_review(&self, t: &Target, verdict: Verdict, note: &str, submits: &BTreeMap<String, u64>) -> Result<Value, RespondError> {
        let mut payload = json!({"ledgerKey": t.ledger_key, "workItem": t.work_item, "verdict": verdict.as_str(), "host": t.host});
        if !note.trim().is_empty() {
            payload["note"] = Value::String(note.trim().into());
        }
        if !submits.is_empty() {
            payload["submits"] = json!(submits);
        }
        self.action("work-review", payload).and_then(crate::catalog::confirmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn decision(json: &str) -> Decision {
        serde_json::from_str(json).unwrap()
    }

    fn daemon(replies: Vec<(u16, &'static str)>) -> (Client, mpsc::Receiver<(String, Value)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in replies {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let (mut key, mut length) = (String::new(), 0usize);
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    let header = header.trim_end();
                    if header.is_empty() {
                        break;
                    }
                    let (name, value) = header.split_once(':').unwrap();
                    match name.to_ascii_lowercase().as_str() {
                        "idempotency-key" => key = value.trim().into(),
                        "content-length" => length = value.trim().parse().unwrap(),
                        _ => {}
                    }
                }
                let mut raw = vec![0; length];
                reader.read_exact(&mut raw).unwrap();
                tx.send((key, serde_json::from_slice(&raw).unwrap())).unwrap();
                let mut stream = stream;
                write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (Client::new(&base, "secret"), rx)
    }

    #[test]
    fn a_review_item_reads_its_ledger_proof_and_prs() {
        let d = decision(
            r#"{"group":"review","kind":"review","key":"review:p-1:p-W6","sessionId":"holder","workItem":"p-W6","workTitle":"Wire review","ledgerKey":"p-1","phase":"check",
                "proof":{"pass":2,"fail":1,"pending":3},"prs":[{"url":"https://github.com/o/r/pull/12","number":12,"state":"OPEN","checks":"passing"}]}"#,
        );
        assert_eq!(target(&d), Some(Target { ledger_key: "p-1".into(), work_item: "p-W6".into(), host: String::new() }));
        assert_eq!(d.phase, "check");
        assert_eq!(d.proof.as_ref().map(|p| (p.pass, p.fail, p.pending)), Some((2, 1, 3)));
        assert_eq!(d.proof_line().as_deref(), Some("2 passed · 1 failed · 3 not run"));
        assert_eq!(d.prs[0].url, "https://github.com/o/r/pull/12");
        let remote = Decision { host: "h2".into(), ledger_key: String::new(), ..d.clone() };
        assert_eq!(target(&remote), Some(Target { ledger_key: "p-1".into(), work_item: "p-W6".into(), host: "h2".into() }));
        assert_eq!(target(&decision(r#"{"group":"waiting","sessionId":"s","workItem":"p-W6"}"#)), None);
    }

    #[test]
    fn the_work_screen_acts_only_on_a_review_listed_for_the_person() {
        let w = Work { id: "p-W6".into(), text: "Wire review".into(), assignee: Some("holder".into()), project: "p-1".into(), ledger_key: "project:p-1".into(), ..Default::default() };
        let listed = vec![Decision { host: "h2".into(), ..decision(r#"{"group":"review","key":"review:project:p-1:p-W6","sessionId":"h2::holder","workItem":"p-W6","ledgerKey":"project:p-1"}"#) }];
        assert_eq!(target(&of_work(&listed, &w).unwrap()).unwrap().host, "h2");
        let unkeyed = vec![Decision { key: "review:project:p-1:p-W6".into(), ledger_key: String::new(), ..listed[0].clone() }];
        assert_eq!(target(&of_work(&unkeyed, &w).unwrap()).unwrap().ledger_key, "project:p-1");
        let repo = Work { project: "repo:github.com/o/r".into(), ledger_key: String::new(), ..w.clone() };
        let repo_listed = vec![Decision { key: "review:repo:github.com/o/r:p-W6".into(), ledger_key: "repo:github.com/o/r".into(), ..listed[0].clone() }];
        assert!(of_work(&repo_listed, &repo).is_some());
        let other = vec![Decision { key: "review:project:p-0:p-W6".into(), ledger_key: "project:p-0".into(), ..listed[0].clone() }];
        assert_eq!(of_work(&other, &w), None);
        assert_eq!(of_work(&[], &w), None);
    }

    #[test]
    fn an_unlisted_review_says_why_it_is_missing() {
        let w = Work { id: "p-W31".into(), project: "p-1".into(), ledger_key: "project:p-1".into(), ..Default::default() };
        let name = |id: &str| if id == "lead" { "Lead".to_string() } else { id.to_string() };
        let page = |json: &str| serde_json::from_str::<crate::decisions::Page>(json).unwrap();
        assert_eq!(unlisted_note(None, &w, name), "Looking for this review…");

        let mut held = Inbox::default();
        held.add(page(r#"{"decisions":[],"leadHandling":[{"sessionId":"worker","heldBy":"lead","role":"lead","reason":"Ready for review","workItem":"p-W31","ledgerKey":"project:p-1"}]}"#), "", "", "h1");
        held.notes.push("katbox isn't answering, so its decisions aren't shown.".into());
        assert_eq!(lead_of(&held.lead_handling, &w).map(|h| h.session_id.as_str()), Some("worker"));
        assert_eq!(unlisted_note(Some(&held), &w, name), "Lead is handling this first. It comes to you once they pass it on or stop to wait on you.");
        let mut waiting = Inbox::default();
        waiting.add(page(r#"{"decisions":[],"leadHandling":[{"sessionId":"worker","heldBy":"lead","role":"lead","reason":"Waiting on the build","workItem":"p-W31","ledgerKey":"project:p-1"}]}"#), "", "", "h1");
        assert_eq!(unlisted_note(Some(&waiting), &w, name), unlisted_note(Some(&held), &w, name));
        let other = Work { id: "p-W32".into(), ..w.clone() };
        assert_eq!(lead_of(&held.lead_handling, &other), None);
        let elsewhere = Work { project: "p-0".into(), ledger_key: "project:p-0".into(), ..w.clone() };
        assert_eq!(lead_of(&held.lead_handling, &elsewhere), None);

        let mut read = Inbox::default();
        read.add(page(r#"{"decisions":[]}"#), "", "", "h1");
        read.notes.push("katbox isn't answering, so its decisions aren't shown.".into());
        assert_eq!(unlisted_note(Some(&read), &w, name), UNLISTED);
        let repo = Work { project: "repo:github.com/o/r".into(), ledger_key: "repo:github.com/o/r".into(), ..w.clone() };
        assert_eq!(unlisted_note(Some(&read), &repo, name), "This review can't be found yet. katbox isn't answering, so its decisions aren't shown.");
        read.notes.clear();
        assert_eq!(unlisted_note(Some(&read), &repo, name), UNLISTED);
        assert!(answers_for(&read, &repo));
        read.pending = true;
        assert_eq!(unlisted_note(Some(&read), &repo, name), "Looking for this review…", "a paired computer that hasn't answered yet may list it");
        assert!(!answers_for(&read, &repo), "so the item's own review need stays");
        assert_eq!(unlisted_note(Some(&read), &w, name), UNLISTED, "a project's reviews are this computer's alone");
        assert!(answers_for(&read, &w));

        use crate::decisions::{Part, Unread};
        type Got = crate::decisions::Read;
        let at = std::time::Instant::now();
        let merge = |was: Option<&Inbox>, read| Inbox::merged(was, read, at);
        let paired = merge(None, Got::Paired(Some(vec!["h2".into()])));
        let answered = merge(Some(&paired), Got::Part(Part { host: "h2".into(), name: "forge".into(), read: true, decided: true, ..Default::default() }));
        assert_eq!(unlisted_note(Some(&answered), &w, name), "Looking for this review…", "this computer's first read is still running");
        assert_eq!(unlisted_note(Some(&answered), &repo, name), "Looking for this review…");
        assert!(!answers_for(&answered, &w));
        let landed = merge(Some(&answered), Got::Part(Part { read: true, decided: true, ..Default::default() }));
        assert_eq!(unlisted_note(Some(&landed), &w, name), UNLISTED, "once it lands the real result shows");
        let failed = Part { failed: true, unread: Some(Unread::Failed), ..Default::default() };
        let unread = merge(Some(&answered), Got::Part(failed));
        assert_eq!(unlisted_note(Some(&unread), &w, name), "This computer's decisions couldn't be read, so this review can't be found yet.");
        assert_eq!(unlisted_note(Some(&unread), &repo, name), "This computer's decisions couldn't be read, so this review can't be found yet.");
    }

    #[test]
    fn a_review_is_acted_on_only_against_the_submit_it_lists() {
        let row = |state: &str, at: &str| Work { id: "p-W6".into(), state: state.into(), timeline: vec![serde_json::from_value(json!({"at": at, "kind": "state", "state": "in_review"})).unwrap()], ..Default::default() };
        let d = Decision { since: "2026-11-28T10:00:00.000000000Z".into(), ..Default::default() };
        assert!(current(&d, &row("in_review", "2026-11-28T10:00:00Z")));
        assert!(!current(&d, &row("in_review", "2026-11-27T10:00:00Z")), "an older submit still loaded");
        assert!(!current(&d, &row("in_review", "2026-11-28T11:00:00Z")), "a newer submit loaded before your reviews list it");
        assert!(!current(&d, &row("in_review", "2026-11-28T10:00:00.5Z")), "even a moment later");
        assert!(!current(&d, &row("in_progress", "2026-11-28T10:00:00Z")), "sent back since, or not read since the new submit");
        assert!(current(&Decision::default(), &row("in_review", "2026-11-27T10:00:00Z")), "a listing without a time takes the loaded submit");
    }

    #[test]
    fn approve_and_ask_for_changes_send_what_the_daemon_reads() {
        let ok = r#"{"ok":true,"result":{"outcome":"approved","workItem":"p-W6"}}"#;
        let (client, seen) = daemon(vec![(200, ok), (200, ok)]);
        let t = Target { ledger_key: "p-1".into(), work_item: "p-W6".into(), host: String::new() };
        client.work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap();
        let (key, body) = seen.recv().unwrap();
        assert!(!key.is_empty());
        assert_eq!(body, json!({"action": "work-review", "ledgerKey": "p-1", "workItem": "p-W6", "verdict": "approve", "host": ""}));
        let remote = Target { host: "h2".into(), ..t };
        client.work_review(&remote, Verdict::Reject, "  add the 404 test ", &BTreeMap::new()).unwrap();
        let (_, body) = seen.recv().unwrap();
        assert_eq!(body, json!({"action": "work-review", "ledgerKey": "p-1", "workItem": "p-W6", "verdict": "reject", "note": "add the 404 test", "host": "h2"}));
    }

    #[test]
    fn an_older_daemon_is_told_apart_from_a_refusal() {
        let (client, _seen) = daemon(vec![
            (400, r#"{"error":{"code":"invalid_request","message":"sessionId is required"}}"#),
            (400, r#"{"error":{"code":"invalid_request","message":"unsupported dashboard action"}}"#),
            (404, "not here"),
            (404, r#"{"error":{"code":"route_missing","message":"nothing here"}}"#),
            (409, r#"{"error":{"code":"stale","message":"this request was already answered or has expired"}}"#),
            (403, r#"{"error":{"code":"forbidden","message":"only the person reviews through work-review"}}"#),
            (400, r#"{"error":{"code":"invalid_request","message":"sending work back needs a note: what it still needs"}}"#),
            (504, r#"{"error":{"code":"host_outcome_unknown","message":"Host mac did not answer"}}"#),
            (202, r#"{"ok":true,"status":"submitted"}"#),
        ]);
        let t = Target { ledger_key: "p-1".into(), work_item: "p-W6".into(), host: String::new() };
        for _ in 0..4 {
            let e = client.work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap_err();
            assert!(needs_newer(&e), "{e:?}");
        }
        let stale = client.work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap_err();
        assert!(!needs_newer(&stale) && !stale.maybe_delivered);
        assert_eq!(refusal(&stale), "It's no longer waiting for review.");
        let forbidden = client.work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap_err();
        assert!(!needs_newer(&forbidden));
        assert_eq!(refusal(&forbidden), "Only you can review here, and the daemon didn't take this as you.");
        let note = client.work_review(&t, Verdict::Reject, "x", &BTreeMap::new()).unwrap_err();
        assert!(!needs_newer(&note));
        assert_eq!(refusal(&note), "sending work back needs a note: what it still needs");
        let unknown = client.work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap_err();
        assert!(unknown.maybe_delivered && !needs_newer(&unknown));
        let submitted = client.work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap_err();
        assert!(submitted.maybe_delivered && submitted.code == "submitted");
        let unsent = Client::new("http://127.0.0.1:0", "secret").work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap_err();
        assert!(!needs_newer(&unsent));
        assert_eq!(needs_newer_note(), "Update Agenthail to review this. It needs v0.2.173 or later.");
    }

    fn batch(submits: bool) -> Vec<Decision> {
        let page = |n: u64| if submits { format!(r#","submit":{n}"#) } else { String::new() };
        let json = format!(
            r#"{{"decisions":[{{"key":"review:project:p-1","group":"review","kind":"review","ledgerKey":"project:p-1","reviews":[
                {{"workItem":"p-W4","since":"2026-11-28T10:00:00Z"{}}},
                {{"workItem":"p-W6","since":"2026-11-28T12:00:00Z","feature":true{},"items":[
                    {{"workItem":"p-W7","since":"2026-11-28T12:30:00Z","parent":"p-W6"{}}},
                    {{"workItem":"p-W8","since":"2026-11-28T12:40:00Z","parent":"p-W6","feature":true{},"items":[{{"workItem":"p-W9","parent":"p-W8"{}}}]}}]}}]}}]}}"#,
            page(1),
            page(2),
            page(3),
            page(1),
            page(4)
        );
        let mut inbox = Inbox::default();
        inbox.add(serde_json::from_str(&json).unwrap(), "", "", "h1");
        inbox.settle();
        inbox.decisions
    }

    #[test]
    fn a_verdict_names_the_submits_the_person_saw() {
        let listed = batch(true);
        let by = |id: &str| listed.iter().find(|d| d.work_item == id).unwrap();
        assert_eq!(by("p-W7").submit, Some(3));
        let one = |pairs: &[(&str, u64)]| pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect::<BTreeMap<_, _>>();
        assert_eq!(submits(by("p-W4"), Verdict::Approve), one(&[("p-W4", 1)]));
        assert_eq!(submits(by("p-W6"), Verdict::Approve), one(&[("p-W6", 2), ("p-W7", 3), ("p-W8", 1), ("p-W9", 4)]), "approving a feature names every item under it");
        assert_eq!(submits(by("p-W8"), Verdict::Approve), one(&[("p-W8", 1), ("p-W9", 4)]));
        assert_eq!(submits(by("p-W6"), Verdict::Reject), one(&[("p-W6", 2)]), "sending a feature back decides only the feature");

        let ok = r#"{"ok":true,"result":{"outcome":"approved","workItem":"p-W6"}}"#;
        let (client, seen) = daemon(vec![(200, ok), (200, ok)]);
        let d = by("p-W6");
        client.work_review(&target(d).unwrap(), Verdict::Approve, "", &submits(d, Verdict::Approve)).unwrap();
        let (_, body) = seen.recv().unwrap();
        assert_eq!(body["submits"], json!({"p-W6": 2, "p-W7": 3, "p-W8": 1, "p-W9": 4}));

        let older = batch(false);
        let d = older.iter().find(|d| d.work_item == "p-W6").unwrap();
        assert_eq!(d.submit, None);
        assert!(submits(d, Verdict::Approve).is_empty());
        client.work_review(&target(d).unwrap(), Verdict::Approve, "", &submits(d, Verdict::Approve)).unwrap();
        let (_, body) = seen.recv().unwrap();
        assert!(body.get("submits").is_none(), "an older daemon gets nothing it doesn't read: {body}");
    }

    #[test]
    fn a_feature_names_the_items_from_its_own_computer_s_batch() {
        let page = |hour: u64, child: u64| {
            serde_json::from_str::<crate::decisions::Page>(&format!(
                r#"{{"decisions":[{{"key":"review:repo:o/r","group":"review","ledgerKey":"repo:o/r","reviews":[{{"workItem":"r-W1","since":"2026-11-28T{hour:02}:00:00Z","submit":1,"items":[{{"workItem":"r-W2","parent":"r-W1","since":"2026-11-28T10:0{child}:00Z","submit":{child}}}]}}]}}]}}"#
            ))
            .unwrap()
        };
        let mut inbox = Inbox::default();
        inbox.add(page(10, 2), "h2", "mini", "h1");
        inbox.add(page(9, 3), "h3", "forge", "h1");
        inbox.settle();
        let feature = inbox.decisions.iter().find(|d| d.work_item == "r-W1").unwrap();
        let child = inbox.decisions.iter().find(|d| d.work_item == "r-W2").unwrap();
        assert_eq!((feature.host.as_str(), child.host.as_str()), ("h3", "h2"), "each row is kept from a different computer");
        assert_eq!(submits(feature, Verdict::Approve), BTreeMap::from([("r-W1".to_string(), 1), ("r-W2".to_string(), 3)]), "the feature names its items from the batch it was listed in");
    }

    #[test]
    fn a_review_that_moved_on_is_refused_and_said_plainly() {
        let (client, seen) = daemon(vec![(409, r#"{"error":{"code":"moved_on","message":"p-W6 went back to in progress and was submitted again."}}"#), (409, r#"{"error":{"code":"moved_on","message":""}}"#)]);
        let t = Target { ledger_key: "p-1".into(), work_item: "p-W6".into(), host: String::new() };
        let e = client.work_review(&t, Verdict::Approve, "", &BTreeMap::from([("p-W6".to_string(), 2)])).unwrap_err();
        assert!(moved_on(&e) && !e.maybe_delivered && !needs_newer(&e));
        assert_eq!(refusal(&e), "Nothing was decided because it changed since you looked: p-W6 went back to in progress and was submitted again.");
        let (_, body) = seen.recv().unwrap();
        assert_eq!(body["submits"], json!({"p-W6": 2}));
        assert!(seen.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "a moved-on verdict is not sent again");
        let bare = client.work_review(&t, Verdict::Approve, "", &BTreeMap::new()).unwrap_err();
        assert_eq!(refusal(&bare), "Nothing was decided because it changed since you looked. Look at it again before you decide.");
    }

    #[test]
    fn asking_for_changes_needs_words() {
        assert_eq!(note_problem("  \n"), Some("Say what it still needs."));
        assert_eq!(note_problem("add a test"), None);
    }

    #[test]
    fn open_pr_takes_a_real_link_matching_the_number() {
        let prs = vec![Pr { number: 7, url: String::new(), ..Pr::default() }, Pr { number: 12, url: "https://github.com/o/r/pull/12".into(), ..Pr::default() }, Pr { number: 13, url: "https://github.com/o/r/pull/13".into(), ..Pr::default() }];
        assert_eq!(pr_link(&prs, Some("13")).map(|p| p.number), Some(13));
        assert_eq!(pr_link(&prs, Some("99")).map(|p| p.number), Some(12));
        assert_eq!(pr_link(&prs, None).map(|p| p.number), Some(12));
        assert_eq!(pr_link(&prs[..1], None), None);
    }
}
