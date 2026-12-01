use super::phase::{state_name, state_phase};
use super::text::plain;
use super::world::{Entry, Work};

#[derive(Debug)]
pub struct Step<'a> {
    pub entry: &'a Entry,
    pub moved_back: bool,
    pub what: String,
}

fn what(t: &Entry, moved_back: bool) -> String {
    let text = match (t.kind.as_str(), t.state.as_deref()) {
        ("state", Some("parked")) => match t.text.as_deref().and_then(park_why) {
            Some(why) => format!("Parked: {why}"),
            None => format!("Moved to {}", state_name("parked")),
        },
        ("state", Some(st)) if moved_back => format!("Moved back to {}", state_name(st)),
        ("state", Some(st)) => format!("Moved to {}", state_name(st)),
        ("created", _) => "Created".into(),
        ("comment", _) => format!("Note: {}", t.text.as_deref().unwrap_or("")),
        ("edit", _) => edited(t.text.as_deref().unwrap_or("")),
        ("link", _) => linked(t.text.as_deref().unwrap_or("")),
        ("brief", _) => format!("Wrote the review brief: {}", t.text.as_deref().unwrap_or("")),
        ("review-pass", _) => match t.text.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
            Some(why) => format!("Handed to you to review: {why}"),
            None => "Handed to you to review".into(),
        },
        _ => t.text.clone().unwrap_or_default(),
    };
    plain(&text)
}

fn edit_part(part: &str) -> Option<String> {
    Some(match part {
        "description" => "changed the description".into(),
        "acceptance" => "changed what done means".into(),
        "no parent" => "took it out of the bigger item".into(),
        _ if part.starts_with("parent ") => "moved it under a bigger item".into(),
        _ if part.starts_with("type ") => format!("made it a {}", &part[5..]),
        _ if part.starts_with("priority ") => format!("set priority {}", &part[9..]),
        _ if part.len() > 1 && part.starts_with('+') => format!("labelled it {}", &part[1..]),
        _ if part.len() > 1 && part.starts_with('-') => format!("took off the label {}", &part[1..]),
        _ => return None,
    })
}

fn edited(text: &str) -> String {
    let mut said: Vec<String> = Vec::new();
    let mut title: Option<String> = None;
    for part in text.split("; ") {
        match (title.as_mut(), edit_part(part)) {
            (Some(t), None) => {
                t.push_str("; ");
                t.push_str(part);
            }
            (_, Some(words)) => {
                if let Some(t) = title.take() {
                    said.push(format!("renamed it \u{201c}{t}\u{201d}"));
                }
                said.push(words);
            }
            (None, None) => match part.strip_prefix("text: ") {
                Some(t) => title = Some(t.to_string()),
                None if part.is_empty() => {}
                None => said.push(format!("changed {part}")),
            },
        }
    }
    if let Some(t) = title {
        said.push(format!("renamed it \u{201c}{t}\u{201d}"));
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

pub fn timeline(w: &Work, max: usize) -> Vec<Step<'_>> {
    let mut prev = 0;
    let mut back = Vec::with_capacity(w.timeline.len());
    for t in &w.timeline {
        let mut b = false;
        if t.kind == "state" {
            let p = state_phase(t.state.as_deref().unwrap_or(""));
            b = p < prev;
            prev = p;
        }
        back.push(b);
    }
    w.timeline
        .iter()
        .zip(back)
        .rev()
        .filter(|(t, _)| t.kind != "dep" && t.kind != "imported")
        .take(max)
        .map(|(entry, moved_back)| Step { entry, moved_back, what: what(entry, moved_back) })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(kind: &str, text: &str) -> String {
        let e: Entry = serde_json::from_value(serde_json::json!({"at": "2026-12-01T00:00:00Z", "kind": kind, "text": text})).unwrap();
        what(&e, false)
    }

    #[test]
    fn an_edit_says_what_changed_in_words() {
        assert_eq!(said("edit", "acceptance"), "Changed what done means");
        assert_eq!(said("edit", "description; acceptance"), "Changed the description, changed what done means");
        assert_eq!(said("edit", "text: Ship it; then test; priority P1; +ui"), "Renamed it \u{201c}Ship it; then test\u{201d}, set priority P1, labelled it ui");
        assert_eq!(said("edit", "type bug; parent p-W12"), "Made it a bug, moved it under a bigger item");
        assert_eq!(said("edit", "no parent; -ui"), "Took it out of the bigger item, took off the label ui");
        assert_eq!(said("edit", ""), "Edited it");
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
