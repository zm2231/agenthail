use super::{Call, Line, Party, Role};

const TRANSCRIPT: &str = "thread/realtime/transcript/";
const NAMED: [&str; 6] = ["Voice transferred to ", "Selected ", "Waking up ", "Woke ", "Interrupt requested for ", "Sent to "];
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

    pub(super) fn note_route(&mut self) {
        let Some(state) = &self.state else { return };
        let target = state.target.clone();
        let latest = state.events.iter().filter(|e| e.method.starts_with(TRANSCRIPT)).map(|e| e.sequence).max();
        if latest.is_some() && latest < self.heard_to {
            self.spoken.clear();
            self.heard_to = None;
        }
        let on = |p: &Option<Party>| p.as_ref().map(|p| p.id.clone());
        if self.spoken.last().map(|(_, p)| on(p)) != Some(on(&target)) {
            self.spoken.push((self.heard_to.unwrap_or(i64::MIN), target));
        }
        self.heard_to = self.heard_to.max(latest);
    }

    pub fn lines(&self) -> Vec<Line> {
        let Some(state) = &self.state else { return Vec::new() };
        let mut lines = state.lines();
        for line in lines.iter_mut().filter(|l| l.role == Role::Agent) {
            let by = match self.spoken.iter().rev().find(|(after, _)| line.seq > *after) {
                Some((_, party)) => party.as_ref(),
                None => state.target.as_ref(),
            };
            line.by = by.map(|p| self.shown(p));
        }
        lines
    }

    pub fn note(&self, message: &str) -> Note {
        let message = message.trim();
        let target = self.state.as_ref().and_then(|s| s.target.as_ref());
        for prefix in NAMED {
            let Some(rest) = message.strip_prefix(prefix) else { continue };
            let text = match target.filter(|t| !t.name.is_empty() && rest.starts_with(t.name.as_str())) {
                Some(t) => format!("{prefix}{}{}", self.shown(t), &rest[t.name.len()..]),
                None => message.to_string(),
            };
            return Note { text, error: false };
        }
        Note { text: message.to_string(), error: !SAID.contains(&message) }
    }
}
