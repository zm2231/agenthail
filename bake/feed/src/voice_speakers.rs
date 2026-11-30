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

    pub fn picked(&self) -> &[(String, String)] {
        &self.names
    }

    pub fn note(&self, message: &str) -> Note {
        let message = message.trim();
        let parties: Vec<Party> = self.state.as_ref().map(|s| s.named_parties().filter(|p| !p.name.is_empty()).collect()).unwrap_or_default();
        for (prefix, suffix) in NAMED {
            let Some(named) = message.strip_prefix(prefix).and_then(|m| m.strip_suffix(suffix)) else { continue };
            let known = parties.iter().find_map(|p| {
                let rest = named.strip_prefix(p.name.as_str())?;
                let fits = if prefix.starts_with("Interrupt") { rest.starts_with(" turn ") } else { rest.is_empty() };
                fits.then_some((p, rest))
            });
            if let Some((p, rest)) = known {
                return Note { text: format!("{prefix}{}{rest}{suffix}", self.shown(p)), error: false };
            }
        }
        Note { text: message.to_string(), error: !SAID.contains(&message) }
    }
}
