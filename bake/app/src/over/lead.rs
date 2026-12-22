use agenthail_ui::theme::{self, radius, space};
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::Kit;

use feed::catalog::Session;
use feed::derive::sessions::live;

use crate::App;
use crate::over::ui::META;

const NAME: rune::TextStyle = rune::TextStyle { weight: 600.0, ..META };
use crate::ui::chat_look::{COLUMN, COLUMN_PAD};

const CREW_ASKS_MAX: f32 = 420.0;
const NAMES_SHOWN: usize = 3;

pub fn project_led_by<'a>(s: &'a App, id: &str) -> Option<&'a str> {
    let id = feed::composer::current(&s.rekeyed, id);
    s.ov.d.projects.iter().find(|p| p.lead.as_deref().is_some_and(|lead| feed::composer::current(&s.rekeyed, lead) == id)).map(|p| p.key.as_str())
}

pub fn part(s: &App, id: &str, k: &Kit) -> Option<El> {
    let key = project_led_by(s, id)?;
    s.ov.d.project(key)?;
    let cards: Vec<El> = if in_panel(s, id) { Vec::new() } else { crate::over::crew_asks(s, key) }.into_iter().map(|d| crate::over::decision_card::placed(crate::over::decisions::ask_card(s, d, k))).collect();
    let asks = (!cards.is_empty()).then(|| col().key("crew-asks").w_full().max_w(COLUMN).max_h(CREW_ASKS_MAX).shrink().scroll(ScrollSpec { stick_bottom: false }).children(cards));
    let note = crate::over::decisions::brief_note(s, key, k).map(|n| row().w_full().max_w(COLUMN).px(COLUMN_PAD).pb(space::S8).child(n));
    (note.is_some() || asks.is_some()).then(|| col().w_full().shrink().min_h(0.0).items_center().children(note).children(asks))
}

fn in_panel(s: &App, id: &str) -> bool {
    crate::over::panel::is_open(s) && crate::session(s, id).is_some_and(|x| crate::ui::panel::selected(s, x) == crate::ui::panel_decisions::DECISIONS)
}

pub fn crew_line(s: &App, id: &str, k: &Kit) -> Option<El> {
    project_led_by(s, id)?;
    let lead = feed::composer::current(&s.rekeyed, id);
    let x = s.ov.d.session(lead)?;
    let crew = s.ov.d.crew(lead);
    let (label, names, moving) = match x.display.label.strip_prefix("Waiting on").map(str::trim) {
        Some("you") => return None,
        Some(who) => ("Waiting on", who.split(", ").filter(|w| !w.is_empty()).map(|w| named(s, &crew, w)).collect::<Vec<_>>(), false),
        None => ("Crew at work:", crew.iter().filter(|c| live(c, &s.ov.needs)).map(|c| (s.ov.d.title(c), Some(c.id.clone()))).collect(), true),
    };
    if names.is_empty() {
        return None;
    }
    let more = names.len().saturating_sub(NAMES_SHOWN);
    let shown = names.len().min(NAMES_SHOWN);
    let line = row()
        .key("lead-line")
        .w_full()
        .max_w(COLUMN)
        .px(COLUMN_PAD)
        .pt(space::S8)
        .pb(space::S8)
        .gap(space::S4)
        .justify_center()
        .items_center()
        .children(moving.then(|| crate::marks::glyph(crate::marks::Mark::Working, k)))
        .child(text(label).font(k.text(META)).color(theme::ink3()))
        .children(names.into_iter().take(NAMES_SHOWN).enumerate().map(|(i, (name, session))| crew_name(name, session, i + 1 < shown, k)))
        .children((more > 0).then(|| text(format!("and {more} more")).font(k.text(META)).color(theme::ink3())));
    Some(line)
}

fn named(s: &App, crew: &[&Session], who: &str) -> (String, Option<String>) {
    let bare = who.trim_start_matches('@');
    let same = |c: &Session| s.ov.d.title(c).trim_start_matches('@') == bare || c.alias.as_deref().is_some_and(|a| a.trim_start_matches('@') == bare);
    let mut found = crew.iter().filter(|c| same(c));
    let only = match (found.next(), found.next()) {
        (Some(c), None) => Some(c.id.clone()),
        _ => None,
    };
    (who.to_string(), only)
}

fn crew_name(name: String, session: Option<String>, comma: bool, k: &Kit) -> El {
    let shown = row()
        .shrink()
        .min_w(0.0)
        .items_center()
        .child(text(name.clone()).font(k.text(NAME)).color(crate::ui::peers::ink(&name)).truncate().shrink().min_w(0.0))
        .children(comma.then(|| text(",").font(k.text(META)).color(theme::ink3())));
    let Some(id) = session else { return shown };
    shown
        .key(format!("lead-line-{id}"))
        .min_h(agenthail_ui::form::target(0.0))
        .radius(radius::CONTROL)
        .role("link")
        .label(format!("Open {name}"))
        .hover(theme::hover())
        .on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(id.clone())))
}
