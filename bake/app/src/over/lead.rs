use agenthail_ui::theme::space;
use rune::{El, ScrollSpec, col, row, text};
use rune_kit::Kit;

use feed::derive::sessions::live;

use crate::App;
use crate::over::ui::{META, weak};
use crate::ui::chat_look::{COLUMN, COLUMN_PAD};

const CREW_ASKS_MAX: f32 = 420.0;

pub fn project_led_by<'a>(s: &'a App, id: &str) -> Option<&'a str> {
    let id = feed::composer::current(&s.rekeyed, id);
    s.ov.d.projects.iter().find(|p| p.lead.as_deref().is_some_and(|lead| feed::composer::current(&s.rekeyed, lead) == id)).map(|p| p.key.as_str())
}

pub fn part(s: &App, id: &str, k: &Kit) -> Option<El> {
    let key = project_led_by(s, id)?;
    s.ov.d.project(key)?;
    let cards: Vec<El> = if in_panel(s, id) { Vec::new() } else { crate::over::crew_asks(s, key) }.into_iter().map(|d| crate::over::decision_card::placed(crate::over::decisions::ask_card(s, d, k))).collect();
    let asks = (!cards.is_empty()).then(|| col().key("crew-asks").w_full().max_w(COLUMN).max_h(CREW_ASKS_MAX).shrink().scroll(ScrollSpec { stick_bottom: false }).children(cards));
    Some(
        col()
            .w_full()
            .shrink()
            .min_h(0.0)
            .items_center()
            .children(crate::over::decisions::brief_note(s, key, k).map(|n| row().w_full().max_w(COLUMN).px(COLUMN_PAD).pb(space::S8).child(n)))
            .children(asks)
            .children(crew_line(s, id, k)),
    )
}

fn in_panel(s: &App, id: &str) -> bool {
    crate::over::panel::is_open(s) && crate::session(s, id).is_some_and(|x| crate::ui::panel::selected(s, x) == crate::ui::panel_decisions::DECISIONS)
}

fn crew_line(s: &App, lead: &str, k: &Kit) -> Option<El> {
    let x = s.ov.d.session(lead)?;
    let waiting = x.display.label.strip_prefix("Waiting on").map(|who| who.trim().to_string());
    let (label, who, mark) = match waiting {
        Some(who) => ("Waiting on", who, None),
        None => {
            let busy: Vec<String> = s.ov.d.crew(lead).iter().filter(|c| live(c, &s.ov.needs)).map(|c| s.ov.d.title(c)).collect();
            if busy.is_empty() {
                return None;
            }
            ("Crew at work:", busy.join(", "), Some(crate::marks::glyph(crate::marks::Mark::Working, k)))
        }
    };
    Some(
        row()
            .key("lead-line")
            .w_full()
            .max_w(COLUMN)
            .px(COLUMN_PAD)
            .pb(space::S8)
            .gap(space::S8)
            .items_center()
            .children(mark)
            .child(text(label).font(k.text(META)).color(weak(k)))
            .child(text(who).font(k.text(META)).color(agenthail_ui::theme::ink()).truncate().shrink()),
    )
}
