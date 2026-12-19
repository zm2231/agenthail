use rune::{El, TextEdit, Tx, col, row, text, text_input};
use agenthail_ui::page::Page;
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};
use rune_theme_opencode::icons;

use crate::over::ui::{self, BODY, BODY_STRONG, META, Room, strong, weak};
use crate::App;

const LEADING_START: &str = "project-leading-start";
const TRAILING_END: &str = "project-trailing-end";
const AVATAR: f32 = 18.0;
const AVATAR_GAP: f32 = 14.0;

fn trailing_key(s: &App, key: &str, room: Room, k: &Kit) -> String {
    let brief = crate::over::decisions::brief_label(s, key);
    let panel = crate::over::panel::shown(s).is_some();
    format!("project-trailing-{room:?}-{:?}-{brief}-{panel}-{}", s.ov.needs_count(), k.text_size(1.0).to_bits())
}

fn room(s: &App, key: &str, name: &str, k: &Kit) -> Room {
    let (Some(start), Some(end)) = (ui::fit_width(s, LEADING_START), ui::fit_width(s, TRAILING_END)) else { return Room::Labels };
    let sep = rune::text::advance("/", k.text(BODY));
    let arrows = crate::over::nav::width(s);
    let shown = rune::text::advance(name, k.text(BODY_STRONG)).min(name_most(s));
    let crumb = rune::text::advance("Projects", k.text(BODY)) + sep + shown + 16.0;
    let title = arrows + AVATAR + AVATAR_GAP + crumb;
    let free = end - start - title.max(k.text_size(ui::TOOLBAR_TITLE_MIN)) - ui::toolbar_fade(k);
    ui::room(s, free, |room| trailing_key(s, key, room, k))
}

fn name_most(s: &App) -> f32 {
    (ui::CRUMB_MAX - crate::over::nav::width(s)).max(0.0)
}

pub(crate) fn page(s: &App, key: &str, overview: bool, body: El, k: &Kit) -> Page {
    let name = s.ov.d.project(key).map(|p| p.name.clone()).unwrap_or_default();
    let room = room(s, key, &name, k);
    let measure = trailing_key(s, key, room, k);
    let brief = if room == Room::Icons { crate::over::decisions::brief_icon(s, key, k) } else { crate::over::decisions::brief_button(s, key, k) };
    let start = if room == Room::Labels { ui::new_session_button(Some(key), k) } else { ui::new_session_icon(Some(key), k) };
    let needs = if room == Room::Icons { ui::needs_count_button(s, k) } else { ui::needs_button(s, k) };
    let trailing = row()
        .key("project-trailing")
        .gap(10.0)
        .items_center()
        .children((!overview).then_some(brief))
        .children((!overview).then_some(start))
        .children((!overview).then(|| crate::over::projects::menu_button(key, k)))
        .children((!overview).then_some(needs))
        .children(crate::over::panel::shown(s).map(|_| crate::over::panel::button(s, k)))
        .on_layout(move |s: &mut App, b: [f32; 4]| {
            ui::keep_width(s, &measure, b[2]);
            ui::keep_width(s, TRAILING_END, b[0] + b[2]);
        });
    if let Some(strip) = crate::ui::tabs::strip(s, k) {
        return Page::new(body).title(crate::over::nav::lead_wide(s, k, strip)).actions(trailing);
    }
    let leading = row()
        .key("project-leading")
        .gap(crate::over::nav::GAP)
        .items_center()
        .shrink()
        .min_w(0.0)
        .children(crate::over::nav::arrows(s, k))
        .child(row().gap(AVATAR_GAP).items_center().shrink().min_w(0.0).child(ui::avatar(&name, k)).child(ui::crumb_within(&[("Projects", false), (&name, true)], name_most(s), k)))
        .on_layout(|s: &mut App, r: [f32; 4]| ui::keep_width(s, LEADING_START, r[0]));
    Page::new(body).title(leading).actions(trailing)
}









pub(crate) fn pending_composer(s: &App, key: &str, lead: &str, pad: f32, k: &Kit) -> El {
    let (to, to2) = (key.to_string(), key.to_string());
    let sending = crate::over::projects::messaging(s, key);
    let empty = TextEdit::new("");
    let draft = s.ov.projects.lead_drafts.get(key).unwrap_or(&empty);
    let edit_key = key.to_string();
    let input = text_input(draft, k.text(BODY.lh(21.0)))
        .key("lead-first-message")
        .label("Message")
        .w_full()
        .min_h(44.0)
        .color(strong(k))
        .placeholder(format!("Tell {lead}…"), weak(k))
        .on_edit(move |s: &mut App| crate::over::projects::lead_draft(s, &edit_key))
        .on_submit(move |s: &mut App, _: &mut Tx| crate::over::projects::message_lead(s, &to));
    let send = IconButton::new(&icons::ARROW_UP).variant(IconButtonVariant::Contrast).label("Send").on_press(move |s: &mut App| crate::over::projects::message_lead(s, &to2)).build(k);
    col()
        .w_full()
        .max_w(620.0)
        .px(pad)
        .child(
            col()
                .w_full()
                .gap(8.0)
                .padding(12.0)
                .radius(14.0)
                .fill(k.c.surface_raised)
                .border(1.0, ui::edge())
                .child(input)
                .child(row().w_full().items_center().child(text(if sending { "Sending…" } else { "The first message starts its conversation" }.to_string()).font(k.text(META)).color(weak(k))).child(ui::spacer()).child(send)),
        )
}

pub(crate) fn composer(s: &App, placeholder: &str, lead: &str, quiet: bool, k: &Kit, main_kit: &Kit) -> El {
    let lead = feed::composer::current(&s.rekeyed, lead);
    if let Some(why) = crate::session(s, lead).and_then(feed::notice::read_only) {
        return col().w_full().max_w(agenthail_ui::page::metrics().column_max).px(28.0).pb(16.0).child(col().w_full().radius(14.0).fill(k.c.surface_raised).border(1.0, ui::edge()).child(crate::ui::session::closed_note(why, k))).on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_composer(r));
    }
    let (to, to2) = (lead.to_string(), lead.to_string());
    let input = crate::ui::paste::field(text_input(&s.composer, k.text(BODY.lh(21.0)))
        .key("composer")
        .label("Message")
        .w_full()
        .min_h(if quiet { 21.0 } else { 44.0 })
        .color(strong(k))
        .placeholder(placeholder.to_string(), weak(k))
        .on_edit(|s: &mut App| &mut s.composer))
        .on_input_key(crate::ui::complete::key)
        .on_submit(move |s: &mut App, tx: &mut Tx| crate::send_to(s, &to, tx));
    let as_note = crate::session(s, lead).is_some_and(|x| x.capabilities.reaches_as_note).then(|| feed::notice::SENDS_AS_NOTE.to_string());
    let moving = crate::session(s, lead).is_some_and(|x| x.moving.is_some());
    let status = moving.then(|| feed::moves::COMPOSER_NOTE.to_string()).or_else(|| crate::composer_note(s, lead)).or(as_note).or_else(|| crate::send_busy(s, lead).map(|b| b.hint().to_string())).unwrap_or_else(|| "Sends as you".into());
    let controls = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .children(crate::ui::attach::button(s, lead, k))
        .children(crate::session(s, lead).and_then(|x| crate::ui::holders::picker(s, x, k)))
        .child(ui::spacer());
    let unsent = s.unsent.has(lead);
    let working = moving || unsent || crate::sending(s, lead) || s.stopping.contains(lead) || crate::send_busy(s, lead).is_some() || crate::busy_delivery(s, lead).is_some() || crate::can_stop(s, lead);
    let resting = quiet && !working;
    let status_text = match crate::composer_note(s, lead).filter(|_| moving) {
        Some(note) => text(status).font(k.text(META)).color(weak(k)).help(note),
        None => text(status).font(k.text(META)).color(weak(k)),
    };
    let (controls, stuck) = if unsent {
        (controls, Some(crate::ui::session::stuck(s, lead, status_text, k).px(0.0).pb(0.0)))
    } else {
        (controls.child(status_text), None)
    };
    let controls = match crate::busy_delivery(s, lead) {
        Some(choice) => {
            let to = lead.to_string();
            controls.child(Button::new(choice.label()).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).build(k).key("busy-delivery").on_press(move |s: &mut App| crate::pick_busy(s, &to, choice.other())))
        }
        None => controls,
    };
    let controls = if crate::can_stop(s, lead) {
        let to = lead.to_string();
        controls.child(Button::new("Stop").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).build(k).key("stop").on_press(move |s: &mut App| crate::stop(s, &to)))
    } else {
        controls
    };
    let lead_session = crate::session(s, lead);
    let send = IconButton::new(&icons::ARROW_UP).variant(IconButtonVariant::Contrast).label("Send").on_press(move |s: &mut App, tx: &mut Tx| crate::ui::complete::submit(s, &to2, tx)).build(k);
    let (input, controls) = if resting {
        (row().w_full().gap(6.0).items_center().child(input.grow(1.0).min_w(0.0)).children(crate::ui::attach::button(s, lead, k)).child(send), None)
    } else {
        (input, Some(controls.child(send)))
    };
    col()
        .w_full()
        .max_w(agenthail_ui::page::metrics().column_max)
        .px(28.0)
        .pb(16.0)
        .on_layout(|s: &mut App, r: [f32; 4]| {
            s.cover.set_composer(r);
            crate::trace::composer(r);
        })
        .children(lead_session.and_then(|x| crate::ui::notice::above(s, x, main_kit)))
        .child(
            col()
                .key("composer-box")
                .w_full()
                .gap(8.0)
                .padding(if resting { 8.0 } else { 12.0 })
                .radius(14.0)
                .fill(k.c.surface_raised)
                .border(1.0, if s.attach.dropping { agenthail_ui::theme::ink() } else { ui::edge() })
                .children(lead_session.and_then(|x| crate::ui::complete::search(s, x, k)))
                .children(lead_session.and_then(|x| crate::ui::complete::menu(s, x, k)))
                .children(crate::ui::attach::chips(s, lead, main_kit))
                .children(crate::ui::paste::editor(s, main_kit))
                .child(input)
                .children(stuck)
                .children(controls),
        )
}
