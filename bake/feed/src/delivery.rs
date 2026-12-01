use crate::catalog::{Client, enc};
use crate::search::{Entry, failure};

pub const SESSION_HISTORY: usize = 50;
pub const RECENT_HISTORY: usize = 50;
pub const OUTCOMES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Done,
    Pending,
    Problem,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub id: i64,
    pub label: String,
    pub target: String,
    pub route: String,
    pub detail: Option<String>,
    pub is_error: bool,
    pub tone: Tone,
    pub created_at: String,
}

fn some(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Clone, Copy, PartialEq)]
enum Act {
    Steer,
    Compact,
    Interrupt,
    Model,
    Goal,
    GoalClear,
    Status,
}

const CONTROL_KINDS: [&str; 6] = ["control-accepted", "control-failed", "reply", "transport-accepted", "delivered", "unknown"];

fn act(kind: &str, operation: Option<&str>, message: &str) -> Option<Act> {
    if !CONTROL_KINDS.contains(&kind) || operation.is_some_and(|o| o != "control") {
        return None;
    }
    match message {
        "steer" | "busy steer" => Some(Act::Steer),
        "compact" => Some(Act::Compact),
        "interrupt" => Some(Act::Interrupt),
        "model" => Some(Act::Model),
        "status" => Some(Act::Status),
        "goal clear" => Some(Act::GoalClear),
        m if m.starts_with("goal ") => Some(Act::Goal),
        _ => None,
    }
}

fn act_label(a: Act, evidence: &str) -> &'static str {
    let failed = matches!(evidence, "failed" | "unknown");
    let sent = matches!(evidence, "transport_accepted" | "submitted" | "queued");
    match (a, failed, sent) {
        (Act::Steer, true, _) => "Not added to its running turn",
        (Act::Steer, _, true) => "Sent into its running turn",
        (Act::Steer, ..) => "Added to its running turn",
        (Act::Compact, true, _) => "Not compacted",
        (Act::Compact, _, true) => "Compaction asked for",
        (Act::Compact, ..) => "Compacted",
        (Act::Interrupt, true, _) => "Not stopped",
        (Act::Interrupt, _, true) => "Stop asked for",
        (Act::Interrupt, ..) => "Stopped its turn",
        (Act::Model, true, _) => "Model not changed",
        (Act::Model, ..) => "Model changed",
        (Act::Goal, true, _) => "Goal not set",
        (Act::Goal, ..) => "Goal set",
        (Act::GoalClear, true, _) => "Goal not cleared",
        (Act::GoalClear, ..) => "Goal cleared",
        (Act::Status, ..) => "",
    }
}

fn label(evidence: &str) -> Option<&'static str> {
    Some(match evidence {
        "queued" => "Queued",
        "transport_accepted" => "Sent",
        "submitted" => "Sent, not confirmed",
        "held" => "Held until it can be delivered",
        "delivered" => "Delivered",
        "reply_observed" => "Replied",
        "failed" => "Not delivered",
        "unknown" => "Never confirmed",
        "canceled" => "Canceled",
        _ => return None,
    })
}

fn tone(evidence: &str) -> Tone {
    match evidence {
        "delivered" | "reply_observed" => Tone::Done,
        "failed" | "unknown" => Tone::Problem,
        _ => Tone::Pending,
    }
}

pub fn problem(error: &str) -> String {
    let e = error.trim();
    if e.contains("before its saved cursor") {
        return "The conversation it watches was rewritten, so Agenthail can't tell which replies are new. Remove this handoff and add it again.".into();
    }
    if let Some(why) = e.strip_prefix("destination is read-only") {
        let why = why.trim_start_matches([':', ' ']);
        return if why.is_empty() { "The session it hands off to can't take messages.".into() } else { format!("The session it hands off to can't take messages: {why}") };
    }
    if e == "target is active and queuing is disabled" {
        return "The session was working, and messages to it aren't set to wait.".into();
    }
    let mut c = e.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn confirms(e: &Entry) -> bool {
    some(&e.evidence) == Some("delivered") && some(&e.message).is_none() && some(&e.error).is_none() && e.queue_id.is_none()
}

pub fn outcomes(history: &[Entry]) -> Vec<Outcome> {
    let mut confirmed: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut queued: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let mut out = Vec::new();
    for e in history {
        let Some(evidence) = some(&e.evidence) else { continue };
        let session = e.session_id.clone().unwrap_or_default();
        if confirms(e) {
            confirmed.insert(session);
            continue;
        }
        if let Some(q) = e.queue_id {
            if !queued.insert(q) {
                continue;
            }
        }
        let message = some(&e.message);
        let error = some(&e.error);
        let action = message.and_then(|m| act(&e.kind, some(&e.operation), m));
        if action == Some(Act::Status) {
            continue;
        }
        let mut evidence = evidence;
        if evidence == "delivered" {
            confirmed.remove(&session);
        } else if matches!(evidence, "transport_accepted" | "submitted") && error.is_none() && confirmed.remove(&session) {
            evidence = "delivered";
        }
        let title = match action {
            Some(a) => act_label(a, evidence),
            None => match label(evidence) {
                Some(l) => l,
                None => continue,
            },
        };
        let text = match action {
            Some(Act::Goal) => message.and_then(|m| m.strip_prefix("goal ")).map(str::to_string),
            Some(_) => None,
            None => message.map(str::to_string),
        };
        let target = crate::search::one_line(some(&e.target).unwrap_or("Agenthail"));
        let route = match e.source() {
            Some(from) if from != target => crate::search::one_line(&format!("{from} → {target}")),
            _ => target.clone(),
        };
        out.push(Outcome {
            id: e.id,
            label: title.to_string(),
            target,
            route,
            detail: error.map(problem).or(text),
            is_error: error.is_some(),
            tone: tone(evidence),
            created_at: e.created_at.clone(),
        });
    }
    out
}

pub fn recent(history: &[Entry]) -> Vec<Outcome> {
    let mut all = outcomes(history);
    all.truncate(OUTCOMES);
    all
}

impl Client {
    pub fn session_history(&self, session: &str) -> Result<Vec<Entry>, String> {
        self.history_at(&format!("/api/v1/history?sessionId={}&limit={SESSION_HISTORY}", enc(session)))
    }

    pub fn recent_history(&self) -> Result<Vec<Entry>, String> {
        self.history_at(&format!("/api/v1/history?limit={RECENT_HISTORY}"))
    }

    fn history_at(&self, path: &str) -> Result<Vec<Entry>, String> {
        let page = self.get_reply(path).map_err(|(code, body)| failure("delivery history", code, &body))?;
        crate::reply::member(&page, "items").map_err(|e| format!("Agenthail sent delivery history this app can't read: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{daemon, replies};
    use serde_json::json;

    fn entry(v: serde_json::Value) -> Entry {
        crate::reply::parse(v).unwrap()
    }

    #[test]
    fn outcomes_keep_deliveries_and_name_them_in_plain_words() {
        let history = vec![
            entry(json!({"id": 1, "kind": "sent", "evidence": "delivered", "target": "@b", "source": "@a", "message": "ship it", "createdAt": "t1"})),
            entry(json!({"id": 2, "kind": "mcp", "message": "agenthail_send", "result": "ok"})),
            entry(json!({"id": 3, "kind": "failed", "evidence": "failed", "error": "target is active and queuing is disabled", "message": "x"})),
            entry(json!({"id": 4, "kind": "relay_fire", "evidence": "odd", "target": ""})),
            entry(json!({"id": 5, "kind": "sent", "evidence": "unknown", "result": "ok", "target": "claude/Fix the\nimporter", "message": "hi"})),
        ];
        let got = outcomes(&history);
        assert_eq!(got.iter().map(|o| o.id).collect::<Vec<_>>(), vec![1, 3, 5]);
        assert_eq!((got[0].label.as_str(), got[0].route.as_str(), got[0].detail.as_deref(), got[0].tone), ("Delivered", "@a → @b", Some("ship it"), Tone::Done));
        assert_eq!((got[1].label.as_str(), got[1].detail.as_deref(), got[1].is_error, got[1].tone), ("Not delivered", Some("The session was working, and messages to it aren't set to wait."), true, Tone::Problem));
        assert_eq!((got[2].label.as_str(), got[2].tone, got[2].is_error, got[2].target.as_str()), ("Never confirmed", Tone::Problem, false, "claude/Fix the importer"));
        let many: Vec<Entry> = (0..20).map(|id| entry(json!({"id": id, "evidence": "queued", "message": "m"}))).collect();
        assert_eq!(recent(&many).len(), OUTCOMES);
    }

    #[test]
    fn a_steer_shows_once_with_no_tool_or_control_names() {
        let history = vec![
            entry(json!({"id": 9, "kind": "mcp", "sessionId": "s", "target": "@b", "source": "@a", "message": "agenthail_send ", "result": "ok"})),
            entry(json!({"id": 8, "kind": "control-accepted", "sessionId": "s", "target": "@b", "source": "@a", "message": "busy steer", "evidence": "delivered"})),
            entry(json!({"id": 7, "kind": "transport-accepted", "sessionId": "s", "target": "@b", "message": "steer", "evidence": "transport_accepted"})),
            entry(json!({"id": 6, "kind": "control-failed", "sessionId": "s", "message": "compact", "evidence": "failed", "error": "nope"})),
            entry(json!({"id": 5, "kind": "delivered", "sessionId": "s", "message": "goal ship the importer", "evidence": "delivered"})),
            entry(json!({"id": 4, "kind": "reply", "sessionId": "s", "message": "status", "evidence": "reply_observed"})),
        ];
        let got: Vec<(i64, String, Option<String>)> = outcomes(&history).into_iter().map(|o| (o.id, o.label, o.detail)).collect();
        assert_eq!(got, vec![
            (8, "Added to its running turn".into(), None),
            (7, "Sent into its running turn".into(), None),
            (6, "Not compacted".into(), Some("Nope".into())),
            (5, "Goal set".into(), Some("ship the importer".into())),
        ]);
    }

    #[test]
    fn a_completion_confirms_the_send_before_it_and_a_queued_message_shows_once() {
        let history = vec![
            entry(json!({"id": 6, "kind": "delivered", "sessionId": "s", "target": "@b", "result": "provider completion correlated to delivery intent", "evidence": "delivered"})),
            entry(json!({"id": 5, "kind": "transport-accepted", "sessionId": "s", "target": "@b", "message": "review this", "evidence": "transport_accepted"})),
            entry(json!({"id": 4, "kind": "transport-accepted", "sessionId": "s", "target": "@b", "message": "older", "evidence": "transport_accepted"})),
            entry(json!({"id": 3, "kind": "delivered", "sessionId": "q", "queueId": 7, "operation": "message", "message": "note", "evidence": "delivered"})),
            entry(json!({"id": 2, "kind": "queued", "sessionId": "q", "queueId": 7, "operation": "message", "message": "note", "evidence": "queued"})),
        ];
        let got: Vec<(i64, String, Tone)> = outcomes(&history).into_iter().map(|o| (o.id, o.label, o.tone)).collect();
        assert_eq!(got, vec![(5, "Delivered".into(), Tone::Done), (4, "Sent".into(), Tone::Pending), (3, "Delivered".into(), Tone::Done)]);
    }

    #[test]
    fn relay_errors_read_as_what_to_do() {
        assert!(problem("relay transcript changed before its saved cursor; restore the transcript or recreate the relay").starts_with("The conversation it watches was rewritten"));
        assert_eq!(problem("destination is read-only: archived"), "The session it hands off to can't take messages: archived");
        assert_eq!(problem("queue storage failed: disk"), "Queue storage failed: disk");
    }

    #[test]
    fn a_sessions_history_is_read_by_session_and_the_recent_one_unfiltered() {
        let (client, seen) = daemon(replies(&[
            (200, r#"{"items":[{"id":9,"kind":"send","sessionId":"s 1","evidence":"queued"}],"hasMore":false}"#),
            (200, r#"{"items":[]}"#),
            (400, r#"{"error":{"code":"invalid_request","message":"a session's history takes only a limit"}}"#),
        ]));
        let got = client.session_history("s 1").unwrap();
        assert_eq!((got[0].id, got[0].evidence.as_deref()), (9, Some("queued")));
        assert_eq!(seen.recv().unwrap().0, "/api/v1/history?sessionId=s+1&limit=50");
        assert!(client.recent_history().unwrap().is_empty());
        assert_eq!(seen.recv().unwrap().0, "/api/v1/history?limit=50");
        assert_eq!(client.session_history("s").unwrap_err(), "a session's history takes only a limit");
    }

    #[test]
    fn a_null_history_is_empty_and_a_missing_one_is_unreadable() {
        let (client, _seen) = daemon(replies(&[(200, r#"{"items":null}"#), (200, r#"{"items":[{"id":1,"kind":"send","evidence":null,"target":null}]}"#), (200, r#"{}"#)]));
        assert!(client.recent_history().unwrap().is_empty());
        assert_eq!(client.recent_history().unwrap()[0].id, 1);
        assert!(client.recent_history().is_err());
    }
}
