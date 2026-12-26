mod alerts;
mod apps;
mod computers;
pub mod messages;
mod text_size;

use rune::{El, Icon};
use rune_kit::Kit;

use super::parts::Blocks;
use super::{CLAUDE_TAB, GENERAL_TAB, Prefs, TABS, agents, appearance, handoffs, overview, parts, signin, standing, usage};
use agenthail_ui::icons;
use rune_theme_opencode::icons as kit;

pub const ALERTS: usize = usage::TAB + 1;
pub const TEXT_SIZE: usize = usage::TAB + 2;
pub const COMPUTERS: usize = usage::TAB + 3;

const OWN: [usize; 2] = [ALERTS, TEXT_SIZE];
const ITS: [usize; 4] = [usage::TAB, handoffs::TAB, overview::TAB, COMPUTERS];
pub const ALLOWED: [usize; 5] = [GENERAL_TAB, appearance::TAB, signin::TAB, CLAUDE_TAB, agents::TAB];

pub fn own() -> &'static [usize] {
    &OWN
}

pub fn computers(s: &Prefs) -> Vec<usize> {
    let rest = if standing::paired(s) { &[][..] } else { &ALLOWED[..] };
    [&ITS[..], rest].concat()
}

pub fn listed(s: &Prefs, tab: usize) -> bool {
    OWN.contains(&tab) || computers(s).contains(&tab)
}

pub fn name(tab: usize) -> &'static str {
    match tab {
        ALERTS => "Alerts",
        TEXT_SIZE => "Text size",
        COMPUTERS => "Computers",
        usage::TAB => "Usage",
        handoffs::TAB => "Messages",
        overview::TAB => "Agent apps",
        appearance::TAB => "Colours and background",
        signin::TAB => "Phones and browsers",
        _ => TABS.get(tab).copied().unwrap_or_default(),
    }
}

pub fn title(tab: usize) -> &'static str {
    if tab == appearance::TAB { "Colours" } else { name(tab) }
}

pub fn glyph(tab: usize) -> &'static Icon {
    match tab {
        ALERTS => &kit::NOTIFICATIONS,
        TEXT_SIZE => &kit::OUTLINE_TEXT,
        COMPUTERS => &kit::MONITOR,
        usage::TAB => &icons::GAUGE,
        overview::TAB => &kit::PROVIDERS,
        signin::TAB => &kit::OUTLINE_PAIR,
        _ => super::TAB_ICONS.get(tab).copied().unwrap_or(&icons::GAUGE),
    }
}

pub fn value(s: &Prefs, tab: usize) -> Option<String> {
    match tab {
        ALERTS if crate::alerts::available() => Some(if crate::alerts::shown().on { "On" } else { "Off" }.into()),
        TEXT_SIZE => Some(text_size::percent(crate::ui::text_size::now())),
        handoffs::TAB => s.base.as_ref()?.as_ref().ok().map(|b| b.handoffs.queue.len()).filter(|n| *n > 0).map(|n| n.to_string()),
        _ => None,
    }
}

pub fn spoken(tab: usize, value: &str) -> String {
    if tab == handoffs::TAB { format!("{value} waiting") } else { value.to_string() }
}

pub fn page(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> Blocks {
    match s.tab {
        _ if standing::unread(s) => Blocks::new(None, s.settings.is_none().then(|| parts::reading("settings", k)).into_iter().collect()),
        ALERTS => alerts::page(s, k),
        TEXT_SIZE => text_size::page(s, k),
        COMPUTERS => computers::page(s, k),
        overview::TAB => apps::page(s, k),
        handoffs::TAB => messages::page(s, k),
        usage::TAB => usage::page(s, layer, k),
        _ => super::page(s, layer, k).into(),
    }
}
