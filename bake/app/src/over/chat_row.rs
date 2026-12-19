use rune::{Color, El, row, text};
use rune_kit::Kit;

use crate::marks::{self, Mark};
use crate::theme::{self, BODY, CAPTION, META, radius, space};

const SLOT: f32 = 14.0;
const ONE_LINE: f32 = 30.0;
const TWO_LINES: f32 = 44.0;
const NESTED: f32 = 14.0;

pub struct ChatRow {
    pub mark: Option<Mark>,
    pub title: String,
    pub lead: bool,
    pub surface: String,
    pub second: Option<(String, Color)>,
    pub trailing: Option<String>,
    pub marks: Option<El>,
    pub depth: u8,
    pub selected: bool,
}

pub fn lead_pill(k: &Kit) -> El {
    row()
        .h(k.text_size(16.0))
        .px(5.0)
        .radius(radius::PILL)
        .items_center()
        .fill(theme::raised())
        .child(text("Lead".to_string()).font(k.text(rune::TextStyle { weight: 600.0, ..CAPTION })).color(theme::ink2()))
}

pub fn view(r: ChatRow, k: &Kit) -> El {
    let slot = k.text_size(SLOT);
    let state = match r.mark {
        Some(m) => marks::glyph(m, k),
        None => row().size(slot, slot),
    };
    let mut head = row().w_full().gap(space::S8).items_center().child(text(r.title).font(k.text(BODY)).color(theme::ink()).truncate().shrink());
    if r.lead {
        head = head.child(lead_pill(k));
    }
    let tall = r.second.is_some();
    let mut words = rune::col().grow(1.0).shrink().min_w(0.0).gap(space::S2).child(head);
    if let Some((line, color)) = r.second {
        words = words.child(text(line).font(k.text(META)).color(color).truncate());
    }
    let mut out = row()
        .w_full()
        .h(k.text_size(if tall { TWO_LINES } else { ONE_LINE }))
        .gap(space::S8)
        .items_center()
        .pl(space::S8 + NESTED * r.depth as f32)
        .pr(space::S8)
        .radius(radius::CONTROL)
        .child(state)
        .child(words);
    if let Some(t) = r.trailing {
        out = out.child(text(t).font(k.text(CAPTION)).color(theme::ink3()));
    }
    out = out.children(r.marks).child(marks::kind(&r.surface, k));
    if r.selected { out.fill(theme::selected()) } else { out.hover(theme::hover()) }
}
