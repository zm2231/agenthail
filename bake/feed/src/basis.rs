use serde::{Deserialize, Serialize};

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestAsk {
    #[serde(default)]
    pub decision: Option<Basis>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub struct ViewPin {
    pub session_id: String,
    pub name: String,
    pub version: u64,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BasisView {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub live: bool,
}

impl BasisView {
    pub fn pin(&self) -> ViewPin {
        ViewPin { session_id: self.session_id.clone(), name: self.name.clone(), version: self.version }
    }

    pub fn shown_title(&self) -> &str {
        if self.title.trim().is_empty() { &self.name } else { &self.title }
    }
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BasisOption {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub does: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub view: Option<ViewPin>,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub resolved: bool,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub changed: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Assumption {
    #[serde(default)]
    pub claim: String,
    #[serde(default)]
    pub check: String,
    #[serde(default)]
    pub kill: bool,
    #[serde(default)]
    pub status: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Work {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub sections: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub assumptions: Vec<Assumption>,
    #[serde(default)]
    pub scope_missing: Vec<String>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    #[serde(default)]
    pub reading: String,
    #[serde(default)]
    pub predicts: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Example {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub expected: String,
    #[serde(default)]
    pub readings: Vec<Reading>,
    #[serde(default)]
    pub proposed: bool,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Words {
    #[serde(default)]
    pub text: String,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Intent {
    #[serde(default)]
    pub words: Vec<Words>,
    #[serde(default)]
    pub clauses: Vec<String>,
    #[serde(default)]
    pub preserves: Vec<String>,
    #[serde(default)]
    pub examples: Vec<Example>,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Basis {
    #[serde(default)]
    pub ledger_key: String,
    #[serde(default)]
    pub question_id: String,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub decides: String,
    #[serde(default)]
    pub decider: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub recommendation: String,
    #[serde(default)]
    pub options: Vec<BasisOption>,
    #[serde(default)]
    pub views: Vec<BasisView>,
    #[serde(default)]
    pub comments: Vec<Note>,
    #[serde(default)]
    pub revisions: Vec<Revision>,
    #[serde(default)]
    pub asker: String,
    #[serde(default)]
    pub work: Option<Work>,
    #[serde(default)]
    pub intent: Option<Intent>,
}

pub const SECTIONS: [(&str, &str); 13] = [
    ("problem", "The problem"),
    ("current-behavior", "How it works now"),
    ("before-after", "Before and after"),
    ("method", "Method"),
    ("dataset", "Dataset"),
    ("pilot", "Pilot"),
    ("cost", "Cost"),
    ("alternatives", "Alternatives"),
    ("prior-art", "Prior art"),
    ("authority", "Authority"),
    ("preserve", "What must not change"),
    ("examples", "Examples"),
    ("splitting-example", "Where two readings disagree"),
];

impl Basis {
    pub fn kind_label(&self) -> &str {
        match self.decides.as_str() {
            "spending" => "Spending",
            "user-facing" => "Changes how you use it",
            "feature" => "New feature",
            "intent" => "What you meant",
            "routine" => "Routine",
            other => other,
        }
    }

    pub fn open_comments(&self) -> usize {
        self.comments.iter().filter(|c| !c.resolved).count()
    }

    pub fn sections(&self) -> Vec<(String, String)> {
        let Some(work) = &self.work else { return Vec::new() };
        let mut out: Vec<(String, String)> = SECTIONS.iter().filter_map(|(key, title)| work.sections.get(*key).map(|body| (title.to_string(), body.clone()))).collect();
        out.extend(work.sections.iter().filter(|(key, _)| !SECTIONS.iter().any(|(known, _)| known == key)).map(|(key, body)| (key.replace('-', " "), body.clone())));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_reads_with_its_basis_and_sections_in_order() {
        let basis: Basis = serde_json::from_str(r#"{"revision":2,"current":true,"decides":"spending","text":"Run it?","options":[{"label":"Run","does":"$40"}],"views":[{"sessionId":"s","name":"method","version":3,"title":""}],"comments":[{"id":"n1","revision":1,"text":"why","resolved":true},{"id":"n2","revision":2,"text":"cost?"}],"work":{"id":"W1","type":"model-run","sections":{"cost":"$40","method":"read then extract","zeta":"z"}},"intent":{"words":[{"text":"run it all"}]}}"#).unwrap();
        assert_eq!(basis.kind_label(), "Spending");
        assert_eq!(basis.open_comments(), 1);
        assert_eq!(basis.views[0].shown_title(), "method");
        let titles: Vec<String> = basis.sections().into_iter().map(|(t, _)| t).collect();
        assert_eq!(titles, ["Method", "Cost", "zeta"]);
    }

    #[test]
    fn an_open_comment_holds_back_the_recommended_answer() {
        let held = r#"{"key":"ask:ask-d","group":"waiting","sessionId":"s","kind":"ask","answerable":true,"requests":[{"id":"ask-d","kind":"ask","questions":[{"question":"Run it?","options":[{"id":"1","label":"Run"}],"suggested":0}],"ask":{"decision":{"revision":1,"comments":[{"id":"n1","text":"cost?"}]}}}]}"#;
        let d: crate::decisions::Decision = serde_json::from_str(held).unwrap();
        assert_eq!(d.recommended(), None);
        let clear = held.replace(r#"[{"id":"n1","text":"cost?"}]"#, "[]");
        let d: crate::decisions::Decision = serde_json::from_str(&clear).unwrap();
        assert_eq!(d.recommended(), Some(("ask-d".to_string(), vec!["1".to_string()])));
    }
}
