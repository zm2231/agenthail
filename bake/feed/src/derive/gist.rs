use crate::catalog::Session;

use super::needs::headline;
use super::text::{first_sentence, preview};
use super::world::World;

impl World {
    pub fn gist(&self, s: &Session) -> String {
        if let Some((h, _)) = headline(s) {
            return preview(&h);
        }
        if let Some(w) = s.held_work.first() {
            return preview(&w.text);
        }
        if let Some(m) = self.transcripts.get(&s.id).and_then(|t| t.iter().rev().find(|i| i.kind == "message" && i.role_is("assistant"))) {
            return first_sentence(&preview(&m.text), 140);
        }
        s.display.label.clone()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::World;

    fn world(extra: serde_json::Value) -> World {
        let mut s = json!({"id": "s", "name": "s", "lastActive": "2026-11-24T12:00:00Z", "project": {"id": "p", "name": "P"}, "display": {"kind": "idle", "label": "Ready"}, "status": "idle"});
        s.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let said = json!({"id": "a", "kind": "message", "role": "assistant", "text": "Here is how a paste reaches the box:\n\n```mermaid\ngraph LR\n  A-->B\n```\n\nIt lands in the queue.", "timestamp": "2026-11-24T11:00:00Z"});
        World::from_json(&json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": [{"id": "p", "displayName": "P"}], "sessions": [s], "transcripts": {"s": [said]}}).to_string()).unwrap()
    }

    #[test]
    fn a_reply_with_blank_lines_and_a_code_fence_reads_as_one_line() {
        let w = world(json!({}));
        assert_eq!(w.gist(w.session("s").unwrap()), "Here is how a paste reaches the box: It lands in the queue");
    }

    #[test]
    fn a_multi_line_headline_reads_as_one_line() {
        let w = world(json!({"endTurn": {"headline": "Merged\n\nand released", "endedAt": "2026-11-24T11:30:00Z"}}));
        assert_eq!(w.gist(w.session("s").unwrap()), "Merged and released");
    }
}
