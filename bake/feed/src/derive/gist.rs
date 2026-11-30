use crate::catalog::Session;

use super::needs::headline;
use super::text::{first_sentence, preview};
use super::world::World;

impl World {
    pub fn gist(&self, s: &Session) -> String {
        let some = |t: String| Some(t).filter(|t| !t.is_empty());
        headline(s)
            .and_then(|(h, _)| some(preview(&h)))
            .or_else(|| s.held_work.first().and_then(|w| some(preview(&w.text))))
            .or_else(|| self.said(s).and_then(|t| some(first_sentence(&preview(t), 140))))
            .unwrap_or_else(|| s.display.label.clone())
    }

    pub fn said(&self, s: &Session) -> Option<&str> {
        self.transcripts.get(&s.id).and_then(|t| t.iter().rev().find(|i| i.kind == "message" && i.role_is("assistant"))).map(|m| m.text.as_str())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::World;

    const SAID: &str = "Here is how a paste reaches the box:\n\n```mermaid\ngraph LR\n  A-->B\n```\n\nIt lands in the queue.";

    fn world(extra: serde_json::Value, text: &str) -> World {
        let mut s = json!({"id": "s", "name": "s", "lastActive": "2026-11-24T12:00:00Z", "project": {"id": "p", "name": "P"}, "display": {"kind": "idle", "label": "Ready"}, "status": "idle"});
        s.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let said = json!({"id": "a", "kind": "message", "role": "assistant", "text": text, "timestamp": "2026-11-24T11:00:00Z"});
        World::from_json(&json!({"updatedAt": "2026-11-24T12:00:00Z", "projects": [{"id": "p", "displayName": "P"}], "sessions": [s], "transcripts": {"s": [said]}}).to_string()).unwrap()
    }

    #[test]
    fn a_reply_with_blank_lines_and_a_code_fence_reads_as_one_line() {
        let w = world(json!({}), SAID);
        assert_eq!(w.gist(w.session("s").unwrap()), "Here is how a paste reaches the box: It lands in the queue");
    }

    #[test]
    fn punctuation_over_code_or_a_table_gives_the_words() {
        let w = world(json!({}), ".\n\n```sh\ncargo test\n```");
        assert_eq!(w.gist(w.session("s").unwrap()), "cargo test");
        let w = world(json!({}), ".\n\n| sync | done |");
        assert_eq!(w.gist(w.session("s").unwrap()), "| sync | done |");
    }

    #[test]
    fn a_blank_reply_falls_back_to_the_status() {
        let w = world(json!({}), "\n\n");
        assert_eq!(w.gist(w.session("s").unwrap()), "Ready");
    }

    #[test]
    fn search_still_finds_words_after_the_first_sentence() {
        let w = world(json!({}), "Done.\n\nMigration verified");
        let x = w.session("s").unwrap();
        assert_eq!(w.gist(x), "Done");
        assert!(w.matches_query(x, "migration"));
        let w = world(json!({}), "Result:\n\n| migration | passed |\n\n```sh\ncargo   build\n```");
        let x = w.session("s").unwrap();
        assert!(w.matches_query(x, "migration"));
        assert!(w.matches_query(x, "cargo build"));
        let w = world(json!({"endTurn": {"headline": "Result:\n| migration | passed |\n```\ncargo  build\n```", "endedAt": "2026-11-24T11:30:00Z"}, "heldWork": [{"text": "Ship:\n```\nrelease notes\n```"}]}), "Done");
        let x = w.session("s").unwrap();
        assert_eq!(w.gist(x), "Result:");
        assert!(w.matches_query(x, "migration") && w.matches_query(x, "cargo build") && w.matches_query(x, "release notes"));
    }

    #[test]
    fn a_blank_headline_gives_way_to_the_reply() {
        let w = world(json!({"endTurn": {"headline": " \n ", "endedAt": "2026-11-24T11:30:00Z"}}), SAID);
        assert_eq!(w.gist(w.session("s").unwrap()), "Here is how a paste reaches the box: It lands in the queue");
    }

    #[test]
    fn voice_activity_skips_a_blank_newer_headline_for_the_reply() {
        let w = world(json!({"endTurn": {"headline": " \n ", "endedAt": "2026-11-24T11:30:00Z"}}), SAID);
        assert_eq!(w.voice_activity("s", &[]).unwrap().latest.as_deref(), Some("Here is how a paste reaches the box: It lands in the queue"));
        let w = world(json!({}), ". Then it ran");
        assert_eq!(w.voice_activity("s", &[]).unwrap().latest.as_deref(), Some(". Then it ran"));
    }

    #[test]
    fn a_multi_line_name_titles_the_row_in_one_line() {
        let w = world(json!({"name": "Fix the\n\nimporter"}), SAID);
        assert_eq!(w.title(w.session("s").unwrap()), "Fix the importer");
        let w = world(json!({"name": ": Fix the importer\nnow"}), SAID);
        assert_eq!(w.title(w.session("s").unwrap()), "Fix the importer now");
        let long = "x".repeat(50);
        let w = world(json!({"name": format!("{long} and more words")}), SAID);
        assert_eq!(w.title(w.session("s").unwrap()), format!("{}…", "x".repeat(44)));
    }

    #[test]
    fn a_multi_line_headline_reads_as_one_line() {
        let w = world(json!({"endTurn": {"headline": "Merged\n\nand released", "endedAt": "2026-11-24T11:30:00Z"}}), SAID);
        assert_eq!(w.gist(w.session("s").unwrap()), "Merged and released");
    }
}
