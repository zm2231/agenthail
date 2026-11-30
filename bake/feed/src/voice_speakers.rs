use super::{Call, Party};

const NAMED: [(&str, &str); 6] = [
    ("Voice transferred to ", "."),
    ("Selected ", " for this voice call."),
    ("Waking up ", "."),
    ("Woke ", " and sent the request."),
    ("Interrupt requested for ", "."),
    ("Sent to ", ". Voice cannot follow this session's reply; read it in the session transcript."),
];
const SAID: [&str; 2] = ["Voice is with the Agenthail orchestrator.", "Creating a new orchestrator conversation."];

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub text: String,
    pub error: bool,
}

impl Call {
    pub fn name(&mut self, route: &str, label: &str) {
        let (route, label) = (route.trim(), crate::search::one_line(label));
        if route.is_empty() || label.trim().is_empty() {
            return;
        }
        self.names.retain(|(r, _)| r != route);
        self.names.push((route.to_string(), label));
    }

    fn named(&self, route: &str) -> Option<&str> {
        self.names.iter().find(|(r, _)| r == route).map(|(_, label)| label.as_str())
    }

    pub fn shown(&self, party: &Party) -> String {
        match self.named(&party.id) {
            Some(label) => label.to_string(),
            None => crate::search::one_line(if party.name.trim().is_empty() { &party.id } else { &party.name }),
        }
    }

    pub fn route_name(&self) -> Option<String> {
        self.state.as_ref()?.target.as_ref().map(|t| self.shown(t))
    }

    pub(super) fn answered(&mut self, asked: &str) {
        let Some(id) = self.state.as_ref().and_then(|s| s.target.as_ref()).map(|t| t.id.clone()) else { return };
        let asked = asked.trim();
        if asked.is_empty() || asked == id {
            return;
        }
        let label = self.named(asked).unwrap_or(asked).to_string();
        self.name(&id, &label);
    }

    pub fn note(&self, message: &str) -> Note {
        let message = message.trim();
        let target = self.state.as_ref().and_then(|s| s.target.as_ref()).filter(|t| !t.name.is_empty());
        for (prefix, suffix) in NAMED {
            let Some(named) = message.strip_prefix(prefix).and_then(|m| m.strip_suffix(suffix)).filter(|m| !m.is_empty()) else { continue };
            let text = match target.and_then(|t| named.strip_prefix(t.name.as_str()).filter(|rest| rest.is_empty() || rest.starts_with(' ')).map(|rest| (t, rest))) {
                Some((t, rest)) => format!("{prefix}{}{rest}{suffix}", self.shown(t)),
                None => message.to_string(),
            };
            return Note { text, error: false };
        }
        Note { text: message.to_string(), error: !SAID.contains(&message) }
    }
}
