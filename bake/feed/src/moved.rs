use serde_json::{Map, Value};

const SEPARATOR: &str = "::";
const THIS_COMPUTER: &str = "local";
pub const UNCONFIRMED: &str = "Not confirmed: the phone changed computers before an answer came.";
/// Why, for what says itself that it isn't confirmed.
pub const NO_ANSWER_CAME: &str = "the phone changed computers before an answer came.";

#[derive(Clone, Copy, Debug)]
pub struct Move<'a> {
    pub from: &'a str,
    pub to: &'a str,
}

fn same_everywhere(id: &str) -> bool {
    ["repo:", "shared:"].iter().any(|p| id.len() > p.len() && id.starts_with(p))
}

impl Move<'_> {
    // Must stay the inverse of Qualify and Split in internal/hosts/ref.go.
    pub fn id(&self, id: &str) -> String {
        if id.is_empty() || same_everywhere(id) {
            return id.to_string();
        }
        match id.split_once(SEPARATOR) {
            Some((host, own)) if !own.is_empty() && host.eq_ignore_ascii_case(self.to) => own.to_string(),
            Some(_) => id.to_string(),
            None => format!("{}{SEPARATOR}{id}", self.from),
        }
    }

    pub fn host(&self, host: &str, this: &str) -> String {
        if host == this {
            self.from.to_string()
        } else if host.eq_ignore_ascii_case(self.to) {
            this.to_string()
        } else {
            host.to_string()
        }
    }

    fn slot(&self, entry: &str) -> String {
        match entry.split_once('/') {
            Some((host, rest)) => format!("{}/{rest}", self.host(host, THIS_COMPUTER)),
            None => entry.to_string(),
        }
    }

    fn url(&self, url: &str) -> String {
        let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
        if let Some(project) = rest.strip_prefix("new?project=") {
            return format!("{scheme}://new?project={}", enc(&self.id(&decoded(project))));
        }
        let mut parts: Vec<String> = rest.split('/').map(str::to_string).collect();
        let kind = parts[0].clone();
        let mut set = |at: usize, moved: &dyn Fn(&str) -> String| {
            if let Some(part) = parts.get_mut(at) {
                *part = enc(&moved(&decoded(part)));
            }
        };
        match kind.as_str() {
            "session" | "work" | "changes" | "overview" | "decisions" | "view" => set(1, &|id| self.id(id)),
            "page" => set(1, &|host| self.host(host, THIS_COMPUTER)),
            "project" => {
                set(1, &|id| self.id(id));
                if rest.split('/').nth(2) == Some("page") {
                    set(3, &|host| self.host(host, THIS_COMPUTER));
                }
            }
            _ => {}
        }
        format!("{scheme}://{}", parts.join("/"))
    }

    pub fn layout(&self, mut kept: Value) -> Value {
        for key in ["drafts", "attachments", "stashes", "stashedAttachments", "unsent", "chatPanels", "sidebarGroups", "projectKeys", "leadDrafts"] {
            self.keys(kept.get_mut(key));
        }
        self.keys(kept.pointer_mut("/looked/projects"));
        for unsent in kept.get_mut("unsent").and_then(Value::as_object_mut).into_iter().flat_map(Map::values_mut).flat_map(|list| rows(Some(list))) {
            self.ids(unsent.get_mut("session"));
            if unsent["maybeDelivered"] != false || unsent["unanswered"] == true {
                unsent["unanswered"] = false.into();
                unsent["maybeDelivered"] = true.into();
                unsent["outcomeUnknown"] = true.into();
                unsent["error"] = UNCONFIRMED.into();
            }
        }
        for key in ["queueTaking", "importingFiles", "windows"] {
            for row in rows(kept.get_mut(key)) {
                self.ids(row.get_mut("session"));
            }
        }
        for row in rows(kept.get_mut("queueTaking")) {
            each(row.get_mut("host"), |host| self.host(host, ""));
        }
        for list in ["/backgroundDock/dismissed", "/backgroundDock/open"] {
            for pair in rows(kept.pointer_mut(list)) {
                self.ids(pair.get_mut(0));
            }
        }
        for list in ["/turnNotice/dismissed", "/projectTiles/order", "/projectTiles/pinned"] {
            for id in rows(kept.pointer_mut(list)) {
                self.ids(Some(id));
            }
        }
        for key in ["extensionPins", "panelExtensions"] {
            for id in rows(kept.get_mut(key)) {
                each(Some(id), |id| self.slot(id));
            }
        }
        for host in ["/newChat/launch/host", "/newChat/filled/launch/host", "/newChat/place/host"] {
            each(kept.pointer_mut(host), |host| self.host(host, ""));
        }
        self.ids(kept.pointer_mut("/newChat/existing"));
        if let Some(receipt) = kept.pointer_mut("/newChat/attempt/receipt") {
            *receipt = false.into();
        }
        for tab in rows(kept.pointer_mut("/navTabs/tabs")) {
            each(tab.get_mut("url"), |url| self.url(url));
        }
        kept
    }

    fn ids(&self, value: Option<&mut Value>) {
        each(value, |id| self.id(id));
    }

    fn keys(&self, map: Option<&mut Value>) {
        let Some(map) = map.and_then(Value::as_object_mut) else { return };
        for (id, value) in std::mem::take(map) {
            let id = self.id(&id);
            let value = match map.remove(&id) {
                Some(already) => both(already, value),
                None => value,
            };
            map.insert(id, value);
        }
    }
}

fn enc(part: &str) -> String {
    crate::catalog::enc(part).replace('+', "%20")
}

fn decoded(part: &str) -> String {
    let pair = format!("v={part}");
    url::form_urlencoded::parse(pair.as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
}

fn rows(list: Option<&mut Value>) -> impl Iterator<Item = &mut Value> {
    list.and_then(Value::as_array_mut).into_iter().flatten()
}

fn each(value: Option<&mut Value>, moved: impl Fn(&str) -> String) {
    let Some(value) = value else { return };
    if let Some(text) = value.as_str() {
        *value = moved(text).into();
    }
}

fn both(first: Value, second: Value) -> Value {
    match (first, second) {
        (Value::String(a), Value::String(b)) if a != b && !b.trim().is_empty() => Value::String(crate::draft_import::merged(&a, &b)),
        (Value::Array(mut a), Value::Array(b)) => {
            a.extend(b);
            Value::Array(a)
        }
        (first, _) => first,
    }
}

#[cfg(test)]
#[path = "moved_tests.rs"]
mod tests;
