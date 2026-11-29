use crate::catalog::Session;

use super::text::{first_sentence, plain};
use super::world::{Work, WorkKey, World};

fn is_commit(word: &str) -> bool {
    (7..=12).contains(&word.len()) && word.chars().all(|c| c.is_ascii_hexdigit()) && word.chars().any(|c| c.is_ascii_digit()) && word.chars().any(|c| c.is_ascii_alphabetic())
}

pub fn commit(w: &Work) -> Option<String> {
    w.timeline.iter().rev().filter(|t| t.kind == "log").flat_map(|t| t.text.as_deref().unwrap_or("").split(|c: char| !c.is_ascii_alphanumeric())).find(|w| is_commit(w)).map(String::from)
}

fn digits_after(text: &str, at: usize) -> String {
    text[at..].chars().take_while(|c| c.is_ascii_digit()).collect()
}

pub fn pr(w: &Work) -> Option<String> {
    for t in w.timeline.iter().rev() {
        let text = t.text.as_deref().unwrap_or("");
        if let Some(n) = text.find("pull/").map(|i| digits_after(text, i + 5)).filter(|n| !n.is_empty()) {
            return Some(n);
        }
        if let Some(n) = text.match_indices("PR #").map(|(i, _)| digits_after(text, i + 4)).find(|n| n.len() >= 3) {
            return Some(n);
        }
        if let Some(n) = text.match_indices('#').map(|(i, _)| digits_after(text, i + 1)).find(|n| n.len() == 4) {
            return Some(n);
        }
    }
    None
}

pub fn checks_word(p: &crate::catalog::Pr) -> Option<&'static str> {
    match (p.state.as_str(), p.checks.as_str()) {
        ("merged", _) => Some("merged"),
        ("closed", _) => Some("closed"),
        (_, "failing") => Some("CI failing"),
        (_, "pending") => Some("CI running"),
        (_, "passing") => Some("CI passed"),
        _ => None,
    }
}

const PR_LINES: [(&str, &str); 3] = [("PR opened: ", "open"), ("PR merged: ", "merged"), ("PR closed unmerged: ", "closed")];

pub fn pr_logs(w: &Work) -> Vec<(&str, &'static str)> {
    w.timeline.iter().filter(|t| t.kind == "log" && t.source.as_deref() == Some("pr-item")).filter_map(|t| {
        let text = t.text.as_deref()?.trim();
        PR_LINES.iter().find_map(|(p, state)| text.strip_prefix(p).map(|url| (url, *state))).filter(|(url, _)| !url.is_empty())
    }).collect()
}

// A link logs "PR opened" whatever the PR's state, so a line only ever ends a PR.
fn ended<'a>(logs: &[(&'a str, &'static str)], url: &str) -> Option<&'static str> {
    logs.iter().rev().find(|(u, _)| *u == url).map(|(_, state)| *state).filter(|state| *state != "open")
}

// lastReadAt moves only when a read changes a copy, so a copy still being read beats one that stopped.
fn fresher(a: &crate::catalog::Pr, b: &crate::catalog::Pr) -> bool {
    let key = |p: &crate::catalog::Pr| {
        let read = p.last_read_at.as_deref().and_then(crate::catalog::parse_time);
        let known = read.is_some() || !p.checks.is_empty();
        (p.watch && p.problem.is_empty() && known, read, known)
    };
    key(a) > key(b)
}

pub fn unchecked(w: &Work) -> Vec<String> {
    let submitted = w.submitted_at();
    if submitted.is_empty() {
        return Vec::new();
    }
    w.timeline.iter().filter(|t| t.kind == "comment" && t.at > submitted).map(|t| first_sentence(&plain(t.text.as_deref().unwrap_or("")), 260)).collect()
}

impl World {
    pub fn item_prs(&self, w: &Work) -> Vec<crate::catalog::Pr> {
        let logs = pr_logs(w);
        let mut out: Vec<&crate::catalog::Pr> = Vec::new();
        for p in self.sessions.iter().flat_map(|x| x.prs.iter()) {
            if p.item.as_deref() != Some(w.id.as_str()) && !logs.iter().any(|(url, _)| *url == p.url) {
                continue;
            }
            match out.iter().position(|o| o.url == p.url) {
                Some(at) if fresher(p, out[at]) => out[at] = p,
                Some(_) => {}
                None => out.push(p),
            }
        }
        out.into_iter().map(|p| crate::catalog::Pr { state: ended(&logs, &p.url).map_or_else(|| p.state.clone(), str::to_string), ..p.clone() }).collect()
    }

    pub fn item_pr_links(&self, w: &Work) -> Vec<crate::catalog::Pr> {
        let mut out = self.item_prs(w);
        let logs = pr_logs(w);
        for (url, _) in &logs {
            let number = url.rsplit_once("/pull/").and_then(|(_, n)| n.parse().ok());
            if let Some(number) = number.filter(|_| !out.iter().any(|p| p.url == *url)) {
                let state = ended(&logs, url).unwrap_or("open").to_string();
                out.push(crate::catalog::Pr { number, url: url.to_string(), state, ..Default::default() });
            }
        }
        out
    }

    pub fn work_pr(&self, w: &Work, listed: &[crate::catalog::Pr], number: Option<&str>) -> Option<crate::catalog::Pr> {
        let linked = self.item_pr_links(w);
        crate::review::pr_link(linked.iter().chain(listed), number).cloned()
    }

    pub fn failing_pr(&self, w: &Work) -> Option<crate::catalog::Pr> {
        self.item_prs(w).into_iter().find(|p| p.state == "open" && p.checks == "failing")
    }

    pub fn ci_failing(&self, w: &Work) -> bool {
        self.failing_pr(w).is_some()
    }

    pub fn also_holds<'a>(&'a self, s: &Session, except: &WorkKey) -> Vec<&'a Work> {
        s.held_work.iter().map(|h| h.key()).filter(|k| k != except).filter_map(|k| self.work_item(&k)).collect()
    }
}

#[cfg(test)]
mod unchecked_tests {
    use super::unchecked;
    use crate::derive::world::Work;

    fn work(timeline: serde_json::Value) -> Work {
        crate::reply::parse(serde_json::json!({"id": "w", "timeline": timeline})).unwrap()
    }

    #[test]
    fn a_comment_on_work_never_submitted_is_not_raised_after_submission() {
        let w = work(serde_json::json!([{"at": "2026-11-27T01:00:00Z", "kind": "comment", "text": "A note."}]));
        assert!(unchecked(&w).is_empty());
    }

    #[test]
    fn only_comments_after_the_submission_count() {
        let w = work(serde_json::json!([
            {"at": "2026-11-27T01:00:00Z", "kind": "comment", "text": "Before."},
            {"at": "2026-11-27T02:00:00Z", "kind": "state", "state": "in_review"},
            {"at": "2026-11-27T03:00:00Z", "kind": "comment", "text": "After."}
        ]));
        assert_eq!(unchecked(&w), vec!["After".to_string()]);
    }

    #[test]
    fn a_pull_requests_checks_read_as_the_board_lanes_do() {
        let pr = |state: &str, checks: &str| crate::catalog::Pr { state: state.into(), checks: checks.into(), ..Default::default() };
        assert_eq!(super::checks_word(&pr("open", "failing")), Some("CI failing"));
        assert_eq!(super::checks_word(&pr("open", "pending")), Some("CI running"));
        assert_eq!(super::checks_word(&pr("open", "passing")), Some("CI passed"));
        assert_eq!(super::checks_word(&pr("merged", "failing")), Some("merged"), "a merged PR's old checks don't matter");
        assert_eq!(super::checks_word(&pr("open", "")), None);
    }
}
