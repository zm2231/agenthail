use rune::{El, TextEdit, Tx, col, row, text, text_input};
use agenthail_ui::page::Page;
use rune_kit::Kit;

use crate::over::ui::{self, BODY, META, strong, weak};
use crate::App;

const AVATAR_GAP: f32 = 14.0;
const BELOW: f32 = 16.0;

fn name_most(s: &App) -> f32 {
    (ui::CRUMB_MAX - crate::over::nav::width(s)).max(0.0)
}

pub(crate) fn page(s: &App, key: &str, body: El, k: &Kit) -> Page {
    let name = s.ov.d.project(key).map(|p| p.name.clone()).unwrap_or_default();
    let one_page = agenthail_ui::form::one_page();
    let trailing = row().key("project-trailing").gap(10.0).items_center().children(crate::over::ui::needs_button(s, k).filter(|_| !agenthail_ui::form::touch())).children(crate::over::panel::shown(s).map(|_| crate::over::panel::button(s, k))).children(one_page.then(|| crate::over::projects::menu_button(key, k)));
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
        .child(row().gap(AVATAR_GAP).items_center().shrink().min_w(0.0).child(ui::avatar(&name, k)).child(ui::crumb_within(&[("Projects", false), (&name, true)], name_most(s), k)));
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
        .on_edit(move |s: &mut App| crate::over::projects::lead_draft(s, &edit_key))
        .on_submit(move |s: &mut App, _: &mut Tx| crate::over::projects::message_lead(s, &to));
    let input = crate::ui::composer_fit::finger_sized(input, k.text(BODY.lh(21.0)).line_px(), crate::ui::composer_fit::slot(k));
    let input = crate::ui::composer_fit::hinted(input, draft, format!("Tell {lead}…"), k.text(BODY.lh(21.0)), weak(k), crate::ui::composer_fit::slot(k));
    let send = crate::ui::send_bar::send_disc(!draft.text.trim().is_empty(), k).on_press(move |s: &mut App| crate::over::projects::message_lead(s, &to2));
    col()
        .w_full()
        .max_w(620.0)
        .px(pad)
        .pb(agenthail_ui::form::foot())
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
        return col().w_full().max_w(agenthail_ui::page::metrics().column_max).px(agenthail_ui::form::gutter(28.0)).pb(16.0).child(col().w_full().radius(14.0).fill(k.c.surface_raised).border(1.0, ui::edge()).child(crate::ui::session::closed_note(why, k))).on_layout(|s: &mut App, r: [f32; 4]| s.chat_mut().cover.set_composer(r));
    }
    let to = lead.to_string();
    let pane = s.chat().id;
    let input = crate::ui::paste::field(s, text_input(crate::shell::swipe::draft(s), k.text(BODY.lh(21.0)))
        .key(s.chat().key("composer"))
        .label("Message")
        .w_full()
        .min_h(if quiet { 21.0 } else { 44.0 })
        .color(strong(k))
        .on_edit(move |s: &mut App| s.chats.composer(pane)))
        .on_input_key(crate::ui::chat_pane::keyed(pane, crate::ui::complete::key))
        .on_submit(crate::ui::chat_pane::act(pane, move |s, tx| crate::send_to(s, &to, tx)))
        .chain_on_focus_change(crate::ui::chat_pane::focused(pane));
    let lead_session = crate::session(s, lead);
    let attention = lead_session.and_then(|x| crate::ui::send_bar::attention(s, x, k));
    let (stuck, line) = match (s.unsent.has(lead), attention) {
        (true, attention) => (Some(crate::ui::session::stuck(s, lead, attention.unwrap_or_else(|| text("")), k).px(0.0).pb(0.0)), None),
        (false, attention) => (None, attention.map(|a| a.truncate().shrink().min_w(0.0))),
    };
    let input = crate::ui::composer_fit::finger_sized(input, k.text(BODY.lh(21.0)).line_px(), crate::ui::composer_fit::slot(k));
    let input = crate::ui::composer_fit::hinted(input, crate::shell::swipe::draft(s), placeholder.to_string(), k.text(BODY.lh(21.0)), weak(k), crate::ui::composer_fit::slot(k));
    let send = crate::ui::send_bar::send(s, lead, k);
    let tools = crate::ui::composer_fit::Tools {
        attach: crate::ui::attach::button(s, lead, k),
        stop: crate::ui::send_bar::stop(s, lead, k),
        steer: lead_session.and_then(|x| crate::ui::send_bar::steer(s, x, k)),
        send,
    };
    let (input, tools) = tools.beside(row().key("composer-row").w_full().gap(6.0).items_end(), crate::ui::composer_fit::field(input));
    let input = crate::ui::composer_fit::fit(input, if quiet { 21.0 } else { 44.0 }, 0.0, k);
    let resting = quiet && stuck.is_none() && line.is_none();
    let column = col().w_full().max_w(agenthail_ui::page::metrics().column_max).px(if agenthail_ui::form::compact() { 0.0 } else { 28.0 }).pb(BELOW + agenthail_ui::form::foot());
    crate::shell::swipe::measured(s, column, |s, r| {
        s.chat_mut().cover.set_composer(r);
        crate::trace::composer(r);
    })
        .children(lead_session.and_then(|x| crate::ui::notice::above(s, x, main_kit)))
        .child(crate::ui::composer_fit::capped(
            s,
            col()
                .key("composer-box")
                .w_full()
                .gap(8.0)
                .padding(if resting { 8.0 } else { 12.0 })
                .px(if agenthail_ui::form::touch() { agenthail_ui::theme::space::S16 } else if resting { 8.0 } else { 12.0 })
                .radius(14.0)
                .backdrop_blur(agenthail_ui::theme::paint().blur)
                .fill(agenthail_ui::theme::glass())
                .border(1.0, if s.chat().dropping { agenthail_ui::theme::ink() } else { ui::edge() })
                .children(lead_session.and_then(|x| crate::ui::complete::search(s, x, k)))
                .children(lead_session.and_then(|x| crate::ui::complete::menu(s, x, k)))
                .children(crate::ui::attach::chips(s, lead, main_kit).map(|c| crate::ui::composer_fit::docks(s, "composer-docks", col().w_full().child(c))))
                .children(crate::ui::paste::editor(s, main_kit))
                .child(input)
                .children(tools)
                .children(stuck)
                .children(line),
            BELOW,
            k,
        ))
}
