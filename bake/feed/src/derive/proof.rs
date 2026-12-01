use serde::{Deserialize, Serialize};

use super::world::Work;

#[derive(Deserialize, Serialize, Clone, Default, Debug, PartialEq)]
pub struct Step {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub expected: String,
    #[serde(default)]
    pub observed: String,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    NotRun,
    Stale,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Passed => "Passed",
            Outcome::Failed => "Failed",
            Outcome::NotRun => "Not run",
            Outcome::Stale => "Stale",
        }
    }
}

impl Step {
    pub fn outcome(&self) -> Outcome {
        match self.outcome.as_str() {
            _ if self.stale => Outcome::Stale,
            "pass" => Outcome::Passed,
            "fail" => Outcome::Failed,
            _ => Outcome::NotRun,
        }
    }

    pub fn gap(&self) -> Option<String> {
        let title = super::text::plain(&self.title);
        match self.outcome() {
            Outcome::Passed => None,
            Outcome::Failed => Some(format!("Failed: {title}")),
            Outcome::NotRun => Some(format!("Not run yet: {title}")),
            Outcome::Stale => Some(format!("Recorded before it was sent back or changed hands, not checked since: {title}")),
        }
    }
}

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct ProofCounts {
    #[serde(default)]
    pub pass: usize,
    #[serde(default)]
    pub fail: usize,
    #[serde(default)]
    pub pending: usize,
}

impl ProofCounts {
    pub fn of(steps: &[Step]) -> ProofCounts {
        let mut c = ProofCounts::default();
        for s in steps {
            match s.outcome() {
                Outcome::Passed => c.pass += 1,
                Outcome::Failed => c.fail += 1,
                Outcome::NotRun => c.pending += 1,
                Outcome::Stale => {}
            }
        }
        c
    }

    pub fn total(&self) -> usize {
        self.pass + self.fail + self.pending
    }

    pub fn line(&self) -> Option<String> {
        let parts: Vec<String> = [(self.pass, "passed"), (self.fail, "failed"), (self.pending, "not run")].iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}")).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

pub fn checks_line(w: &Work) -> String {
    let c = ProofCounts::of(&w.proof);
    match (c.total(), w.proof.is_empty()) {
        (0, true) => "No checks are recorded.".into(),
        (0, false) => "No checks are recorded since it was sent back or changed hands.".into(),
        (n, _) => format!("{} of {n} checks passed.", c.pass),
    }
}

pub fn shown(w: &Work) -> Vec<&Step> {
    let (current, stale): (Vec<&Step>, Vec<&Step>) = w.proof.iter().partition(|s| !s.stale);
    current.into_iter().chain(stale).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(json: &str) -> Work {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn counts_match_the_ledger_and_leave_stale_steps_out() {
        let w = work(
            r#"{"id":"p-W1","state":"in_review","proof":[
                {"id":"p1","title":"Writes rows","expected":"12 rows","observed":"12 rows","outcome":"pass","revision":"aaa111","stale":true},
                {"id":"p2","title":"Writes rows again","expected":"12 rows","observed":"12 rows","outcome":"pass","revision":"bbb222"},
                {"id":"p3","title":"A failed write says why","expected":"No room","observed":"Nothing","outcome":"fail"},
                {"id":"p4","title":"Filtered view","expected":"Only filtered rows","outcome":"pending"}]}"#,
        );
        let c = ProofCounts::of(&w.proof);
        assert_eq!((c.pass, c.fail, c.pending, c.total()), (1, 1, 1, 3));
        assert_eq!(c.line().as_deref(), Some("1 passed · 1 failed · 1 not run"));
        assert_eq!(shown(&w).iter().map(|s| (s.id.as_str(), s.outcome())).collect::<Vec<_>>(), vec![("p2", Outcome::Passed), ("p3", Outcome::Failed), ("p4", Outcome::NotRun), ("p1", Outcome::Stale)]);
        assert_eq!(shown(&w).iter().filter_map(|s| s.gap()).collect::<Vec<_>>(), ["Failed: A failed write says why", "Not run yet: Filtered view", "Recorded before it was sent back or changed hands, not checked since: Writes rows"]);
        assert_eq!(checks_line(&w), "1 of 3 checks passed.");
    }

    #[test]
    fn steps_from_an_earlier_round_are_not_counted_and_say_only_when_they_were_recorded() {
        let w = work(
            r#"{"id":"p-W5","proof":[
                {"id":"p1","title":"Writes rows","expected":"12 rows","observed":"12 rows","outcome":"pass","stale":true},
                {"id":"p2","title":"Filtered view","expected":"Only filtered rows","outcome":"pending","stale":true}]}"#,
        );
        assert_eq!((ProofCounts::of(&w.proof).line(), checks_line(&w)), (None, "No checks are recorded since it was sent back or changed hands.".to_string()));
        assert_eq!(shown(&w).iter().filter_map(|s| s.gap()).collect::<Vec<_>>(), ["Recorded before it was sent back or changed hands, not checked since: Writes rows", "Recorded before it was sent back or changed hands, not checked since: Filtered view"]);
    }

    #[test]
    fn a_daemon_count_and_the_items_own_steps_read_the_same() {
        let listed: ProofCounts = serde_json::from_str(r#"{"pass":1,"fail":0,"pending":0}"#).unwrap();
        let w = work(r#"{"id":"p-W2","proof":[{"id":"p1","title":"About shows the build","expected":"Build 42","observed":"Build 42","outcome":"pass","revision":"ccc333"}]}"#);
        assert_eq!(ProofCounts::of(&w.proof), listed);
        assert_eq!(listed.line().as_deref(), Some("1 passed"));
    }

    #[test]
    fn an_item_with_no_steps_has_no_line() {
        let w = work(r#"{"id":"p-W3","timeline":[{"at":"2026-11-29T10:00:00Z","kind":"log","logType":"result","text":"All tests passed, exit 0"}]}"#);
        assert_eq!((ProofCounts::of(&w.proof).total(), ProofCounts::of(&w.proof).line(), checks_line(&w)), (0, None, "No checks are recorded.".to_string()));
    }
}
