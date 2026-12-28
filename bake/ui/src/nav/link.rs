use super::{CHATS, NEW, Panel, ProjectKey, ProjectView, Route, SlotId, WorkKey};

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
        Link::parse_with(url, scheme, |_| false)
    }

    /// `known` says which addresses other than the ones here name a page.
    pub fn parse_with(url: &str, scheme: &str, known: impl Fn(&Route) -> bool) -> Option<Link> {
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
            (None | Some("open"), []) => route(Route::home()),
            (Some("apps"), []) => route(Route::apps()),
            (Some("new"), []) => route(Route::new_chat(new_project(query)?)),
            (Some("project"), [key]) => route(project(key, ProjectView::Overview)?),
            (Some("project"), [key, "lead"]) => Some(Link::Lead(named(key)?)),
            (Some("project"), [key, "decisions"]) => route(project(key, ProjectView::Decisions)?),
            (Some("project"), [key, "work"]) => route(project(key, ProjectView::Work)?),
            (Some("project"), [key, "page", host, ext, name]) => route(project(key, ProjectView::Page(slot(host, ext, name)?))?),
            (Some("work"), [ledger, id]) => route(Route::work(WorkKey::new(named(ledger)?, named(id)?))),
            (Some("session"), [reference]) => Some(Link::Session { reference: named(reference)?, panel: None }),
            (Some("session"), [reference, "decisions"]) => Some(Link::Session { reference: named(reference)?, panel: Some(Panel::Decisions) }),
            (Some("page"), [host, ext, name]) => route(Route::app_page(slot(host, ext, name)?)),
            (Some(CHATS), []) => route(Route::chats()),
            (Some(kind), rest) => {
                let at = Route::at(kind.to_string(), rest.iter().map(|p| p.to_string()).collect());
                known(&at).then_some(Link::Route(at))
            }
            _ => None,
        }
    }

    pub fn url(&self, scheme: &str) -> String {
        let path = match self {
            Link::Route(route) => return route.url(scheme),
            Link::Lead(project) => format!("project/{}/lead", enc(project)),
            Link::Session { reference, panel: None } => format!("session/{}", enc(reference)),
            Link::Session { reference, panel: Some(Panel::Decisions) } => format!("session/{}/decisions", enc(reference)),
        };
        format!("{scheme}://{path}")
    }
}

impl Route {
    /// The route's `agenthail://` link.
    pub fn url(&self, scheme: &str) -> String {
        if let Some(project) = self.new_chat_project() {
            return format!("{scheme}://{NEW}?project={}", enc(project));
        }
        if *self == Route::home() {
            return format!("{scheme}://");
        }
        let parts = std::iter::once(self.kind()).chain(self.parts().iter().map(String::as_str)).map(enc).collect::<Vec<_>>();
        format!("{scheme}://{}", parts.join("/"))
    }
}

fn named(part: &str) -> Option<String> {
    let part = part.trim();
    (!part.is_empty()).then(|| part.to_string())
}

fn project(key: &str, view: ProjectView) -> Option<Route> {
    Some(Route::project_view(named(key)?, view))
}

fn slot(host: &str, ext: &str, name: &str) -> Option<SlotId> {
    Some(SlotId { host: named(host)?, ext: named(ext)?, name: named(name)? })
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
