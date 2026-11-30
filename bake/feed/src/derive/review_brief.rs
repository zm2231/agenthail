use super::proof::checks_line;
use super::text::{clip_words, plain};
use super::work::unchecked;
use super::world::Work;

pub const CHANGED: &str = "What changed for you";
pub const SEE: &str = "How to see it";
pub const CHECKED: &str = "What was checked live, and how";

pub fn rows(w: &Work) -> Vec<(&'static str, String)> {
    let asked = plain(w.acceptance.split(": ").next().unwrap_or(&w.acceptance));
    let mut rows = vec![("What was asked", asked)];
    match &w.brief {
        Some(b) => rows.extend([(CHANGED, plain(&b.changed)), (SEE, plain(&b.see)), (CHECKED, plain(&b.checked))]),
        None => {
            let built = w.timeline.iter().rev().find(|t| t.kind == "log" && t.log_type.as_deref() == Some("result")).and_then(|t| t.text.as_deref()).unwrap_or_default();
            rows.push(("What was built", clip_words(&plain(built), 150)));
        }
    }
    rows.push(("Before you approve", before_you_approve(w)));
    rows.into_iter().filter(|(_, b)| !b.trim().is_empty()).collect()
}

fn before_you_approve(w: &Work) -> String {
    let checks = checks_line(w);
    if w.submitted_at().is_empty() {
        return format!("{checks} It hasn't been submitted yet.");
    }
    let raised = match unchecked(w).len() {
        0 => "Nothing was".to_string(),
        1 => "1 thing was".to_string(),
        n => format!("{n} things were"),
    };
    format!("{checks} {raised} raised after it was submitted.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(v: serde_json::Value) -> Work {
        crate::reply::parse(v).unwrap()
    }

    fn submitted(brief: serde_json::Value) -> Work {
        work(serde_json::json!({
            "id": "p-W2", "state": "in_review", "acceptance": "Sign-in remembers you",
            "brief": brief,
            "proof": [{"id": "p1", "title": "Reopened", "outcome": "pass"}],
            "timeline": [
                {"at": "2026-11-30T01:00:00Z", "kind": "log", "logType": "result", "text": "Built the remember-me cookie"},
                {"at": "2026-11-30T02:00:00Z", "kind": "state", "state": "in_review"}
            ]
        }))
    }

    #[test]
    fn the_holders_brief_reads_in_its_three_parts_before_the_checks() {
        let w = submitted(serde_json::json!({"changed": "You stay signed in", "see": "Close and reopen the app", "checked": "Reopened the installed app twice", "by": "h1", "at": "2026-11-30T01:30:00Z"}));
        assert_eq!(
            rows(&w),
            vec![
                ("What was asked", "Sign-in remembers you".to_string()),
                (CHANGED, "You stay signed in".to_string()),
                (SEE, "Close and reopen the app".to_string()),
                (CHECKED, "Reopened the installed app twice".to_string()),
                ("Before you approve", "1 of 1 checks passed. Nothing was raised after it was submitted.".to_string()),
            ]
        );
    }

    #[test]
    fn without_a_brief_the_result_log_says_what_was_built() {
        let w = submitted(serde_json::Value::Null);
        assert_eq!(rows(&w).iter().map(|(t, _)| *t).collect::<Vec<_>>(), vec!["What was asked", "What was built", "Before you approve"]);
        assert_eq!(rows(&w)[1].1, "Built the remember-me cookie");
    }

    #[test]
    fn an_empty_part_of_a_brief_is_left_out() {
        let w = submitted(serde_json::json!({"changed": "You stay signed in", "see": "", "checked": "Reopened it"}));
        assert_eq!(rows(&w).iter().map(|(t, _)| *t).collect::<Vec<_>>(), vec!["What was asked", CHANGED, CHECKED, "Before you approve"]);
    }

    #[test]
    fn things_raised_after_submission_are_counted() {
        let mut w = submitted(serde_json::Value::Null);
        w.timeline.extend([serde_json::from_value(serde_json::json!({"at": "2026-11-30T03:00:00Z", "kind": "comment", "text": "One."})).unwrap(), serde_json::from_value(serde_json::json!({"at": "2026-11-30T04:00:00Z", "kind": "comment", "text": "Two."})).unwrap()]);
        assert_eq!(rows(&w).last().unwrap().1, "1 of 1 checks passed. 2 things were raised after it was submitted.");
        let draft = work(serde_json::json!({"id": "p-W3", "acceptance": "x"}));
        assert_eq!(rows(&draft).last().unwrap().1, "No checks are recorded. It hasn't been submitted yet.");
    }
}
