use super::{Call, Party};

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
        if let Some(label) = self.named(&party.id) {
            return label.to_string();
        }
        let shown = [&party.label, &party.name].into_iter().find(|s| !s.trim().is_empty()).unwrap_or(&party.id);
        crate::search::one_line(shown)
    }

    pub fn route_name(&self) -> Option<String> {
        self.state.as_ref()?.current().map(|t| self.shown(&t))
    }

    pub(super) fn answered(&mut self, asked: &str, id: Option<&str>) {
        let Some(id) = id else { return };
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
        let info = self.state.as_ref().is_some_and(|s| s.message_level.as_deref() == Some("info"));
        Note { text: message.trim().to_string(), error: !info }
    }
}
