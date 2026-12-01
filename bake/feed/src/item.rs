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

const CLI_SENDER: &str = "Agenthail CLI";
const CLI_PREAMBLE: &str = "Sent with agenthail send from outside any session; no one reads replies to it.";

pub fn for_person(text: &str) -> String {
    let Some(mut t) = text.trim_start().strip_prefix(CLI_PREAMBLE).map(str::trim_start) else { return text.to_string() };
    while let Some(rest) = t.strip_prefix("[agenthail]") {
        t = rest.trim_start();
    }
    t.to_string()
}

impl AgentMessage {
    pub fn from_cli(&self) -> bool {
        self.is_incoming() && self.peer.as_deref() == Some(CLI_SENDER)
    }

    pub fn for_person(&self) -> AgentMessage {
        if !self.from_cli() {
            return self.clone();
        }
        AgentMessage { summary: for_person(&self.summary), body: self.body.as_deref().map(for_person), ..self.clone() }
    }

    pub fn is_incoming(&self) -> bool {
        self.direction == "in"
    }

    pub fn is_send(&self) -> bool {
        self.direction == "out" && self.kind == "send"
    }

    pub fn chip(&self) -> String {
        let name = self.peer.clone().filter(|p| !p.is_empty()).unwrap_or_else(|| "another agent".into());
        match &self.channel {
            Some(channel) if self.kind == "peer" && !channel.is_empty() => format!("{name} · #{channel}"),
            _ => name,
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub call_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub body_ref: Option<String>,
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub agent: Option<AgentMessage>,
    #[serde(default)]
    pub attachment: Option<Attachment>,
    #[serde(default)]
    pub files: Vec<AttachedFile>,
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
mod person_tests {
    use super::*;

    #[test]
    fn a_cli_message_leads_with_its_news() {
        let said = "Sent with agenthail send from outside any session; no one reads replies to it. [agenthail] For @v2-voicewin, which already reported: Pull request checks failed";
        assert_eq!(for_person(said), "For @v2-voicewin, which already reported: Pull request checks failed");
        assert_eq!(for_person("Sent with agenthail send from outside any session; no one reads replies to it.\n\nrerun"), "rerun");
        assert_eq!(for_person("Use [agenthail] in a reply"), "Use [agenthail] in a reply");
        assert_eq!(for_person("[agenthail] said by a peer"), "[agenthail] said by a peer");
        let out = AgentMessage { direction: "out".into(), summary: "[agenthail] x".into(), ..Default::default() };
        assert_eq!(out.for_person().summary, "[agenthail] x");
        let cli = AgentMessage { direction: "in".into(), peer: Some("Agenthail CLI".into()), summary: said.into(), ..Default::default() };
        assert_eq!(cli.for_person().summary, "For @v2-voicewin, which already reported: Pull request checks failed");
        let peer = AgentMessage { direction: "in".into(), peer: Some("@builder".into()), summary: said.into(), ..Default::default() };
        assert_eq!(peer.for_person().summary, said, "a peer quoting the routing note keeps its words");
    }
}
