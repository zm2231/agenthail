use agenthail_ui::theme;
use feed::catalog::Named;
use feed::item::AgentMessage;
use rune::{Color, El, col, text};

use crate::App;

#[derive(Clone, Debug, PartialEq)]
pub struct Who {
    pub name: String,
    pub shown: String,
    pub computer: Option<String>,
}

impl Who {
    pub fn initial(&self) -> String {
        self.name.trim_start_matches('@').chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default()
    }

    pub fn hue(&self) -> f32 {
        theme::hue_for(self.name.trim_start_matches('@'))
    }

    pub fn spoken(&self) -> String {
        match &self.computer {
            Some(computer) => format!("{} on {computer}", self.shown),
            None => self.shown.clone(),
        }
    }
}

pub fn who(s: &App, session: &str, agent: &AgentMessage) -> Who {
    Who { name: agent.name(), shown: agent.chip(), computer: agent.host().and_then(|host| elsewhere(s, session, host)) }
}

pub fn stamp<'a>(s: &App, session: &str, entries: impl Iterator<Item = &'a feed::blocks::AgentEntry>) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for entry in entries {
        who(s, session, &entry.agent).computer.hash(&mut h);
    }
    h.finish() as usize
}

fn local(h: &Named) -> bool {
    h.state == "local" || h.id.is_empty()
}

fn elsewhere(s: &App, session: &str, host: &str) -> Option<String> {
    let names = |h: &Named| (!h.id.is_empty() && h.id == host) || (!h.name.is_empty() && h.name == host);
    let found = s.sessions.iter().map(|x| &x.host).find(|h| names(h))?;
    let here = crate::session(s, session).map(|x| &x.host);
    if here.is_some_and(|h| names(h) || (local(h) && local(found))) {
        return None;
    }
    computer_name(found)
}

pub fn computer_name(host: &Named) -> Option<String> {
    let name = if host.display_name.is_empty() { &host.name } else { &host.display_name };
    (!name.trim().is_empty() && name != &host.id).then(|| name.clone())
}

pub fn badge(who: &Who, size: f32) -> El {
    col()
        .size(size, size)
        .radius(size / 2.0)
        .items_center()
        .justify_center()
        .fill(rune::oklch(0.56, 0.13, who.hue()))
        .child(text(who.initial()).font(rune::TextStyle::new(size * 0.5, 700.0)).color(Color::WHITE))
}

pub fn ink(name: &str) -> Color {
    rune::oklch(if theme::paint().dark { 0.78 } else { 0.50 }, 0.12, theme::hue_for(name.trim_start_matches('@')))
}
