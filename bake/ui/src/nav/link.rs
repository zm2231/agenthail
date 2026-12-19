use super::{Panel, ProjectKey, ProjectView, Route, SlotId, WorkKey};

/// An `agenthail://` link. Most name a route; a project's lead and a session named by id or alias
/// need the catalog before they are one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    Route(Route),
    Lead(ProjectKey),
    Session { reference: String, panel: Option<Panel> },
}

impl Link {
    pub fn parse(url: &str, scheme: &str) -> Option<Link> {
        let (given, rest) = url.split_once("://")?;
        if !given.eq_ignore_ascii_case(scheme) || rest.contains('#') {
            return None;
        }
        let (path, query) = match rest.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (rest, None),
        };
        let (host, tail) = path.split_once('/').unwrap_or((path, ""));
        if host.contains(['@', ':']) {
            return None;
        }
        let mut raw: Vec<&str> = std::iter::once(host).chain(tail.split('/')).collect();
        if raw.first() == Some(&"") {
            raw.remove(0);
        }
        if raw.last() == Some(&"") {
            raw.pop();
        }
        if raw.contains(&"") {
            return None;
        }
        let parts: Vec<String> = raw.into_iter().map(decode).collect::<Option<_>>()?;
        let parts: Vec<&str> = parts.iter().map(|p| p.as_str()).collect();
        let head = parts.first().map(|h| h.to_ascii_lowercase());
        if query.is_some() && head.as_deref() != Some("new") {
            return None;
        }
        let route = |r: Route| Some(Link::Route(r));
        match (head.as_deref(), &parts[parts.len().min(1)..]) {
            (None | Some("open"), []) => route(Route::Home),
            (Some("apps"), []) => route(Route::Apps),
            (Some("new"), []) => route(Route::NewSession { project: new_project(query)? }),
            (Some("project"), [key]) => route(project(key, ProjectView::Overview)?),
            (Some("project"), [key, "lead"]) => Some(Link::Lead(named(key)?)),
            (Some("project"), [key, "decisions"]) => route(project(key, ProjectView::Decisions)?),
            (Some("project"), [key, "work"]) => route(project(key, ProjectView::Work)?),
            (Some("project"), [key, "page", host, ext, name]) => route(project(key, ProjectView::Page(slot(host, ext, name)?))?),
            (Some("work"), [ledger, id]) => route(Route::Work { key: WorkKey::new(named(ledger)?, named(id)?) }),
            (Some("session"), [reference]) => Some(Link::Session { reference: named(reference)?, panel: None }),
            (Some("session"), [reference, "decisions"]) => Some(Link::Session { reference: named(reference)?, panel: Some(Panel::Decisions) }),
            (Some("page"), [host, ext, name]) => route(Route::Page { slot: slot(host, ext, name)? }),
            _ => None,
        }
    }

    pub fn url(&self, scheme: &str) -> String {
        let path = match self {
            Link::Route(route) => return route.url(scheme).unwrap_or_else(|| format!("{scheme}://")),
            Link::Lead(project) => format!("project/{}/lead", enc(project)),
            Link::Session { reference, panel: None } => format!("session/{}", enc(reference)),
            Link::Session { reference, panel: Some(Panel::Decisions) } => format!("session/{}/decisions", enc(reference)),
        };
        format!("{scheme}://{path}")
    }
}

impl Route {
    /// The route's `agenthail://` link. The sessions list has none: it is reached from the sidebar.
    pub fn url(&self, scheme: &str) -> Option<String> {
        let path = match self {
            Route::Home => String::new(),
            Route::Apps => "apps".into(),
            Route::NewSession { project: None } => "new".into(),
            Route::NewSession { project: Some(key) } => format!("new?project={}", enc(key)),
            Route::Project { key, view } => {
                let key = enc(key);
                match view {
                    ProjectView::Overview => format!("project/{key}"),
                    ProjectView::Decisions => format!("project/{key}/decisions"),
                    ProjectView::Work => format!("project/{key}/work"),
                    ProjectView::Page(slot) => format!("project/{key}/page/{}", slot_path(slot)),
                }
            }
            Route::Work { key } => format!("work/{}/{}", enc(&key.ledger), enc(&key.id)),
            Route::Session { id } => format!("session/{}", enc(id)),
            Route::Page { slot } => format!("page/{}", slot_path(slot)),
            Route::Sessions { .. } => return None,
        };
        Some(format!("{scheme}://{path}"))
    }
}

fn named(part: &str) -> Option<String> {
    let part = part.trim();
    (!part.is_empty()).then(|| part.to_string())
}

fn project(key: &str, view: ProjectView) -> Option<Route> {
    Some(Route::Project { key: named(key)?, view })
}

fn slot(host: &str, ext: &str, name: &str) -> Option<SlotId> {
    Some(SlotId { host: named(host)?, ext: named(ext)?, name: named(name)? })
}

fn slot_path(slot: &SlotId) -> String {
    format!("{}/{}/{}", enc(&slot.host), enc(&slot.ext), enc(&slot.name))
}

fn new_project(query: Option<&str>) -> Option<Option<ProjectKey>> {
    let Some(query) = query else { return Some(None) };
    let value = query.strip_prefix("project=")?;
    if value.contains('&') {
        return None;
    }
    Some(Some(named(&decode(&value.replace('+', " "))?)?))
}

fn enc(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for b in part.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'@') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn decode(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}
