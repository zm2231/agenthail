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
        (_, "optional_failing") => Some("CI passed, an optional check failed"),
        (_, "pending") => Some("CI running"),
        (_, "passing") => Some("CI passed"),
        _ => None,
    }
}

const PR_LINES: [(&str, &str); 4] = [("PR opened: ", "open"), ("PR merged: ", "merged"), ("PR closed unmerged: ", "closed"), ("PR unlinked: ", "unlinked")];

pub fn pr_logs(w: &Work) -> Vec<(&str, &'static str)> {
    w.timeline.iter().filter(|t| t.kind == "log" && t.source.as_deref() == Some("pr-item")).filter_map(|t| {
        let text = t.text.as_deref()?.trim();
        PR_LINES.iter().find_map(|(p, state)| text.strip_prefix(p).map(|url| (url, *state))).filter(|(url, _)| !url.is_empty())
    }).collect()
}

fn latest(logs: &[(&str, &'static str)], url: &str) -> Option<&'static str> {
    logs.iter().rev().find(|(u, _)| *u == url).map(|(_, state)| *state)
}

fn unlinked(logs: &[(&str, &'static str)], url: &str) -> bool {
    latest(logs, url) == Some("unlinked")
}

// Links older than the watcher's state lines logged "PR opened" for closed PRs too, so a line only ever ends a PR.
fn ended(logs: &[(&str, &'static str)], url: &str) -> Option<&'static str> {
    logs.iter().rev().find(|(u, state)| *u == url && *state != "unlinked").map(|(_, state)| *state).filter(|state| matches!(*state, "merged" | "closed"))
}

// lastReadAt moves only when a read changes a copy, and is unset until a copy is read again after its watch turns back on, so a copy still being read beats one that stopped.
fn fresher(a: (&str, &crate::catalog::Pr), b: (&str, &crate::catalog::Pr)) -> bool {
    let key = |p: &crate::catalog::Pr| {
        let read = p.last_read_at.as_deref().and_then(crate::catalog::parse_time);
        let known = read.is_some() || !p.checks.is_empty();
        (p.watch && p.problem.is_empty() && read.is_some(), read, known)
    };
    (key(a.1), std::cmp::Reverse(a.0)) > (key(b.1), std::cmp::Reverse(b.0))
}


pub fn raised(w: &Work) -> Vec<String> {
    let submitted = w.submitted_at();
    if submitted.is_empty() {
        return Vec::new();
    }
    w.timeline.iter().filter(|t| t.kind == "comment" && t.at > submitted).map(|t| plain(t.text.as_deref().unwrap_or(""))).collect()
}

pub fn unchecked(w: &Work) -> Vec<String> {
    raised(w).iter().map(|t| first_sentence(t, 260)).collect()
}

impl World {
    pub fn item_prs(&self, w: &Work) -> Vec<crate::catalog::Pr> {
        let logs = pr_logs(w);
        let copies = || self.sessions.iter().flat_map(|x| x.prs.iter().map(move |p| (x.id.as_str(), p)));
        let names = |p: &crate::catalog::Pr| p.item.as_deref() == Some(w.id.as_str()) && p.item_ledger.as_deref() == Some(w.ledger_key());
        let named: Vec<&str> = copies().filter(|(_, p)| !p.url.is_empty() && names(p)).map(|(_, p)| p.url.as_str()).collect();
        let mut out: Vec<(&str, &crate::catalog::Pr)> = Vec::new();
        for (session, p) in copies() {
            let tied = named.contains(&p.url.as_str()) || logs.iter().any(|(url, _)| *url == p.url) && !unlinked(&logs, &p.url);
            if !names(p) && !tied {
                continue;
            }
            match out.iter().position(|(_, o)| o.url == p.url && (!p.url.is_empty() || (o.repo == p.repo && o.number == p.number))) {
                Some(at) if fresher((session, p), out[at]) => out[at] = (session, p),
                Some(_) => {}
                None => out.push((session, p)),
            }
        }
        out.into_iter().map(|(_, p)| crate::catalog::Pr { state: ended(&logs, &p.url).map_or_else(|| p.state.clone(), str::to_string), ..p.clone() }).collect()
    }

    pub fn item_pr_links(&self, w: &Work) -> Vec<crate::catalog::Pr> {
        let mut out = self.item_prs(w);
        let logs = pr_logs(w);
        for (url, _) in &logs {
            let number = url.rsplit_once("/pull/").and_then(|(_, n)| n.parse().ok());
            if let Some(number) = number.filter(|_| !unlinked(&logs, url) && !out.iter().any(|p| p.url == *url)) {
                let state = ended(&logs, url).unwrap_or("open").to_string();
                out.push(crate::catalog::Pr { number, url: url.to_string(), state, ..Default::default() });
            }
        }
        out
    }

    fn item_pr(&self, w: &Work, number: Option<&str>, linkable: bool) -> Option<crate::catalog::Pr> {
        let named = number.and_then(|n| n.parse::<u64>().ok());
        let rank = |p: &crate::catalog::Pr| {
            let open = p.state == "open";
            let is_named = named.is_some_and(|n| p.number == n || p.url.ends_with(&format!("/pull/{n}")));
            (open && p.checks == "failing", open, is_named)
        };
        let mut best: Option<crate::catalog::Pr> = None;
        for p in self.item_pr_links(w).into_iter().filter(|p| !linkable || p.url.starts_with("https://") || p.url.starts_with("http://")) {
            if best.as_ref().is_none_or(|b| rank(&p) > rank(b)) {
                best = Some(p);
            }
        }
        best
    }

    pub fn work_pr(&self, w: &Work, listed: &[crate::catalog::Pr], number: Option<&str>) -> Option<crate::catalog::Pr> {
        let logs = pr_logs(w);
        self.item_pr(w, number, true).or_else(|| crate::review::pr_link(listed.iter().filter(|p| !unlinked(&logs, &p.url)), number).cloned())
    }

    pub fn review_pr(&self, d: &crate::decisions::Decision) -> Option<crate::catalog::Pr> {
        let work = crate::review::target(d).and_then(|t| self.work_item(&WorkKey::new(&t.ledger_key, &t.work_item)));
        match work {
            Some(w) => self.work_pr(w, &d.prs, pr(w).as_deref()),
            None => crate::review::pr_link(&d.prs, None).cloned(),
        }
    }

    pub fn failing_pr(&self, w: &Work) -> Option<crate::catalog::Pr> {
        let failing = |p: &crate::catalog::Pr| p.state == "open" && p.checks == "failing";
        let named = pr(w);
        self.item_pr(w, named.as_deref(), true).filter(failing).or_else(|| self.item_pr(w, named.as_deref(), false).filter(failing))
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
    fn what_was_raised_is_read_whole() {
        let long = "The field empties. ".repeat(40);
        let w = work(serde_json::json!([
            {"at": "2026-11-27T02:00:00Z", "kind": "state", "state": "in_review"},
            {"at": "2026-11-27T03:00:00Z", "kind": "comment", "text": long}
        ]));
        assert_eq!(super::raised(&w), vec![long]);
    }

    #[test]
    fn a_pull_requests_checks_read_as_the_board_lanes_do() {
        let pr = |state: &str, checks: &str| crate::catalog::Pr { state: state.into(), checks: checks.into(), ..Default::default() };
        assert_eq!(super::checks_word(&pr("open", "failing")), Some("CI failing"));
        assert_eq!(super::checks_word(&pr("open", "pending")), Some("CI running"));
        assert_eq!(super::checks_word(&pr("open", "passing")), Some("CI passed"));
        assert_eq!(super::checks_word(&pr("open", "optional_failing")), Some("CI passed, an optional check failed"));
        assert_eq!(super::checks_word(&pr("merged", "failing")), Some("merged"), "a merged PR's old checks don't matter");
        assert_eq!(super::checks_word(&pr("open", "")), None);
    }
}
