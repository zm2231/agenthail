use rune::{El, Tx, col, el, icon, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use rune_theme_opencode::icons;

use feed::brief::Written;
use feed::derive::brief_reply::Reply;
use feed::derive::overview::{changes_since, collapsed, digest_rows};

use agenthail_ui::theme::{self, radius, space, BODY, BODY_STRONG, CAPTION, META};
use super::parts;
use crate::App;
use crate::over::{Happened, Line, Project, ui};

const READ_LINES: usize = 10;
const READ_CHARS: usize = 720;
const SHORT_CAP: usize = 2;
pub const DIGEST: &str = "overview-digest";

pub enum Slot {
    Asking(String),
    Failed(String),
    Written(Written),
    Empty,
}

pub fn slot(s: &App, p: &Project) -> Slot {
    let b = s.ov.inbox.briefs.get(&p.key);
    let reply = crate::over::decisions::brief_reply(s, &p.key);
    let who = super::lead_name(s, p);
    if b.is_some_and(|b| b.asking) {
        return Slot::Asking(format!("Asking {who}…"));
    }
    match reply {
        Some(Reply::Asked(t) | Reply::Working(t)) => Slot::Asking(t),
        Some(Reply::NoReply(reason)) => Slot::Failed(reason),
        replied @ Some(Reply::Replied { .. }) => feed::brief::written(&s.ov.d, b.and_then(|b| b.asked.as_ref()), replied.as_ref()).map_or(Slot::Empty, Slot::Written),
        None => match b.filter(|b| b.failed).and_then(|b| b.notice.clone()) {
            Some(notice) => Slot::Failed(match notice.strip_prefix(crate::over::inbox::COULDNT_ASK) {
                Some(why) => format!("Couldn't ask {who} for a catch-up: {}.", lower_first(why.trim().trim_end_matches('.'))),
                None => notice,
            }),
            None => Slot::Empty,
        },
    }
}

pub fn ask(s: &mut App, project: &str) {
    crate::over::inbox::ask_brief(s, project);
}

fn left_rule(content: El) -> El {
    row().w_full().gap(space::S16).items_stretch().child(el().w(space::S2).fill(theme::ink3())).child(content.grow(1.0).min_w(0.0))
}

fn again_button(label: &str, project: &str, k: &Kit) -> El {
    let key = project.to_string();
    Button::new(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App| ask(s, &key)).build(k).key("catchup-again")
}

fn clamp(markdown: &str) -> Option<String> {
    let lines: Vec<&str> = markdown.lines().collect();
    if lines.len() <= READ_LINES && markdown.chars().count() <= READ_CHARS {
        return None;
    }
    let mut kept = lines.iter().take(READ_LINES).copied().collect::<Vec<_>>().join("\n");
    if kept.chars().count() > READ_CHARS {
        kept = format!("{}…", kept.chars().take(READ_CHARS).collect::<String>().trim_end());
    }
    Some(kept)
}

fn written(s: &App, p: &Project, w: &Written, changes: usize, band: Option<f32>, k: &Kit, main_kit: &Kit) -> El {
    let fold = format!("{}/catchup-all", p.key);
    let open = s.ov.open_lanes.contains(&fold);
    let changed = format!("{changes} change{} since", if changes == 1 { "" } else { "s" });
    let touch = agenthail_ui::form::touch();
    let head = row()
        .w_full()
        .gap(space::S8)
        .items_center()
        .flex_wrap()
        .child(parts::words(format!("{}'s catch-up", w.by), BODY_STRONG, theme::ink(), k))
        .child(parts::words(format!("{}{}", written_ago(&s.ov.d.ago(&w.at)), if touch || changes == 0 { "" } else { " ·" }), META, theme::ink2(), k))
        .children((changes > 0).then(|| parts::text_button(&changed, "catchup-changes".into(), k).ml(if touch { -space::S4 } else { 0.0 }).on_press(|_: &mut App, tx: &mut Tx| tx.scroll_into_view(DIGEST.to_string()))));
    let head = super::beside_clock(band, head);
    if collapsed(s.ov.d.hours(&w.at), changes) {
        return left_rule(col().w_full().gap(space::S8).items_start().child(head).child(again_button("Catch me up again", &p.key, k))).key("catchup-written");
    }
    let cut = clamp(&w.markdown);
    let body = match (&cut, open) {
        (Some(short), false) => short.clone(),
        _ => w.markdown.clone(),
    };
    let mut c = col().w_full().gap(space::S8).items_start().child(head).child(col().w_full().max_w(680.0).child(crate::transcript::markdown(&body, main_kit)));
    if cut.is_some() {
        c = c.child(parts::text_button(if open { "Show less" } else { "Read all" }, "catchup-read-all".into(), k).on_press(move |s: &mut App| toggle(s, &fold)));
    }
    left_rule(c).key("catchup-written")
}

fn written_ago(ago: &str) -> String {
    match ago {
        "" => "written".into(),
        "now" => "written just now".into(),
        a => format!("written {a} ago"),
    }
}

pub fn toggle(s: &mut App, fold: &str) {
    if !s.ov.open_lanes.remove(fold) {
        s.ov.open_lanes.insert(fold.to_string());
    }
}

fn asking(status: &str, band: Option<f32>, k: &Kit) -> El {
    let head = parts::words(status, BODY, theme::ink(), k).wrap().w_full();
    let bars = col().w_full().gap(space::S8).pt(space::S4).children([0.92, 0.8, 0.55].iter().enumerate().map(|(i, f)| row().w_full().max_w(560.0).child(el().key(format!("catchup-skeleton-{i}")).h(space::S12).grow(*f).radius(radius::PILL).fill(theme::raised())).child(el().grow(1.0 - f))));
    left_rule(col().w_full().gap(space::S4).child(super::beside_clock(band, head)).child(bars)).key("catchup-asking")
}

fn lower_first(said: &str) -> String {
    let mut chars = said.chars();
    match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if !second.is_uppercase() => format!("{}{}", first.to_lowercase(), &said[first.len_utf8()..]),
        _ => said.to_string(),
    }
}

fn failed(said: &str, project: &str, k: &Kit) -> El {
    row().key("catchup-failed").w_full().gap(space::S12).items_center().child(parts::words(said, META, theme::fail(), k).wrap().grow(1.0).min_w(0.0)).child(again_button("Try again", project, k))
}

fn glyph(kind: Happened, k: &Kit) -> El {
    let size = k.text_size(14.0);
    let mark = match kind {
        Happened::Waiting => return crate::marks::glyph(crate::marks::Mark::YourMove, k),
        Happened::Failed => return crate::marks::glyph(crate::marks::Mark::Failed, k),
        Happened::Shipped => icon(&icons::CHECK_SMALL, size).color(theme::pass()),
        Happened::Moved => icon(&icons::ARROW_RIGHT, size).color(theme::ink3()),
        Happened::Said => icon(&icons::SPEECH_BUBBLE, size).color(theme::ink3()),
    };
    row().size(size, size).center().child(mark)
}

pub(crate) fn verb(l: &Line) -> String {
    match l.kind {
        Happened::Shipped => "Shipped".into(),
        Happened::Waiting => "Waiting on you".into(),
        Happened::Failed => "Failed".into(),
        Happened::Moved => "Started".into(),
        Happened::Said => format!("{} said", crate::over::ui::short_title(&l.detail, 28)),
    }
}

fn digest_row(s: &App, l: &Line, k: &Kit) -> El {
    let key = format!("digest-{:?}-{}", l.kind, agenthail_ui::rows::target_id(&l.target));
    let ago = s.ov.d.ago(&l.at);
    let shows = (l.kind, &l.target, &l.text, &l.detail, &ago, k.text_size(1.0).to_bits(), agenthail_ui::form::touch());
    agenthail_ui::rows::memo(key.clone(), shows, || {
        let t = l.target.clone();
        row()
            .key(key)
            .w_full()
            .min_h(agenthail_ui::form::target(0.0))
            .py(space::S8)
            .gap(space::S8)
            .px(if agenthail_ui::form::touch() { 0.0 } else { space::S8 })
            .radius(radius::CONTROL)
            .items_center()
            .hover(theme::hover())
            .on_press(move |s: &mut App| crate::over::open_target(s, &t))
            .child(glyph(l.kind, k))
            .child(parts::words(verb(l), BODY, theme::ink2(), k))
            .child({
                let t = parts::words(l.text.clone(), BODY, theme::ink(), k).grow(1.0).min_w(0.0);
                if agenthail_ui::form::touch() { t.wrap().max_lines(2) } else { t.truncate() }
            })
            .child(parts::words(ago.clone(), CAPTION, theme::ink3(), k))
    })
}

fn digest(s: &App, p: &Project, lines: &[Line], since_written: bool, hours: f64, k: &Kit) -> El {
    let fold = format!("{}/digest-all", p.key);
    let open = s.ov.open_lanes.contains(&fold);
    let mut rows = digest_rows(lines, open);
    let short = agenthail_ui::form::short() && lines.len() > SHORT_CAP;
    if short && !open {
        rows.shown.truncate(1);
    }
    let span = if hours >= 48.0 { format!("{}d", (hours / 24.0).round()) } else { format!("{}h", hours.max(1.0).round()) };
    let meta = format!("{span} · {} change{}", lines.len(), if lines.len() == 1 { "" } else { "s" });
    let title = if since_written { "Since it was written" } else { "Since you looked" };
    let more = (short || rows.hidden > 0 || open && lines.len() > feed::derive::overview::DIGEST_CAP).then(|| {
        let label = if open { "Show fewer".to_string() } else { format!("Show all {}", lines.len()) };
        parts::text_button(&label, "digest-show-all".into(), k).on_press(move |s: &mut App| toggle(s, &fold))
    });
    let heading = parts::heading(title, Some(meta), k);
    let (heading, below) = if short { (heading.child(ui::spacer()).children(more), None) } else { (heading.pb(space::S4), more) };
    let rows = rows.shown.iter().map(|l| digest_row(s, l, k));
    col().key(DIGEST).w_full().gap(space::S4).child(heading).children(rows).children(below.map(|b| b.ml(space::S4)))
}

fn brief_el(s: &App, p: &Project, slot: &Slot, lines: &[Line], band: Option<f32>, k: &Kit, main_kit: &Kit) -> Option<El> {
    match slot {
        Slot::Asking(status) => Some(asking(status, band, k)),
        Slot::Failed(said) => Some(super::beside_clock(band, failed(said, &p.key, k))),
        Slot::Written(w) => Some(written(s, p, w, changes_since(lines, &w.at), band, k, main_kit)),
        Slot::Empty => None,
    }
}

fn hours_of(s: &App, p: &Project, slot: &Slot) -> f64 {
    match slot {
        Slot::Written(w) => s.ov.d.hours(&w.at),
        _ => s.ov.d.window(s.ov.looked.get(&p.key).map(String::as_str)),
    }
}

pub fn section(s: &App, p: &Project, loading: bool, k: &Kit, main_kit: &Kit) -> Option<El> {
    let slot = slot(s, p);
    let written = matches!(slot, Slot::Written(_));
    let hours = hours_of(s, p, &slot);
    let lines = s.ov.d.digest(p, hours);
    let brief = brief_el(s, p, &slot, &lines, None, k, main_kit);
    let below = if loading {
        Some(col().w_full().gap(space::S4).child(parts::heading("Since you looked", None, k)).child(parts::skeleton_rows("digest", 4, k)))
    } else if lines.is_empty() && !written {
        None
    } else {
        Some(digest(s, p, &lines, written, hours, k))
    };
    if brief.is_none() && below.is_none() {
        return None;
    }
    Some(col().key("overview-catchup").w_full().gap(space::S24).children(brief).children(below))
}

pub fn brief(s: &App, p: &Project, band: Option<f32>, k: &Kit, main_kit: &Kit) -> Option<El> {
    let slot = slot(s, p);
    let lines = s.ov.d.digest(p, hours_of(s, p, &slot));
    brief_el(s, p, &slot, &lines, band, k, main_kit)
}

fn line_part(label: String, key: &str, k: &Kit) -> El {
    row().key(key.to_string()).min_h(agenthail_ui::form::target(0.0)).gap(space::S4).items_center().radius(radius::CONTROL).hover(theme::hover()).child(parts::words(label, META, theme::ink2(), k))
}

pub fn changed(s: &App, p: &Project, k: &Kit) -> Option<El> {
    let hours = hours_of(s, p, &slot(s, p));
    let lines = s.ov.d.digest(p, hours);
    let shipped = s.ov.d.ledger(&p.key).shipped();
    if shipped == 0 && lines.is_empty() {
        return None;
    }
    let fold = format!("{}/digest-all", p.key);
    let open = s.ov.open_lanes.contains(&fold);
    let mut line = row().key("digest-line").w_full().gap(space::S8).items_center().flex_wrap();
    if shipped > 0 {
        let key = p.key.clone();
        line = line.child(line_part(format!("{shipped} shipped this week →"), "digest-shipped", k).on_press(move |s: &mut App| crate::over::lanes::open(s, &key, Some(3))));
    }
    if !lines.is_empty() {
        let since = if s.ov.looked.contains_key(&p.key) { "since you looked".to_string() } else { format!("in {}h", hours.max(1.0).round()) };
        let label = format!("{} change{} {since}", lines.len(), if lines.len() == 1 { "" } else { "s" });
        let chevron = icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(theme::ink3());
        line = line.child(line_part(label, "digest-changes", k).child(chevron).on_press(move |s: &mut App| toggle(s, &fold)));
    }
    let rows = open.then(|| lines.iter().map(|l| digest_row(s, l, k)).collect::<Vec<_>>()).unwrap_or_default();
    let slack = ((agenthail_ui::form::target(0.0) - k.text(META).line_px()) / 2.0).max(0.0);
    Some(col().key(DIGEST).w_full().gap(space::S4).mt(-slack).mb(if open { 0.0 } else { -slack }).child(line).children(rows))
}
