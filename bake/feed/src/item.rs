use serde::Deserialize;

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentMessage {
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub peer: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub body: Option<String>,
}

impl AgentMessage {
    pub fn is_incoming(&self) -> bool {
        self.direction == "in"
    }

    pub fn is_send(&self) -> bool {
        self.direction == "out" && self.kind == "send"
    }

    pub fn host(&self) -> Option<&str> {
        self.peer.as_deref()?.split_once("::").map(|(host, _)| host).filter(|h| !h.is_empty())
    }

    pub fn name(&self) -> String {
        let peer = self.peer.as_deref().map(|p| p.split_once("::").map_or(p, |(_, name)| name)).filter(|p| !p.is_empty());
        peer.map_or_else(|| "another agent".to_string(), str::to_string)
    }

    pub fn chip(&self) -> String {
        let name = self.name();
        match &self.channel {
            Some(channel) if self.kind == "peer" && !channel.is_empty() => format!("{name} · #{channel}"),
            _ => name,
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "camelCase")]
pub struct ViewRef {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub version: u64,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(from = "Wire")]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub role: Option<String>,
    pub title: String,
    pub text: String,
    pub timestamp: Option<String>,
    pub call_id: Option<String>,
    pub status: Option<String>,
    pub truncated: bool,
    pub body_ref: Option<String>,
    pub version: u64,
    pub turn_id: Option<String>,
    pub agent: Option<AgentMessage>,
    pub attachment: Option<Attachment>,
    pub files: Vec<AttachedFile>,
    pub view: Option<ViewRef>,
    pub views: Vec<ViewRef>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Wire {
    id: String,
    kind: String,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    call_id: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    body_ref: Option<String>,
    #[serde(default)]
    version: u64,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    agent: Option<AgentMessage>,
    #[serde(default)]
    attachment: Option<Attachment>,
    #[serde(default)]
    files: Vec<AttachedFile>,
    #[serde(default)]
    shown: Option<String>,
    #[serde(default)]
    view: Option<ViewRef>,
    #[serde(default)]
    views: Vec<ViewRef>,
}

impl From<Wire> for Item {
    fn from(w: Wire) -> Item {
        let views: Vec<ViewRef> = w.views.into_iter().filter(|v| !v.name.is_empty()).collect();
        let shown = if views.is_empty() { w.shown.filter(|s| !s.trim().is_empty()) } else { Some(w.shown.unwrap_or_default()) };
        let whole = shown.is_some() && w.kind == "event";
        Item {
            id: w.id,
            kind: w.kind,
            role: w.role,
            title: w.title,
            text: shown.unwrap_or(w.text),
            timestamp: w.timestamp,
            call_id: w.call_id,
            status: w.status,
            truncated: w.truncated && !whole,
            body_ref: w.body_ref.filter(|_| !whole),
            version: w.version,
            turn_id: w.turn_id,
            agent: w.agent,
            attachment: w.attachment,
            files: w.files,
            view: w.view.filter(|v| !v.name.is_empty()),
            views,
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: String,
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub name: Option<String>,
}

impl Attachment {
    pub fn is_image(&self) -> bool {
        self.media_type.starts_with("image/")
    }

    pub fn ratio(&self) -> Option<f32> {
        (self.width > 0 && self.height > 0).then(|| self.width as f32 / self.height as f32)
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AttachedFile {
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub bytes: Option<u64>,
}

impl Item {
    pub fn role_is(&self, role: &str) -> bool {
        self.role.as_deref() == Some(role)
    }

    pub fn is_instructions(&self) -> bool {
        self.kind == "instructions"
            || ((self.kind == "message" || self.kind == "text") && (self.role_is("developer") || self.role_is("system")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_notice_reads_as_the_words_the_daemon_wrote_for_the_person() {
        let notice: Item = serde_json::from_value(json!({"id": "n1", "kind": "event", "text": "[agenthail] @w is waiting on you: pick a name\nAnswer it: agenthail_send {}", "shown": "@w is waiting on you: pick a name", "truncated": true, "bodyRef": "body-1"})).unwrap();
        assert_eq!((notice.text.as_str(), notice.truncated, notice.body_ref), ("@w is waiting on you: pick a name", false, None));
        let said: Item = serde_json::from_value(json!({"id": "m1", "kind": "message", "text": "[agenthail] my own words\nsecond line", "truncated": true, "bodyRef": "b"})).unwrap();
        assert_eq!((said.text.as_str(), said.truncated, said.body_ref.as_deref()), ("[agenthail] my own words\nsecond line", true, Some("b")));
    }

    #[test]
    fn a_long_relay_reads_without_its_tag_and_still_offers_the_rest() {
        let relay: Item = serde_json::from_value(json!({"id": "r1", "kind": "message", "role": "peer", "text": "[agenthail relay hops=1 id=4 turn=t source=@sa] Finished the check.", "shown": "Finished the check.", "truncated": true, "bodyRef": "body-2"})).unwrap();
        assert_eq!((relay.text.as_str(), relay.truncated, relay.body_ref.as_deref()), ("Finished the check.", true, Some("body-2")));
    }
}
