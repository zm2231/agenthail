use super::phase::{state_name, state_phase};
use super::text::plain;
use super::world::{Entry, Work};

#[derive(Debug)]
pub struct Step<'a> {
    pub entry: &'a Entry,
    pub moved_back: bool,
    pub what: String,
}

fn what(t: &Entry, moved_back: bool, title: &str) -> String {
    said(&t.kind, t.state.as_deref(), t.text.as_deref(), moved_back, title)
}

pub fn latest_rename<'a>(mut entries: impl DoubleEndedIterator<Item = (&'a str, Option<&'a str>)> + ExactSizeIterator) -> Option<usize> {
    entries.rposition(|(kind, text)| kind == "edit" && text.is_some_and(|x| x.starts_with("text: ")))
}

pub fn said(kind: &str, state: Option<&str>, text: Option<&str>, moved_back: bool, title: &str) -> String {
    let text = match (kind, state) {
        ("state", Some("parked")) => match text.and_then(park_why) {
            Some(why) => format!("Parked: {why}"),
            None => format!("Moved to {}", state_name("parked")),
        },
        ("state", Some(st)) if moved_back => format!("Moved back to {}", state_name(st)),
        ("state", Some(st)) => format!("Moved to {}", state_name(st)),
        ("created", _) => "Created".into(),
        ("comment", _) => format!("Note: {}", text.unwrap_or("")),
        ("edit", _) => edited(text.unwrap_or(""), title),
        ("link", _) => linked(text.unwrap_or("")),
        ("brief", _) => format!("Wrote the review brief: {}", text.unwrap_or("")),
        ("review-pass", _) => match text.map(str::trim).filter(|r| !r.is_empty()) {
            Some(why) => format!("Handed to you to review: {why}"),
            None => "Handed to you to review".into(),
        },
        _ => text.unwrap_or_default().to_string(),
    };
    plain(&text)
}


fn edit_part(part: &str) -> Option<(u8, String)> {
    Some(match part {
        _ if part.starts_with("type ") => (1, format!("made it a {}", &part[5..])),
        _ if part.starts_with("priority ") => (2, format!("set priority {}", &part[9..])),
        "description" => (3, "changed the description".into()),
        "acceptance" => (4, "changed what done means".into()),
        _ if part.len() > 1 && (part.starts_with('+') || part.starts_with('-')) => (5, "changed its labels".into()),
        "no parent" => (6, "took it out of the bigger item".into()),
        _ if part.starts_with("parent ") => (6, "moved it under a bigger item".into()),
        _ => return None,
    })
}

fn edited(text: &str, title: &str) -> String {
    let (renamed, rest) = match text.strip_prefix("text: ") {
        None => (None, Some(text)),
        Some(rest) if rest == title => (Some(title), None),
        Some(rest) => match rest.strip_prefix(title).and_then(|r| r.strip_prefix("; ")) {
            Some(after) if !title.is_empty() => (Some(title), Some(after)),
            _ if !rest.contains("; ") => (Some(rest), None),
            _ => return "Renamed it".into(),
        },
    };
    let mut said: Vec<String> = renamed.map(|t| format!("renamed it \u{201c}{t}\u{201d}")).into_iter().collect();
    let mut after = 0;
    for part in rest.into_iter().flat_map(|r| r.split("; ")).filter(|p| !p.is_empty()) {
        match edit_part(part) {
            Some((stage, words)) if stage > after => {
                said.push(words);
                after = stage;
                if stage == 5 {
                    break;
                }
            }
            _ => break,
        }
    }
    if said.is_empty() {
        return "Edited it".into();
    }
    super::text::capital(&said.join(", "))
}

fn linked(text: &str) -> String {
    let reason = |rest: &str| rest.split_once(": ").map(|(_, why)| why.trim().to_string()).filter(|w| !w.is_empty());
    if text.starts_with("hangs off ") {
        return "Linked to what you asked for".into();
    }
    let (said, rest) = match (text.strip_prefix("moved from "), text.strip_prefix("moved off ")) {
        (Some(rest), _) => ("Moved to another thing you asked for", rest),
        (_, Some(rest)) => ("No longer linked to what you asked for", rest),
        _ => return "Linked to what you asked for".into(),
    };
    match reason(rest) {
        Some(why) => format!("{said}: {why}"),
        None => said.into(),
    }
}

fn is_handoff(text: &str) -> bool {
    text.ends_with(']') && [", remaining [", ", decisions [", ", uncertain ["].iter().all(|k| text.contains(k))
}

fn park_why(text: &str) -> Option<&str> {
    let start = text.find("parked (")?;
    let part = &text[start..];
    let part = part.rfind("; handoff: done [").filter(|&end| is_handoff(&part[end + 2..])).map_or(part, |end| &part[..end]);
    part.split_once("): ").map(|(_, why)| why).filter(|w| !w.is_empty())
}

const AFTER_REASON: [&str; 4] = ["reviewed by ", "approved by ", "handed to ", "parked ("];

pub fn reason(text: &str) -> Option<String> {
    let mut rest = text.trim();
    if let Some(end) = rest.rfind("handoff: done [").filter(|&at| is_handoff(&rest[at..])) {
        rest = rest[..end].trim_end().trim_end_matches(';');
    }
    loop {
        let (before, last) = rest.rsplit_once("; ").unwrap_or(("", rest));
        let ours = AFTER_REASON.iter().any(|a| last.strip_prefix(a).is_some_and(|who| *a == "parked (" || !who.trim_end_matches(" for the person").contains(' ')));
        if !ours {
            break;
        }
        rest = before;
    }
    let said = plain(rest.trim());
    (!said.is_empty()).then_some(said)
}

pub fn parked_for(w: &Work) -> Option<String> {
    let last = w.timeline.iter().rev().find(|t| t.kind == "state").filter(|t| t.state.as_deref() == Some("parked"))?;
    park_why(last.text.as_deref()?).map(plain)
}

pub fn latest_state<'a>(w: &'a Work, state: &str) -> Option<&'a Entry> {
    w.timeline.iter().rev().find(|t| t.kind == "state").filter(|t| t.state.as_deref() == Some(state))
}

pub fn sent_back(w: &Work) -> Option<&Entry> {
    let mut states = w.timeline.iter().rev().filter(|t| t.kind == "state");
    let (last, before) = (states.next()?, states.next()?);
    (w.state == "in_progress" && last.state.as_deref() == Some("in_progress") && before.state.as_deref() == Some("in_review")).then_some(last)
}

pub fn listed(kind: &str) -> bool {
    kind != "dep" && kind != "imported"
}

pub fn moved_back<'a>(entries: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> Vec<bool> {
    let mut prev = 0;
    entries
        .map(|(kind, state)| {
            if kind != "state" {
                return false;
            }
            let p = state_phase(state.unwrap_or(""));
            let back = p < prev;
            prev = p;
            back
        })
        .collect()
}

pub fn timeline(w: &Work, max: usize) -> Vec<Step<'_>> {
    let back = moved_back(w.timeline.iter().map(|t| (t.kind.as_str(), t.state.as_deref())));
    let renamed = latest_rename(w.timeline.iter().map(|t| (t.kind.as_str(), t.text.as_deref())));
    w.timeline
        .iter()
        .zip(back)
        .enumerate()
        .rev()
        .filter(|(_, (t, _))| listed(&t.kind))
        .take(max)
        .map(|(i, (entry, moved_back))| Step { entry, moved_back, what: what(entry, moved_back, if Some(i) == renamed { &w.text } else { "" }) })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(kind: &str, text: &str) -> String {
        titled(kind, text, "Ship it; then test")
    }

    fn titled(kind: &str, text: &str, title: &str) -> String {
        let e: Entry = serde_json::from_value(serde_json::json!({"at": "2026-12-01T00:00:00Z", "kind": kind, "text": text})).unwrap();
        what(&e, false, title)
    }

    #[test]
    fn an_edit_says_what_changed_in_words() {
        assert_eq!(said("edit", "acceptance"), "Changed what done means");
        assert_eq!(said("edit", "description; acceptance"), "Changed the description, changed what done means");
        assert_eq!(said("edit", "text: Ship it; then test; priority P1; +ui"), "Renamed it \u{201c}Ship it; then test\u{201d}, set priority P1, changed its labels");
        assert_eq!(said("edit", "type bug; parent p-W12"), "Made it a bug, moved it under a bigger item");
        assert_eq!(said("edit", "-ui; no parent"), "Changed its labels");
        assert_eq!(said("edit", "+ui; acceptance"), "Changed its labels");
        assert_eq!(said("edit", "acceptance; description"), "Changed what done means");
        assert_eq!(said("edit", "something new"), "Edited it");
        assert_eq!(said("edit", ""), "Edited it");
    }

    #[test]
    fn a_reason_is_read_whole_without_who_reviewed_it() {
        let says = |text: &str| reason(text);
        assert_eq!(says("The threshold passed; build the spinner here; reviewed by 0bf8a5a7-21f2").as_deref(), Some("The threshold passed; build the spinner here"));
        assert_eq!(says("Fold it again; approved by person for the person").as_deref(), Some("Fold it again"));
        assert_eq!(says("Covered by the new sheet").as_deref(), Some("Covered by the new sheet"));
        assert_eq!(says("Ask who; reviewed by the whole team yet").as_deref(), Some("Ask who; reviewed by the whole team yet"), "only the recorded reviewer is cut");
        assert_eq!(says("Wait; handed to s-2; handoff: done [\"a; b\"], remaining [], decisions [], uncertain []").as_deref(), Some("Wait"));
        assert_eq!(says("reviewed by s-1"), None, "no reason was given");
        assert_eq!(says(""), None);
    }

    #[test]
    fn only_work_whose_last_move_was_back_from_review_was_sent_back() {
        let work = |state: &str, states: &[&str]| -> Work {
            let entries: Vec<_> = states.iter().map(|s| serde_json::json!({"kind": "state", "state": s, "text": *s})).collect();
            crate::reply::parse(serde_json::json!({"id": "w", "state": state, "timeline": entries})).unwrap()
        };
        assert!(sent_back(&work("in_progress", &["in_progress", "in_review", "in_progress"])).is_some());
        assert!(sent_back(&work("in_progress", &["in_progress"])).is_none());
        assert!(sent_back(&work("in_review", &["in_review", "in_progress", "in_review"])).is_none());
        assert!(sent_back(&work("in_progress", &["in_review", "open", "in_progress"])).is_none());
    }

    #[test]
    fn a_rename_is_read_against_the_current_title_and_never_guessed() {
        assert_eq!(titled("edit", "text: Ship it; acceptance", "Ship it; acceptance"), "Renamed it \u{201c}Ship it; acceptance\u{201d}");
        assert_eq!(titled("edit", "text: Ship it; acceptance", "Ship it"), "Renamed it \u{201c}Ship it\u{201d}, changed what done means");
        assert_eq!(titled("edit", "text: Old name", "New name"), "Renamed it \u{201c}Old name\u{201d}");
        assert_eq!(titled("edit", "text: Old; name; priority P1", "New name"), "Renamed it");
        assert_eq!(titled("edit", "text: Ship it; acceptance", ""), "Renamed it");
    }

    #[test]
    fn only_the_latest_rename_is_read_against_the_title() {
        let w: Work = crate::reply::parse(serde_json::json!({"id": "w", "text": "Ship it", "timeline": [
            {"at": "2026-12-01T00:00:00Z", "kind": "edit", "text": "text: Ship it; acceptance"},
            {"at": "2026-12-01T01:00:00Z", "kind": "edit", "text": "text: Ship it; priority P1"}
        ]})).unwrap();
        let said: Vec<String> = timeline(&w, 10).into_iter().map(|s| s.what).collect();
        assert_eq!(said, ["Renamed it \u{201c}Ship it\u{201d}, set priority P1", "Renamed it"]);
    }

    #[test]
    fn links_and_briefs_read_without_ids() {
        assert_eq!(said("link", "hangs off c-77"), "Linked to what you asked for");
        assert_eq!(said("link", "moved from c-1 to c-2: belongs to the voice ask"), "Moved to another thing you asked for: belongs to the voice ask");
        assert_eq!(said("link", "moved off c-1: words retracted"), "No longer linked to what you asked for: words retracted");
        assert_eq!(said("brief", "You stay signed in"), "Wrote the review brief: You stay signed in");
        assert_eq!(said("review-pass", ""), "Handed to you to review");
    }
}
