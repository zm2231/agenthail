use serde::Deserialize;

const NEW_SESSION: &str = "agenthail.new-session";

#[derive(Deserialize)]
struct OldTab {
    id: String,
    #[serde(default)]
    alias: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct OldTabs {
    #[serde(default)]
    tabs: Vec<OldTab>,
    #[serde(default)]
    active: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionTab {
    pub id: String,
    pub alias: Option<String>,
    pub name: Option<String>,
}

pub fn read_session_tabs(v: &serde_json::Value) -> Option<(Vec<SessionTab>, Option<usize>)> {
    let old: OldTabs = crate::reply::parse(v.clone()).ok()?;
    let tabs: Vec<SessionTab> = old.tabs.into_iter().filter(|t| t.id != NEW_SESSION && !t.id.trim().is_empty()).map(|t| SessionTab { id: t.id, alias: t.alias, name: t.name }).collect();
    let active = old.active.and_then(|a| tabs.iter().position(|t| t.id == a));
    Some((tabs, active))
}

fn display_name(name: &str) -> String {
    let parts: Option<(&str, &str)> = name
        .strip_prefix("https://")
        .or_else(|| name.strip_prefix("http://"))
        .and_then(|rest| {
            let mut it = rest.splitn(4, '/');
            let host = it.next()?;
            let (owner, repo) = (it.next()?, it.next()?);
            let ok = |p: &str| !p.is_empty() && !p.contains(char::is_whitespace);
            (ok(host) && ok(owner) && ok(repo)).then_some((owner, repo))
        });
    match parts {
        Some((owner, repo)) => format!("{owner} / {repo}"),
        None => name.to_string(),
    }
}

fn looks_like_uuid(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]) && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_hexdigit()))
}

pub fn title(alias: Option<&str>, name: Option<&str>, id: &str, label: &str) -> String {
    let alias = alias.filter(|a| !a.is_empty()).map(|a| format!("@{a}"));
    let trimmed = name.unwrap_or("").trim();
    let name = (!trimmed.is_empty() && trimmed != id && !looks_like_uuid(trimmed)).then(|| display_name(trimmed));
    let parts = match label {
        "alias" => vec![alias.or(name)],
        "title" => vec![name.or(alias)],
        _ => vec![alias, name],
    };
    let title = crate::search::one_line(&parts.into_iter().flatten().collect::<Vec<_>>().join(" "));
    if title.is_empty() { "Untitled conversation".into() } else { title }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub on: bool,
    pub label: String,
}

impl Default for Setting {
    fn default() -> Setting {
        Setting { on: true, label: "alias".into() }
    }
}

pub fn setting(values: &serde_json::Map<String, serde_json::Value>) -> Setting {
    let text = |key: &str| values.get(key).and_then(serde_json::Value::as_str);
    Setting { on: text("titlebar.tabs").is_none_or(|v| v == "sessions"), label: text("titlebar.tabs.label").unwrap_or("alias").to_string() }
}

pub fn capacity(width: f32) -> usize {
    (((width - 40.0) / 170.0).floor() as usize).max(1)
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
