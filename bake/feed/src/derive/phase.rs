use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Deserializer};

use super::world::{Work, World};

pub const PHASES: [&str; 6] = ["Scope", "Build", "Review", "Verify", "Check", "Ship"];
const KEYS: [&str; 6] = ["scope", "build", "review", "verify", "check", "ship"];
pub const CHECK: usize = 4;
pub const SHIP: usize = 5;

const MOST: usize = 12;

#[derive(Clone, Debug, PartialEq)]
struct One {
    id: String,
    label: String,
    phase: usize,
    /// The ledger label an item needs to be on it.
    tag: Option<String>,
}

/// The steps a project's work goes through: a list of its own, or the six phases by the project's names for them. None is
/// the six by their own names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Steps(Option<Arc<Vec<One>>>);

impl Steps {
    fn of(steps: Vec<One>) -> Steps {
        let plain = steps.len() == PHASES.len() && steps.iter().enumerate().all(|(i, x)| x.phase == i && x.label == PHASES[i] && x.tag.is_none());
        if plain { Steps(None) } else { Steps(Some(Arc::new(steps))) }
    }

    /// None if it isn't a list of steps that can be gone by.
    fn from_list(list: &serde_json::Value) -> Option<Steps> {
        let list = list.as_array().filter(|l| (1..=MOST).contains(&l.len()))?;
        let mut steps: Vec<One> = Vec::new();
        for x in list {
            let said = |key: &str| x[key].as_str().map(str::trim).filter(|v| !v.is_empty());
            let phase = known(said("phase")?).filter(|p| steps.last().is_none_or(|was| was.phase <= *p))?;
            steps.push(One { id: said("id").unwrap_or_default().into(), label: said("label").or(said("id"))?.into(), phase, tag: said("tag").map(String::from) });
        }
        Some(Steps::of(steps))
    }

    pub fn to_json(&self) -> serde_json::Value {
        let one = |x: &One| serde_json::json!({"id": x.id, "label": x.label, "phase": KEYS[x.phase], "tag": x.tag});
        self.0.as_ref().map_or(serde_json::Value::Null, |steps| steps.iter().map(one).collect())
    }

    pub fn is_default(&self) -> bool {
        self.0.is_none()
    }

    pub fn count(&self) -> usize {
        self.0.as_ref().map_or(PHASES.len(), |steps| steps.len())
    }

    /// The ones an item with these labels goes through: those without a tag, and those whose tag it has.
    pub fn for_labels(&self, labels: &[String]) -> Steps {
        let Some(steps) = self.0.as_ref().filter(|steps| steps.iter().any(|x| x.tag.is_some())) else { return self.clone() };
        let has = |tag: &String| labels.iter().any(|l| l.trim().eq_ignore_ascii_case(tag));
        let its: Vec<One> = steps.iter().filter(|x| x.tag.as_ref().is_none_or(has)).cloned().collect();
        Steps::of(if its.is_empty() { vec![steps[0].clone()] } else { its })
    }

    /// The last one an item in this phase has come to.
    fn at(&self, phase: usize) -> usize {
        self.0.as_ref().map_or(phase, |steps| steps.iter().rposition(|x| x.phase <= phase).unwrap_or(0))
    }

    pub fn from_labels(labels: &HashMap<String, String>) -> Steps {
        let own = |i: usize| labels.iter().find(|(k, _)| k.eq_ignore_ascii_case(KEYS[i])).map(|(_, v)| v.trim()).filter(|v| !v.is_empty());
        Steps::of((0..PHASES.len()).map(|i| One { id: KEYS[i].into(), label: own(i).unwrap_or(PHASES[i]).into(), phase: i, tag: None }).collect())
    }

    pub fn from_reply(reply: &serde_json::Value) -> Steps {
        Steps::from_list(&reply["steps"]).unwrap_or_else(|| crate::reply::parse::<HashMap<String, String>>(reply["phaseLabels"].clone()).map(|l| Steps::from_labels(&l)).unwrap_or_default())
    }

    pub fn name(&self, i: usize) -> &str {
        let i = i.min(self.count() - 1);
        self.0.as_ref().map_or_else(|| PHASES[i], |steps| steps[i].label.as_str())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        (0..self.count()).map(|i| self.name(i))
    }
}

impl<'de> Deserialize<'de> for Steps {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Steps, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Said {
            Labels(HashMap<String, String>),
            List(Vec<serde_json::Value>),
        }
        Ok(match Option::<Said>::deserialize(d)? {
            Some(Said::Labels(l)) => Steps::from_labels(&l),
            Some(Said::List(l)) => Steps::from_list(&l.into()).unwrap_or_default(),
            None => Steps::default(),
        })
    }
}

pub fn move_of(whose: &str) -> String {
    if whose == "You" { "Your move".into() } else { format!("{whose}'s move") }
}

pub fn card_word(w: &Work, whose: &str) -> String {
    if w.state == "done" { "Shipped".into() } else { move_of(whose) }
}

pub fn state_phase(state: &str) -> usize {
    match state {
        "in_progress" => 1,
        "in_review" => CHECK,
        "done" | "closed" => SHIP,
        _ => 0,
    }
}

pub fn off_board(state: &str) -> Option<&'static str> {
    match state {
        "parked" => Some("Parked"),
        "closed" => Some("Closed"),
        _ => None,
    }
}

pub fn known(phase: &str) -> Option<usize> {
    KEYS.iter().position(|k| k.eq_ignore_ascii_case(phase.trim()))
}

/// Where it is among the steps for its labels.
pub fn shown_step(phase: &str, state: &str, labels: &[String], steps: &Steps) -> Option<usize> {
    known(phase).filter(|_| off_board(state).is_none()).map(|p| steps.for_labels(labels).at(p))
}

pub fn step(phase: &str, state: &str) -> usize {
    known(phase).unwrap_or_else(|| state_phase(state))
}

pub fn step_word(phase: &str, state: &str, labels: &[String], steps: &Steps) -> String {
    if let Some(word) = off_board(state) {
        return word.into();
    }
    match known(phase) {
        Some(p) => {
            let its = steps.for_labels(labels);
            its.name(its.at(p)).into()
        }
        None if phase.trim().is_empty() => state_name(state),
        None => super::text::capital(&phase.trim().replace('_', " ")),
    }
}

pub fn state_name(state: &str) -> String {
    match state {
        "open" => "Open".into(),
        "in_progress" => "In progress".into(),
        "in_review" => "In review".into(),
        "done" => "Done".into(),
        "closed" => "Closed".into(),
        "parked" => "Parked".into(),
        "blocked" => "Blocked".into(),
        other => super::text::capital(&other.replace('_', " ")),
    }
}

pub fn phase(w: &Work) -> usize {
    if w.state == "in_review" { CHECK } else { step(&w.phase, &w.state) }
}

impl Work {
    pub fn shown_steps(&self) -> Steps {
        self.steps.for_labels(&self.labels)
    }

    pub fn shown_step(&self) -> Option<usize> {
        shown_step(&self.phase, &self.state, &self.labels, &self.steps)
    }

    pub fn step_word(&self) -> String {
        step_word(&self.phase, &self.state, &self.labels, &self.steps)
    }
}

impl World {
    pub fn steps_for(&self, ledger: &str) -> Option<&Steps> {
        let record = self.records.iter().find(|p| p.ledger_key == ledger || p.id == ledger);
        let keys = [record.map(|p| p.id.as_str()), Some(ledger), record.map(|p| p.ledger_key.as_str())];
        keys.into_iter().flatten().find_map(|k| self.steps.get(k))
    }

    pub fn steps_of(&self, ledger: &str) -> Steps {
        self.steps_for(ledger).cloned().unwrap_or_default()
    }

    pub fn reviewed_by_you(&self, w: &Work) -> bool {
        w.review_pass.is_some() || self.project(&w.project).is_none_or(|p| !p.reviews_with_lead)
    }

    pub fn whose_move(&self, w: &Work) -> String {
        if matches!(w.state.as_str(), "parked" | "closed") {
            return "No one".into();
        }
        match phase(w) {
            CHECK if self.reviewed_by_you(w) => "You".into(),
            CHECK => self.project(&w.project).map_or_else(|| "The lead".into(), |p| p.lead_name.clone()),
            0 | SHIP => match self.project(&w.project) {
                Some(p) if p.lead.is_none() && p.lead_pending.is_none() => "Anyone".into(),
                Some(p) => p.lead_name.clone(),
                None => "The lead".into(),
            },
            _ if w.assignee.as_deref() == Some(crate::ledger::PERSON) => "You".into(),
            _ => self.worker(w),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_step_is_the_ledger_phase_and_falls_back_to_the_state() {
        for (i, key) in KEYS.iter().enumerate() {
            assert_eq!(step(key, "in_progress"), i, "{key}");
            assert_eq!(PHASES[i].to_lowercase(), *key);
        }
        assert_eq!(PHASES[step("verify", "in_progress")], "Verify");
        assert_eq!(PHASES[step("Check", "in_progress")], "Check");
        assert_eq!(PHASES[step("", "in_review")], "Check");
        assert_eq!(PHASES[step("", "in_progress")], "Build");
        assert_eq!(PHASES[step("", "done")], "Ship");
        assert_eq!(PHASES[step("", "open")], "Scope");
        assert_eq!(PHASES[step("a later phase", "in_progress")], "Build");
    }

    #[test]
    fn the_step_word_names_parked_and_closed_work_then_the_phase_then_the_state() {
        assert_eq!(step_word_default("scope", "parked"), "Parked");
        assert_eq!(step_word_default("", "closed"), "Closed");
        assert_eq!(step_word_default("verify", "in_progress"), "Verify");
        assert_eq!(step_word_default("ship", "done"), "Ship");
        assert_eq!(step_word_default("", "in_review"), "In review");
        assert_eq!(step_word_default("", "in_progress"), "In progress");
        assert_eq!(step_word_default("triage_later", "open"), "Triage later");
        assert_eq!(state_name("deleted"), "Deleted");
        assert_eq!(shown_step("verify", "in_progress", &[], &Steps::default()), Some(3));
        assert_eq!(shown_step("scope", "parked", &[], &Steps::default()), None);
        assert_eq!(shown_step("", "in_review", &[], &Steps::default()), None);
    }

    #[test]
    fn a_card_says_shipped_only_once_the_work_is_done() {
        let shipping: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "in_progress", "phase": "ship"})).unwrap();
        assert_eq!(card_word(&shipping, "@v2-lead"), "@v2-lead's move");
        let done: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "done", "phase": "ship"})).unwrap();
        assert_eq!(card_word(&done, "The lead"), "Shipped");
        let review: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "in_review"})).unwrap();
        assert_eq!(card_word(&review, "You"), "Your move");
        let building: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "in_progress"})).unwrap();
        assert_eq!(card_word(&building, "You"), "Your move");
    }

    #[test]
    fn work_reads_its_phase_from_the_ledger_not_from_its_log_words() {
        let w: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "in_progress", "phase": "review", "timeline": [{"at": "2026-11-27T01:00:00Z", "kind": "log", "text": "gate passed, verified"}]})).unwrap();
        assert_eq!(PHASES[phase(&w)], "Review");
        let older: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "in_progress", "timeline": [{"at": "2026-11-27T01:00:00Z", "kind": "log", "text": "verified"}]})).unwrap();
        assert_eq!(PHASES[phase(&older)], "Build");
    }

    #[test]
    fn merged_work_still_in_review_waits_on_its_check_and_shows_ship() {
        let w: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "in_review", "phase": "ship"})).unwrap();
        assert_eq!(phase(&w), CHECK);
        assert_eq!(w.shown_step(), Some(SHIP));
        assert_eq!(w.step_word(), "Ship");
    }

    fn step_word_default(phase: &str, state: &str) -> String {
        step_word(phase, state, &[], &Steps::default())
    }

    #[test]
    fn a_project_that_renames_two_steps_shows_its_names_and_keeps_the_rest() {
        let steps: Steps = crate::reply::parse(serde_json::json!({"scope": "Scope", "build": "Make", "review": "Review", "verify": "  ", "check": "Sign-off", "ship": "Ship"})).unwrap();
        assert_eq!(steps.names().collect::<Vec<_>>(), ["Scope", "Make", "Review", "Verify", "Sign-off", "Ship"]);
        assert_eq!(step_word("build", "in_progress", &[], &steps), "Make");
        assert_eq!(step_word("CHECK", "in_review", &[], &steps), "Sign-off");
        assert_eq!(step_word("", "in_review", &[], &steps), "In review");
        assert_eq!(step_word("check", "parked", &[], &steps), "Parked");
        assert_eq!(steps.name(9), "Ship");
    }

    #[test]
    fn an_item_is_on_the_last_of_the_projects_steps_it_has_come_to() {
        let list = serde_json::json!([{"id": "build", "label": "Build", "phase": "build"}, {"id": "verify", "label": "Verify", "phase": "verify"}, {"id": "qa", "label": "QA", "phase": "verify", "tag": "qa"}, {"id": "ship", "label": "Ship", "phase": "ship"}]);
        let steps = Steps::from_reply(&serde_json::json!({"phaseLabels": {"build": "Make"}, "steps": list}));
        let word = |phase: &str, labels: &[&str]| step_word(phase, "in_progress", &labels.iter().map(|l| l.to_string()).collect::<Vec<_>>(), &steps);
        assert_eq!(word("build", &["qa"]), "Build");
        assert_eq!(word("verify", &["ui"]), "Verify");
        assert_eq!(word("verify", &["ui", "qa"]), "QA");
        assert_eq!(word("check", &["qa"]), "QA", "no step of its own, so the last it came to");
        assert_eq!(word("ship", &[]), "Ship");
        assert_eq!(word("scope", &[]), "Build", "before the first step is on the first");
        assert_eq!(step_word("verify", "parked", &[], &steps), "Parked");
        assert_eq!(steps.for_labels(&[]).names().collect::<Vec<_>>(), ["Build", "Verify", "Ship"], "a step it has no tag for isn't one of its own");
        let backwards = serde_json::json!({"phaseLabels": {"build": "Make"}, "steps": [{"id": "s", "label": "Ship", "phase": "ship"}, {"id": "b", "label": "Build", "phase": "build"}]});
        assert_eq!(Steps::from_reply(&backwards).names().collect::<Vec<_>>(), ["Scope", "Make", "Review", "Verify", "Check", "Ship"], "a list that can't be gone by leaves the names");
    }

    #[test]
    fn default_names_when_a_project_has_none() {
        let same: Steps = crate::reply::parse(serde_json::json!({"scope": "Scope", "build": "Build", "review": "Review", "verify": "Verify", "check": "Check", "ship": "Ship"})).unwrap();
        assert_eq!(same, Steps::default());
        assert_eq!(crate::reply::parse::<Steps>(serde_json::Value::Null).unwrap(), Steps::default());
        assert_eq!(Steps::from_reply(&serde_json::json!({"work": []})), Steps::default());
        assert_eq!(Steps::default().names().collect::<Vec<_>>(), PHASES);
        let w: Work = crate::reply::parse(serde_json::json!({"id": "w", "state": "in_progress", "phase": "verify"})).unwrap();
        assert_eq!(w.step_word(), "Verify");
    }

    #[test]
    fn parked_and_closed_work_is_off_the_phases() {
        assert_eq!(off_board("parked"), Some("Parked"));
        assert_eq!(off_board("closed"), Some("Closed"));
        for state in ["open", "blocked", "in_progress", "in_review", "done"] {
            assert_eq!(off_board(state), None, "{state}");
        }
    }
}
