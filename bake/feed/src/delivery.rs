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
    pub from: Option<String>,
    pub failed: bool,
    pub detail: Option<String>,
    pub problem: Option<String>,
    pub tone: Tone,
    pub created_at: String,
    pub queue_id: Option<i64>,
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

fn act(kind: &str, operation: Option<&str>, message: &str) -> Option<Act> {
    match operation {
        Some("compact") => return Some(Act::Compact),
        Some("goal") => return Some(if matches!(message.trim(), "/goal clear" | "goal clear") { Act::GoalClear } else { Act::Goal }),
        Some("steer") => return Some(Act::Steer),
        Some("interrupt") => return Some(Act::Interrupt),
        Some("model") => return Some(Act::Model),
        Some("status") => return Some(Act::Status),
        Some(_) => return None,
        None => {}
    }
    let named = || match message {
        "steer" | "busy steer" => Some(Act::Steer),
        "compact" => Some(Act::Compact),
        "interrupt" => Some(Act::Interrupt),
        "model" => Some(Act::Model),
        "status" => Some(Act::Status),
        "goal clear" => Some(Act::GoalClear),
        m if m.starts_with("goal ") => Some(Act::Goal),
        _ => None,
    };
    match kind {
        "control-accepted" | "control-failed" | "reply" => named(),
        "delivered" => named().filter(|a| matches!(a, Act::Compact | Act::Goal | Act::GoalClear)),
        _ => None,
    }
}

fn goal_text(message: &str) -> Option<String> {
    let m = message.trim();
    m.strip_prefix("/goal ").or_else(|| m.strip_prefix("goal ")).map(str::trim).filter(|g| !g.is_empty()).map(str::to_string)
}

fn act_label(a: Act, evidence: &str) -> &'static str {
    if evidence == "canceled" {
        return match a {
            Act::Steer => "Steer canceled",
            Act::Compact => "Compaction canceled",
            Act::Interrupt => "Stop canceled",
            Act::Model => "Model change canceled",
            Act::Goal | Act::GoalClear => "Goal change canceled",
            Act::Status => "",
        };
    }
    if evidence == "unknown" {
        return match a {
            Act::Steer => "Steer not confirmed",
            Act::Compact => "Compaction not confirmed",
            Act::Interrupt => "Stop not confirmed",
            Act::Model => "Model change not confirmed",
            Act::Goal | Act::GoalClear => "Goal change not confirmed",
            Act::Status => "",
        };
    }
    let failed = evidence == "failed";
    let waiting = matches!(evidence, "queued" | "held");
    let sent = matches!(evidence, "transport_accepted" | "submitted");
    match (a, failed, waiting || sent) {
        (Act::Steer, true, _) => "Not added to its running turn",
        (Act::Steer, ..) if evidence == "reply_observed" => "Added to its running turn and answered",
        (Act::Steer, _, true) => "Sent into its running turn",
        (Act::Steer, ..) => "Added to its running turn",
        (Act::Compact, true, _) => "Not compacted",
        (Act::Compact, _, true) if waiting => "Compaction waiting",
        (Act::Compact, _, true) => "Compaction asked for",
        (Act::Compact, ..) => "Compacted",
        (Act::Interrupt, true, _) => "Not stopped",
        (Act::Interrupt, _, true) => "Stop asked for",
        (Act::Interrupt, ..) => "Stopped its turn",
        (Act::Model, true, _) => "Model not changed",
        (Act::Model, ..) => "Model changed",
        (Act::Goal, true, _) => "Goal not set",
        (Act::Goal, _, true) if waiting => "Goal waiting to be set",
        (Act::Goal, ..) => "Goal set",
        (Act::GoalClear, true, _) => "Goal not cleared",
        (Act::GoalClear, _, true) if waiting => "Goal waiting to be cleared",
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

fn known(error: &str) -> Option<&'static str> {
    let e = error.trim();
    Some(match e {
        _ if stops_relay(e) => "The conversation it watches was rewritten, so this version of Agenthail can't tell which replies are new and won't hand them off. A newer Agenthail starts handing off its new replies again.",
        _ if e.starts_with("destination is read-only") => "The chat it hands off to is read-only, so it can't take messages.",
        _ if e.starts_with("waiting for background work") => "Waiting for the chat's background work to finish.",
        _ if e.contains("does not support replayable completions") => "This chat's replies can't be handed off.",
        _ if e.contains("does not support goal-completed handoffs") => "This chat has no goals, so it can't hand off when one completes.",
        _ if e.starts_with("goal state unavailable") => "Agenthail couldn't read the chat's goal. It tries again on its own.",
        _ if e.starts_with("waiting for") && e.contains("goal") => "Waiting for the chat's goal to complete.",
        _ if e.starts_with("the goal is ") && e.ends_with("waiting for it to resume") => "The chat's goal is paused; waiting for it to resume.",
        _ if e.starts_with("no adapter") => "Agenthail can't reach this chat.",
        "target is active and queuing is disabled" => "The chat was working, and messages to it aren't set to wait.",
        _ => return None,
    })
}

pub fn stops_relay(error: &str) -> bool {
    error.contains("before its saved cursor")
}

pub fn who(name: &str) -> String {
    let n = name.trim();
    match n {
        "agenthail-person" => return "You".into(),
        "agenthail-cli" => return "The command line".into(),
        "agenthail" => return "Agenthail".into(),
        _ => {}
    }
    let hex = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, '-' | '…'));
    let id_like = n.starts_with("session_") || n.starts_with("cse_") || n.contains("::") || (n.len() >= 8 && hex(n) && (n.contains('-') || n.ends_with('…')));
    if id_like {
        return "A chat".into();
    }
    let named = match n.split_once('/') {
        Some((surface, rest)) if !surface.is_empty() && surface.chars().all(|c| c.is_ascii_lowercase()) && !rest.trim().is_empty() => rest,
        _ => n,
    };
    crate::search::one_line(named)
}

pub fn told(error: &str) -> Option<String> {
    known(error).map(str::to_string)
}

pub fn shown(message: &str) -> &str {
    let m = message.trim_start();
    match m.strip_prefix("[agenthail relay ").and_then(|rest| rest.split_once("] ")) {
        Some((tags, body)) if !tags.contains('\n') => body,
        _ => message,
    }
}

pub fn relay_words(message: &str) -> Option<String> {
    let rest = message.strip_prefix("[agenthail relay hops=")?;
    let (tags, body) = rest.split_once("] ")?;
    if tags.contains('\n') || !tags.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let words: Vec<&str> = tags.splitn(5, ' ').collect();
    let stopped = words.len() == 5 && words[1].starts_with("id=") && words[2].starts_with("turn=") && words[3] == "goal=stopped" && words[4].starts_with("source=");
    let age = body.strip_prefix("(sent ").and_then(|rest| rest.split_once(" ago) ")).filter(|(when, _)| !when.contains(['\n', ')'])).map_or(0, |(when, _)| "(sent ".len() + when.len() + " ago) ".len());
    let (age, body) = body.split_at(age);
    let body = if stopped { body.split_once('\n').map_or("", |(_, rest)| rest) } else { body };
    Some(format!("{age}{}", body.trim()))
}

pub fn waiting_words(operation: &str, message: &str) -> Option<String> {
    match operation {
        "compact" => Some("Compact the conversation".into()),
        "goal" => Some(match goal_text(message) {
            Some(goal) if goal != "clear" => format!("Set the goal: {goal}"),
            _ => "Clear the goal".into(),
        }),
        _ => None,
    }
}

pub fn problem(error: &str) -> String {
    told(error).unwrap_or_else(|| "Agenthail couldn't deliver it.".into())
}

pub fn relay_problem(error: &str) -> String {
    told(error).unwrap_or_else(|| "Agenthail couldn't hand off the last reply. It tries again on its own.".into())
}

fn confirms(e: &Entry) -> bool {
    e.kind == "delivered" && some(&e.evidence) == Some("delivered") && some(&e.message).is_none() && some(&e.error).is_none() && e.queue_id.is_none()
}

pub fn outcomes(history: &[Entry]) -> Vec<Outcome> {
    let mut queued: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let mut out = Vec::new();
    for e in history {
        let Some(evidence) = some(&e.evidence) else { continue };
        if confirms(e) || e.queue_id.is_some_and(|q| !queued.insert(q)) {
            continue;
        }
        let message = some(&e.message);
        let error = some(&e.error);
        let action = message.and_then(|m| act(&e.kind, some(&e.operation), m));
        if action == Some(Act::Status) {
            continue;
        }
        let title = match action {
            Some(a) => act_label(a, evidence),
            None => match label(evidence) {
                Some(l) => l,
                None => continue,
            },
        };
        let text = match action {
            Some(Act::Goal) => message.and_then(goal_text),
            Some(Act::Steer) if some(&e.operation) == Some("steer") => some(&e.shown).or(message).map(str::to_string),
            Some(_) => None,
            None => some(&e.shown).or(message.map(shown)).map(str::to_string),
        };
        let target = who(some(&e.target).unwrap_or("Agenthail"));
        let route = match e.source().map(who) {
            Some(from) if from != target => format!("{from} → {target}"),
            _ => target.clone(),
        };
        out.push(Outcome {
            id: e.id,
            from: e.source().map(who),
            failed: evidence == "failed",
            label: title.to_string(),
            target,
            route,
            detail: text,
            problem: error.map(|e| if matches!(evidence, "unknown" | "submitted") { told(e).unwrap_or_else(|| "Agenthail couldn't confirm it arrived.".into()) } else { problem(e) }),
            tone: tone(evidence),
            created_at: e.created_at.clone(),
            queue_id: e.queue_id,
        });
    }
    out
}

impl Client {
    pub fn session_history(&self, session: &str) -> Result<Vec<Entry>, String> {
        self.history_at(&format!("/api/v1/history?sessionId={}&limit={SESSION_HISTORY}", enc(session)))
    }

    pub fn recent_history(&self) -> Result<Vec<Entry>, String> {
        self.history_at(&format!("/api/v1/history?limit={RECENT_HISTORY}"))
    }

    fn history_at(&self, path: &str) -> Result<Vec<Entry>, String> {
        let page = self.get_reply(path).map_err(|(code, body)| match code {
            0 | 401 | 403 | 404 => failure("delivery history", code, &body),
            _ => "Agenthail couldn't read the delivery history.".to_string(),
        })?;
        crate::reply::member(&page, "items").map_err(|_| "Agenthail sent delivery history this app can't read.".to_string())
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
        assert_eq!((got[1].label.as_str(), got[1].detail.as_deref(), got[1].problem.as_deref(), got[1].tone), ("Not delivered", Some("x"), Some("The chat was working, and messages to it aren't set to wait."), Tone::Problem));
        assert_eq!((got[2].label.as_str(), got[2].tone, got[2].problem.as_deref(), got[2].target.as_str()), ("Never confirmed", Tone::Problem, None, "Fix the importer"));
        let unsure = outcomes(&[entry(json!({"id": 9, "kind": "unknown", "evidence": "unknown", "message": "ship it", "error": "socket closed before the reply"}))]);
        assert_eq!((unsure[0].detail.as_deref(), unsure[0].problem.as_deref()), (Some("ship it"), Some("Agenthail couldn't confirm it arrived.")), "an uncertain send keeps its message and doesn't claim it failed");
        let submitted = outcomes(&[entry(json!({"id": 9, "kind": "submitted", "evidence": "submitted", "message": "ship it", "error": "socket closed before the reply"}))]);
        assert_eq!((submitted[0].label.as_str(), submitted[0].problem.as_deref()), ("Sent, not confirmed", Some("Agenthail couldn't confirm it arrived.")));
    }

    #[test]
    fn a_steer_shows_once_with_no_tool_or_control_names() {
        let history = vec![
            entry(json!({"id": 9, "kind": "mcp", "sessionId": "s", "target": "@b", "source": "@a", "message": "agenthail_send ", "result": "ok"})),
            entry(json!({"id": 8, "kind": "control-accepted", "sessionId": "s", "target": "@b", "source": "@a", "message": "busy steer", "evidence": "delivered"})),
            entry(json!({"id": 7, "kind": "control-failed", "sessionId": "s", "target": "@b", "message": "busy steer", "evidence": "unknown"})),
            entry(json!({"id": 6, "kind": "control-failed", "sessionId": "s", "message": "compact", "evidence": "failed", "error": "nope"})),
            entry(json!({"id": 5, "kind": "delivered", "sessionId": "s", "message": "goal ship the importer", "evidence": "delivered"})),
            entry(json!({"id": 4, "kind": "reply", "sessionId": "s", "message": "status", "evidence": "reply_observed"})),
            entry(json!({"id": 3, "kind": "unknown", "sessionId": "s", "message": "busy steer", "evidence": "unknown"})),
        ];
        let got: Vec<(i64, String, Option<String>)> = outcomes(&history).into_iter().map(|o| (o.id, o.label, o.detail)).collect();
        assert_eq!(got, vec![
            (8, "Added to its running turn".into(), None),
            (7, "Steer not confirmed".into(), None),
            (6, "Not compacted".into(), None),
            (5, "Goal set".into(), Some("ship the importer".into())),
            (3, "Never confirmed".into(), Some("busy steer".into())),
        ]);
    }

    #[test]
    fn a_past_send_shows_its_steer_text_and_whether_it_was_answered() {
        let history = vec![
            entry(json!({"id": 6, "kind": "sent", "operation": "message", "evidence": "reply_observed", "completionId": "turn-1", "message": "ship it", "target": "@b"})),
            entry(json!({"id": 5, "kind": "sent", "operation": "message", "evidence": "delivered", "message": "and the notes", "target": "@b"})),
            entry(json!({"id": 4, "kind": "control-accepted", "operation": "steer", "evidence": "reply_observed", "completionId": "turn-2", "message": "run the race tests too"})),
            entry(json!({"id": 3, "kind": "transport-accepted", "operation": "steer", "evidence": "transport_accepted", "message": "also lint"})),
            entry(json!({"id": 2, "kind": "control-accepted", "operation": "model", "evidence": "delivered", "message": "model"})),
            entry(json!({"id": 1, "kind": "delivered", "operation": "goal", "evidence": "delivered", "message": "goal clear"})),
        ];
        let got: Vec<(i64, String, Option<String>)> = outcomes(&history).into_iter().map(|o| (o.id, o.label, o.detail)).collect();
        assert_eq!(got, vec![
            (6, "Replied".into(), Some("ship it".into())),
            (5, "Delivered".into(), Some("and the notes".into())),
            (4, "Added to its running turn and answered".into(), Some("run the race tests too".into())),
            (3, "Sent into its running turn".into(), Some("also lint".into())),
            (2, "Model changed".into(), None),
            (1, "Goal cleared".into(), None),
        ]);
    }

    #[test]
    fn a_completion_alone_is_not_listed_and_a_queued_message_shows_once() {
        let history = vec![
            entry(json!({"id": 6, "kind": "delivered", "sessionId": "s", "target": "@b", "result": "provider completion correlated to delivery intent", "evidence": "delivered"})),
            entry(json!({"id": 5, "kind": "transport-accepted", "sessionId": "s", "target": "@b", "message": "review this", "evidence": "transport_accepted"})),
            entry(json!({"id": 3, "kind": "delivered", "sessionId": "q", "queueId": 7, "operation": "message", "message": "note", "evidence": "delivered"})),
            entry(json!({"id": 2, "kind": "queued", "sessionId": "q", "queueId": 7, "operation": "message", "message": "note", "evidence": "queued"})),
        ];
        let got: Vec<(i64, String, Tone)> = outcomes(&history).into_iter().map(|o| (o.id, o.label, o.tone)).collect();
        assert_eq!(got, vec![(5, "Sent".into(), Tone::Pending), (3, "Delivered".into(), Tone::Done)]);
    }

    #[test]
    fn an_attachment_only_send_stays_listed() {
        let history = vec![
            entry(json!({"id": 2, "kind": "delivered", "target": "@b", "result": "provider completion correlated to delivery intent", "evidence": "delivered"})),
            entry(json!({"id": 1, "kind": "sent", "target": "@b", "message": "", "result": "turn-1", "evidence": "delivered"})),
        ];
        let got: Vec<(i64, String, Option<String>)> = outcomes(&history).into_iter().map(|o| (o.id, o.label, o.detail)).collect();
        assert_eq!(got, vec![(1, "Delivered".into(), None)]);
    }

    #[test]
    fn a_message_that_reads_like_a_control_stays_a_message() {
        let history = vec![
            entry(json!({"id": 2, "kind": "transport-accepted", "message": "status", "evidence": "transport_accepted"})),
            entry(json!({"id": 1, "kind": "transport-accepted", "message": "compact", "evidence": "transport_accepted"})),
            entry(json!({"id": 0, "kind": "transport-accepted", "message": "busy steer", "evidence": "transport_accepted"})),
        ];
        let got: Vec<(String, Option<String>)> = outcomes(&history).into_iter().map(|o| (o.label, o.detail)).collect();
        assert_eq!(got, vec![("Sent".into(), Some("status".into())), ("Sent".into(), Some("compact".into())), ("Sent".into(), Some("busy steer".into()))]);
    }

    #[test]
    fn queued_compactions_and_goals_are_named_by_what_they_do() {
        let history = vec![
            entry(json!({"id": 9, "kind": "delivered", "queueId": 4, "operation": "goal", "message": "/goal ship the importer", "evidence": "delivered"})),
            entry(json!({"id": 8, "kind": "queued", "queueId": 4, "operation": "goal", "message": "/goal ship the importer", "evidence": "queued"})),
            entry(json!({"id": 7, "kind": "queued", "queueId": 3, "operation": "goal", "message": "/goal clear", "evidence": "queued"})),
            entry(json!({"id": 6, "kind": "queued", "queueId": 2, "operation": "compact", "message": "compact", "evidence": "queued"})),
            entry(json!({"id": 5, "kind": "sent", "operation": "message", "message": "compact", "evidence": "delivered"})),
        ];
        let got: Vec<(i64, String, Option<String>)> = outcomes(&history).into_iter().map(|o| (o.id, o.label, o.detail)).collect();
        assert_eq!(got, vec![
            (9, "Goal set".into(), Some("ship the importer".into())),
            (7, "Goal waiting to be cleared".into(), None),
            (6, "Compaction waiting".into(), None),
            (5, "Delivered".into(), Some("compact".into())),
        ]);
    }

    #[test]
    fn a_handoff_shows_the_reply_without_its_envelope_and_waiting_controls_read_in_words() {
        let history = vec![
            entry(json!({"id": 3, "kind": "transport-accepted", "message": "[agenthail relay hops=1 id=4 turn=msg_9 source=@sa] Finished the check.", "evidence": "transport_accepted"})),
            entry(json!({"id": 2, "kind": "canceled", "queueId": 5, "operation": "compact", "message": "compact", "evidence": "canceled"})),
            entry(json!({"id": 1, "kind": "canceled", "queueId": 6, "operation": "goal", "message": "/goal ship it", "evidence": "canceled"})),
        ];
        let got: Vec<(String, Option<String>)> = outcomes(&history).into_iter().map(|o| (o.label, o.detail)).collect();
        assert_eq!(got, vec![("Sent".into(), Some("Finished the check.".into())), ("Compaction canceled".into(), None), ("Goal change canceled".into(), Some("ship it".into()))]);
        assert_eq!(shown("[agenthail relay hops=1] ok"), "ok");
        assert_eq!(shown("[agenthail] note"), "[agenthail] note");
        assert_eq!(waiting_words("goal", "/goal clear").as_deref(), Some("Clear the goal"));
        assert_eq!(waiting_words("goal", "/goal ship it").as_deref(), Some("Set the goal: ship it"));
        assert_eq!(waiting_words("compact", "compact").as_deref(), Some("Compact the conversation"));
        assert_eq!(waiting_words("message", "hi"), None);
    }

    #[test]
    fn an_agenthail_notice_shows_the_words_the_daemon_wrote_for_the_person() {
        let raw = "[agenthail] @w is waiting on you: pick a name\nAnswer it: agenthail_send {\"target\":\"@w\"}";
        let history = vec![entry(json!({"id": 1, "kind": "delivered", "sourceSessionId": "agenthail", "message": raw, "shown": "@w is waiting on you: pick a name", "evidence": "delivered"}))];
        let got: Vec<Option<String>> = outcomes(&history).into_iter().map(|o| o.detail).collect();
        assert_eq!(got, vec![Some("@w is waiting on you: pick a name".into())]);
    }

    #[test]
    fn a_steered_notice_shows_its_news_and_a_steered_message_shows_whole() {
        let raw = "[agenthail] @w is waiting on you: pick a name\nAnswer it: agenthail_send {\"target\":\"@w\"}";
        let history = vec![
            entry(json!({"id": 2, "kind": "transport-accepted", "operation": "steer", "sourceSessionId": "agenthail", "message": raw, "shown": "@w is waiting on you: pick a name", "evidence": "transport_accepted"})),
            entry(json!({"id": 1, "kind": "transport-accepted", "operation": "steer", "message": "also lint\nand the race tests", "evidence": "transport_accepted"})),
        ];
        let got: Vec<Option<String>> = outcomes(&history).into_iter().map(|o| o.detail).collect();
        assert_eq!(got, vec![Some("@w is waiting on you: pick a name".into()), Some("also lint\nand the race tests".into())]);
    }

    #[test]
    fn unnamed_sessions_read_as_a_session_never_their_id() {
        assert_eq!(who("he9e165a4c12a::24b29010-cd03-41ea-95cb-…"), "A chat");
        assert_eq!(who("ffca76e5-12fd-4436-b1f2-da8c5cba9dd6"), "A chat");
        assert_eq!(who("@sb"), "@sb");
        assert_eq!(who("session_01ab23cd"), "A chat");
        assert_eq!(who("cse_9f8e7d6c5b4a3…"), "A chat");
        assert_eq!(who("01a23344-997d-7a51-a084-1…"), "A chat");
        assert_eq!(who("Reviewer2"), "Reviewer2");
        assert_eq!(who("build-2024"), "build-2024");
        assert_eq!(who("claude/Fix the importer"), "Fix the importer");
        assert_eq!(who("cli/Agenthail CLI"), "Agenthail CLI");
        assert_eq!(who("agenthail-person"), "You");
        assert_eq!(who("Agenthail"), "Agenthail");
        let got = outcomes(&[entry(json!({"id": 1, "kind": "sent", "evidence": "delivered", "message": "hi", "source": "agenthail-cli", "target": "01a23344-997d-7a51-a084-11a9f4e4761d"}))]);
        assert_eq!(got[0].route, "The command line → A chat");
    }

    #[test]
    fn errors_read_as_what_happened_and_internal_ones_stay_out() {
        assert!(relay_problem("read its completions for its relays: relay transcript changed before its saved cursor; restore the transcript or recreate the relay").starts_with("The conversation it watches was rewritten"));
        assert_eq!(relay_problem("destination is read-only: run agenthail launch codex"), "The chat it hands off to is read-only, so it can't take messages.");
        assert_eq!(relay_problem("the goal is paused; waiting for it to resume"), "The chat's goal is paused; waiting for it to resume.");
        assert_eq!(relay_problem("waiting for the goal's final turn to finish"), "Waiting for the chat's goal to complete.");
        assert_eq!(relay_problem("sql: database is locked"), "Agenthail couldn't hand off the last reply. It tries again on its own.");
        assert_eq!(problem("queue storage failed: disk"), "Agenthail couldn't deliver it.");
        assert_eq!(problem("Claude did not run /goal ship: exit 1"), "Agenthail couldn't deliver it.");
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
        assert_eq!(client.session_history("s").unwrap_err(), "Agenthail couldn't read the delivery history.");
    }

    #[test]
    fn a_null_history_is_empty_and_a_missing_one_is_unreadable() {
        let (client, _seen) = daemon(replies(&[(200, r#"{"items":null}"#), (200, r#"{"items":[{"id":1,"kind":"send","evidence":null,"target":null}]}"#), (200, r#"{}"#)]));
        assert!(client.recent_history().unwrap().is_empty());
        assert_eq!(client.recent_history().unwrap()[0].id, 1);
        assert!(client.recent_history().is_err());
    }
}
