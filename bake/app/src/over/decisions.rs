use rune::{El, TextEdit, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, IconButton, IconButtonVariant, Kit};
use rune_theme_opencode::icons;

use feed::decisions::Decision;
use feed::review::{self};

use crate::App;
use crate::over::inbox;
use crate::over::ui::{self, BODY, META, base, strong, weak};

pub fn ask_card(s: &App, d: &Decision, k: &Kit) -> El {
    crate::over::decision_card::card(s, d, Some(crate::ui::waiting::QUESTIONS_MAX), k, k)
}

pub fn reply_panel(s: &App, tag: &str, d: &Decision, who: &str, k: &Kit) -> El {
    let st = &s.ov.inbox;
    let id = d.id();
    let sending = st.replying.contains(&id);
    let empty = TextEdit::new("");
    let edit = st.replies.get(&id).unwrap_or(&empty);
    let ready = !sending && !edit.text.trim().is_empty();
    let (lens, dd, de) = (id.clone(), d.clone(), d.clone());
    let input = text_input(edit, k.text(BODY))
        .key(format!("{tag}-reply"))
        .w_full()
        .min_h(44.0)
        .color(strong(k))
        .placeholder(format!("Answer {who}"), weak(k))
        .on_edit(move |s: &mut App| s.ov.inbox.replies.entry(lens.clone()).or_insert_with(|| TextEdit::new("")))
        .on_submit(move |s: &mut App, _: &mut Tx| inbox::reply(s, &de));
    let field = col().w_full().px(12.0).py(8.0).radius(agenthail_ui::theme::radius::CONTROL).fill(agenthail_ui::theme::raised()).border(1.0, agenthail_ui::theme::line()).child(input);
    let send = Button::new(if sending {
        "Sending…".to_string()
    } else if st.reply_unknown.contains(&id) {
        "Send as new".to_string()
    } else {
        format!("Send to {}", ui::short_title(who, 24))
    }).variant(ButtonVariant::Submit).disabled(!ready).on_press(move |s: &mut App| inbox::reply_as_new(s, &dd)).build(k).key(format!("{tag}-reply-send"));
    let mut c = col().key(format!("decision-reply-{id}")).w_full().gap(8.0);
    if let Some(sent) = st.replied.get(&id) {
        c = c.child(row().gap(6.0).items_center().child(icon(&icons::CIRCLE_CHECK, k.text_size(12.0)).color(agenthail_ui::theme::ink2())).child(text(sent.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2())));
    }
    let note = text("It goes to the session holding the work, as your message.".to_string()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()).wrap().shrink().min_w(0.0);
    c.child(field).child(row().w_full().gap(12.0).items_center().child(note).child(ui::spacer()).child(send))
}

#[derive(Hash)]
pub struct ReviewShown {
    approve: &'static str,
    ready: bool,
    old: bool,
    note: Option<String>,
}

impl ReviewShown {
    pub fn of(s: &App, d: &Decision, show_note: bool) -> ReviewShown {
        let st = &s.ov.inbox;
        let old = review::target(d).is_some() && inbox::outdated(st, d);
        let approve = if st.acting.contains(&d.id()) {
            "Sending…"
        } else if st.unconfirmed.contains(&d.hold_key()) {
            "Sent, not confirmed"
        } else {
            "Approve"
        };
        let note = old.then(review::needs_newer_note).or_else(|| inbox::note_of(st, d).filter(|_| show_note));
        ReviewShown { approve, ready: inbox::reviewable(st, d) && inbox::loaded_current(s, d), old, note }
    }
}

pub fn shown_review_buttons(shown: &ReviewShown, size: ControlSize, key: &str, mut r: El, k: &Kit, approve: impl Fn(&mut App) + 'static, changes: impl Fn(&mut App) + 'static) -> El {
    let mut a = Button::new(shown.approve).variant(ButtonVariant::Submit).control_size(size).disabled(!shown.ready).on_press(approve);
    let mut c = Button::new("Ask for changes").variant(ButtonVariant::Neutral).control_size(size).disabled(!shown.ready).on_press(changes);
    if shown.old {
        a = a.help(review::needs_newer_note());
        c = c.help(review::needs_newer_note());
    }
    if let Some(n) = &shown.note {
        r = r.child(text(n.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::you()).wrap().shrink().min_w(0.0));
    }
    r.child(c.build(k).key(format!("{key}-changes"))).child(a.build(k).key(format!("{key}-approve")))
}

pub fn note_dialog(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some(n) = &s.ov.inbox.note else { return };
    let problem = review::note_problem(&n.text.text);
    let outdated = inbox::note_outdated(&s.ov.inbox, n);
    let input = text_input(&n.text, k.text(BODY))
        .key("review-note-input")
        .label("What it still needs")
        .w_full()
        .min_h(72.0)
        .color(strong(k))
        .placeholder("What should change before you approve?", weak(k))
        .on_edit(|s: &mut App| &mut s.ov.inbox.note.as_mut().expect("the dialog is open").text)
        .on_submit(|s: &mut App, _: &mut Tx| inbox::send_changes(s));
    let field = col().w_full().px(10.0).py(8.0).radius(8.0).fill(k.c.surface_base).border(1.0, ui::rule(k)).child(input);
    let buttons = row()
        .w_full()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.ov.inbox.note = None).build(k).key("review-note-cancel"))
        .child(Button::new("Ask for changes").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).disabled(problem.is_some() || n.gone || outdated).on_press(inbox::send_changes).build(k).key("review-note-send"));
    let mut body = col().w_full().gap(10.0).px(16.0).pb(16.0).child(field);
    let why = if n.gone { Some("This review isn't waiting on you any more, or it was resubmitted, so your note wasn't sent. Copy it if you want to send it to the worker yourself.".to_string()) } else if outdated { Some(review::needs_newer_note()) } else { n.why.clone() };
    if let Some(why) = why {
        body = body.child(text(why).font(k.text(META)).color(ui::needs_color(k)).wrap().w_full());
    }
    let body = body.child(buttons);
    Dialog::new("review-note", format!("Ask for changes to {}", ui::short_title(&crate::over::plain(&n.title), 48)))
        .description("The worker holding it gets your note and the item goes back to them.")
        .open(true)
        .fit()
        .width(460.0)
        .on_close(|s: &mut App| s.ov.inbox.note = None)
        .child(body)
        .build(k, layer);
}

#[derive(Hash)]
pub struct BriefShown {
    asking: bool,
    unknown: bool,
    lead: String,
    notice: Option<(String, bool)>,
    open: Option<String>,
}

pub(crate) fn brief_reply(s: &App, project: &str) -> Option<feed::derive::brief_reply::Reply> {
    let b = s.ov.inbox.briefs.get(project)?;
    let asked = b.asked.as_ref()?;
    Some(b.replied.clone().unwrap_or_else(|| s.ov.d.brief_reply_with(asked, &s.ov.needs)))
}

pub fn brief_shown(s: &App, project: &str) -> BriefShown {
    let b = s.ov.inbox.briefs.get(project);
    let reply = brief_reply(s, project);
    BriefShown {
        asking: b.is_some_and(|b| b.asking),
        unknown: b.is_some_and(|b| b.unknown),
        lead: s.ov.d.project(project).filter(|p| p.lead.is_some()).map(|p| p.lead_name.clone()).unwrap_or_else(|| "the lead".into()),
        notice: match &reply {
            Some(r) => Some((r.text(), false)),
            None => b.and_then(|b| b.notice.clone().map(|n| (n, b.failed))),
        },
        open: b.and_then(|b| b.asked.as_ref()).filter(|_| reply.is_some()).map(|a| a.session.clone()),
    }
}

pub fn brief_label(s: &App, project: &str) -> &'static str {
    let b = s.ov.inbox.briefs.get(project);
    if b.is_some_and(|b| b.asking) {
        "Asking…"
    } else if b.is_some_and(|b| b.unknown) {
        inbox::BRIEF_AS_NEW
    } else {
        "Catch me up"
    }
}

fn brief_help(s: &App, project: &str) -> String {
    let lead = s.ov.d.project(project).filter(|p| p.lead.is_some()).map(|p| p.lead_name.clone()).unwrap_or_else(|| "the lead".into());
    match brief_label(s, project) {
        "Catch me up" => format!("Catch me up: ask {lead} for a brief on everything since you last wrote to this project"),
        inbox::BRIEF_AS_NEW => format!("{}: the last request may not have reached {lead}; this asks for a brief as a new request", inbox::BRIEF_AS_NEW),
        _ => format!("Asking {lead} for a brief…"),
    }
}

fn asking(s: &App, project: &str) -> bool {
    s.ov.inbox.briefs.get(project).is_some_and(|b| b.asking)
}

pub fn brief_button(s: &App, project: &str, k: &Kit) -> El {
    let key = project.to_string();
    Button::new(brief_label(s, project))
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .disabled(asking(s, project))
        .help(brief_help(s, project))
        .on_press(move |s: &mut App| inbox::ask_brief(s, &key))
        .build(k)
        .key(format!("brief-{project}"))
}

pub fn brief_icon(s: &App, project: &str, k: &Kit) -> El {
    let key = project.to_string();
    IconButton::new(&agenthail_ui::icons::MESSAGE)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .disabled(asking(s, project))
        .label(brief_label(s, project))
        .help(brief_help(s, project))
        .on_press(move |s: &mut App| inbox::ask_brief(s, &key))
        .build(k)
        .key(format!("brief-{project}"))
}

pub fn brief_note(s: &App, project: &str, k: &Kit) -> Option<El> {
    let shown = brief_shown(s, project);
    let (note, failed) = shown.notice?;
    let said = text(note).font(k.text(META)).color(if failed { ui::needs_color(k) } else { base(k) }).wrap().shrink().min_w(0.0);
    let Some(lead) = shown.open else { return Some(said) };
    let open = Button::new("Open conversation")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(&lead)))
        .build(k)
        .key(format!("brief-open-{project}"));
    Some(col().w_full().gap(4.0).items_start().key(format!("brief-note-{project}")).child(said).child(open))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brief_control_says_what_pressing_it_does_in_each_state() {
        let mut s = crate::empty(feed::derive::live::Overview::default(), false);
        assert_eq!(brief_label(&s, "p1"), "Catch me up");
        assert!(brief_help(&s, "p1").starts_with("Catch me up: ask the lead for a brief"));
        s.ov.inbox.briefs.entry("p1".into()).or_default().unknown = true;
        assert_eq!(brief_label(&s, "p1"), inbox::BRIEF_AS_NEW);
        assert!(brief_help(&s, "p1").starts_with("Ask again as new: the last request may not have reached the lead"));
        let b = s.ov.inbox.briefs.entry("p1".into()).or_default();
        (b.unknown, b.asking) = (false, true);
        assert_eq!((brief_label(&s, "p1"), brief_help(&s, "p1").as_str()), ("Asking…", "Asking the lead for a brief…"));
    }
}
