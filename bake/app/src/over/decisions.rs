use rune::{El, TextEdit, Tx, col, el, icon, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, IconButton, IconButtonVariant, Kit};
use rune_theme_opencode::icons;

use feed::decisions::Decision;
use feed::review::{self, Verdict};

use crate::App;
use agenthail_ui::rows::Part;
use crate::over::inbox;
use crate::ui::waiting::{self, Route};
use crate::over::ui::{self, BODY, BODY_STRONG, META, base, strong, weak};

#[derive(Hash)]
struct Shown {
    who: String,
    host: String,
    project: String,
    since: String,
    acting: bool,
    unconfirmed: bool,
    note: Option<String>,
    review: Option<ReviewShown>,
    pr: Option<(u64, String)>,
    replies: bool,
    not_now: Option<(String, bool)>,
    shift: bool,
    open: bool,
    panel: bool,
}

impl Shown {
    fn of(s: &App, d: &Decision, id: &str, shift: bool) -> Shown {
        let st = &s.ov.inbox;
        let acting = st.acting.contains(id);
        Shown {
            who: s.ov.d.shown_who(d).unwrap_or_else(|| "A session".into()),
            host: s.ov.d.shown_host(d),
            project: s.ov.d.project(&d.project_id).map(|p| p.name.clone()).or_else(|| Some(d.project_name.clone()).filter(|n| !n.is_empty())).unwrap_or_default(),
            since: s.ov.d.ago(&d.since),
            acting,
            unconfirmed: st.unconfirmed.contains(&d.hold_key()),
            note: inbox::note_of(st, d),
            review: d.is_review().then(|| ReviewShown::of(s, d, false)),
            pr: d.is_review().then(|| s.ov.d.review_pr(d)).flatten().map(|p| (p.number, p.url)),
            replies: d.is_parked() && !d.session_id.is_empty() && !crate::closed(s, &d.session_id),
            not_now: (!d.is_review()).then(|| (d.not_now_label(&st.unconfirmed), acting || d.open_dismissals(&st.unconfirmed).is_empty())),
            shift,
            open: st.open.as_deref() == Some(id),
            panel: st.open.as_deref() == Some(id) && crate::over::need_acts::focus_answers(s).as_deref() != Some(id),
        }
    }
}

fn line<'a>(s: &'a App, d: &'a Decision, id: String, shift: bool, k: &'a Kit, main_kit: &'a Kit) -> Part<'a> {
    let shown = Shown::of(s, d, &id, shift);
    if shown.panel {
        return Part::always(format!("decision-{id}"), move || line_of(s, d, &id, &shown, k, main_kit));
    }
    let rev = s.ov.inbox.drawn.borrow_mut().of(&id, d);
    Part::row(format!("decision-{id}"), agenthail_ui::rows::hash(&(rev, &shown)), move || line_of(s, d, &id, &shown, k, main_kit))
}

fn line_of(s: &App, d: &Decision, id: &str, shown: &Shown, k: &Kit, main_kit: &Kit) -> El {
    let (shift, open) = (shown.shift, shown.open);
    let tag = format!("decision-{id}");
    let (who, project) = (&shown.who, &shown.project);
    let mut meta: Vec<String> = vec![feed::derive::on_host(&ui::short_title(who, 28), &shown.host)];
    if !project.is_empty() {
        meta.push(project.clone());
    }
    if !shown.since.is_empty() {
        meta.push(shown.since.clone());
    }
    let title = if d.work_title.is_empty() { d.reason_text() } else { d.work_title.clone() };
    let mut body = col().grow(1.0).shrink().min_w(0.0).gap(4.0).child(text(crate::over::plain(&title)).font(k.text(BODY_STRONG)).color(strong(k)).max_lines(2).wrap());
    if !d.work_title.is_empty() && !d.reason.is_empty() {
        body = body.child(text(crate::over::plain(&d.reason_text())).font(k.text(META)).color(base(k)).max_lines(2).wrap());
    }
    let mut facts = row().gap(8.0).items_center().child(ui::avatar(if project.is_empty() { who } else { project }, k)).child(text(meta.join(" · ")).font(k.text(META)).color(weak(k)).truncate().shrink());
    if !d.holds_up.is_empty() {
        facts = facts.child(text(format!("Holds up {}", d.holds_up.len())).font(k.text(META)).color(ui::needs_color(k)));
    }
    if !d.work_item.is_empty() && d.covers.is_empty() {
        facts = facts.child(ui::id_label(&crate::over::short_id(&d.work_item), k));
    }
    if let Some(p) = d.proof_line() {
        facts = facts.child(text(p).font(k.text(META)).color(weak(k)));
    }
    if !d.covers.is_empty() {
        body = body.child(text(format!("Covers {} items", d.covers.len())).font(k.text(META)).color(base(k)));
        for c in &d.covers {
            let title = if c.work_title.is_empty() { c.reason_text() } else { c.work_title.clone() };
            body = body.child(row().gap(6.0).items_center().child(ui::id_label(&crate::over::short_id(&c.work_item), k)).child(text(crate::over::plain(&title)).font(k.text(META)).color(base(k)).truncate().shrink()));
        }
    }
    for (q, answer) in d.recommended_lines() {
        body = body.child(row().gap(6.0).items_center().child(text(crate::over::plain(&q)).font(k.text(META)).color(base(k)).truncate().shrink()).child(text("→".to_string()).font(k.text(META)).color(weak(k))).child(text(answer).font(k.text(META)).color(strong(k))));
    }
    body = body.child(facts);
    if !d.request_error.is_empty() {
        body = body.child(text(d.request_error.clone()).font(k.text(META)).color(ui::needs_color(k)).wrap());
    }
    if let Some(note) = &shown.note {
        body = body.child(text(note.clone()).font(k.text(META)).color(ui::needs_color(k)).wrap());
    }
    let mut actions = row().w_full().flex_wrap().gap(6.0).items_center();
    if let Some(review) = &shown.review {
        let (da, dc) = (d.clone(), d.clone());
        let approve = move |s: &mut App| inbox::review(s, &da, Verdict::Approve, "");
        let changes = move |s: &mut App| inbox::ask_changes(s, &dc);
        actions = shown_review_buttons(review, ControlSize::Small, &tag, actions, k, approve, changes);
        if let Some((number, url)) = shown.pr.clone() {
            let label = if number > 0 { format!("Open PR #{number}") } else { "Open PR".into() };
            actions = actions.child(Button::new(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut App| crate::open_link(&url)).build(k).key(format!("{tag}-pr")));
        }
    } else if d.recommended().is_some() {
        let dd = d.clone();
        let (acting, unconfirmed) = (shown.acting, shown.unconfirmed);
        let mut accept = Button::new(if acting { "Answering…" } else if unconfirmed { "Sent, not confirmed" } else { "Accept recommended" }).variant(ButtonVariant::Submit).control_size(ControlSize::Small).disabled(acting || unconfirmed).on_press(move |s: &mut App| inbox::accept(s, &dd));
        if shift {
            accept = accept.shortcut("⇧↩");
        }
        actions = actions.child(accept.build(k).key(format!("{tag}-accept")));
    }
    let answers = !d.is_review() && d.answerable && !d.requests.is_empty();
    if answers || shown.replies {
        let dd = d.clone();
        let label = match (open, answers) {
            (true, _) => "Hide",
            (false, true) => "Answer…",
            (false, false) => "Reply…",
        };
        actions = actions.child(Button::new(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App, tx: &mut Tx| inbox::toggle_open(s, &dd, tx)).build(k).key(format!("{tag}-open")));
    }
    let session = d.session_id.clone();
    if !session.is_empty() {
        actions = actions.child(Button::new("Open session").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(&session))).build(k));
    }
    if let Some((label, disabled)) = &shown.not_now {
        let dd = d.clone();
        actions = actions.child(
            Button::new(label.clone())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .disabled(*disabled)
                .help("Take this off Needs you without answering")
                .on_press(move |s: &mut App| inbox::not_now(s, &dd))
                .build(k)
                .key(format!("{tag}-not-now")),
        );
    }
    let head = col().w_full().gap(10.0).child(body).child(actions);
    let mut c = col().key(tag.clone()).w_full().gap(10.0).px(14.0).py(12.0).radius(10.0).child(head);
    if shown.panel && answers {
        c = c.child(answer_panel(s, d, k, main_kit));
    } else if open && shown.replies {
        c = c.child(reply_panel(s, &tag, d, who, k));
    }
    c
}

pub fn answer_panel(s: &App, d: &Decision, k: &Kit, main_kit: &Kit) -> El {
    let open: Vec<&feed::catalog::OpenRequest> = d.requests.iter().collect();
    let Some(request) = waiting::shown_of(s, &d.session_id, &open) else { return el() };
    let busy = inbox::held(s, d, &request.id);
    let who = s.ov.d.shown_who(d).unwrap_or_else(|| "A session".into());
    let head = row().w_full().gap(8.0).items_center().child(text(crate::over::plain(&waiting::request_heading(request, &who))).font(k.text(BODY_STRONG)).color(strong(k)).wrap().grow(1.0).min_w(0.0)).children(waiting::switcher(&d.session_id, &open, &request.id, k));
    let route = Route::Decision(Box::new(d.clone()));
    col()
        .key(format!("decision-answer-{}", d.id()))
        .focusable(true)
        .on_key(move |s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| waiting::pager_key(s, ev, &route))
        .w_full()
        .gap(8.0)
        .pl(4.0)
        .child(head)
        .child(waiting::request_body(s, request, Route::Decision(Box::new(d.clone())), busy, Some(waiting::QUESTIONS_MAX), main_kit))
}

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

pub fn section(s: &App, k: &Kit, main_kit: &Kit) -> El {
    section_part(s, k, main_kit).el()
}

pub fn section_part<'a>(s: &'a App, k: &'a Kit, main_kit: &'a Kit) -> Part<'a> {
    let st = &s.ov.inbox;
    let Some(found) = &st.inbox else {
        st.drawn.borrow_mut().keep(|_| false);
        if !s.ov.needs.is_empty() {
            return Part::row("decisions", (), col);
        }
        let head = Part::row("decisions-head", (), move || ui::section_head("Decisions", None, Some(ui::section_note("from every connected computer", k)), k));
        let note = if s.client.is_some() { "Looking for decisions…" } else { "Decisions show when the app is connected to the daemon." };
        return Part::group("decisions", agenthail_ui::rows::version(note, [&head]), move || col().w_full().gap(6.0).child(head.el()).child(text(note.to_string()).font(k.text(META)).color(weak(k)).wrap()));
    };
    let backed = crate::over::need_acts::backed(s);
    let rest: Vec<&Decision> = found.decisions.iter().filter(|d| !backed.contains(&d.id()) && !crate::over::need_acts::stale(s, d)).collect();
    let notes = found.notes.clone();
    if rest.is_empty() && notes.is_empty() && !s.ov.needs.is_empty() {
        st.drawn.borrow_mut().keep(|id| backed.contains(id));
        return Part::row("decisions", (), col);
    }
    let count = s.ov.counted(rest.len());
    let title = if s.ov.needs.is_empty() { "Decisions" } else { "More decisions" };
    let head = Part::row("decisions-head", (count, title), move || ui::section_head(title, count, Some(ui::section_note("from every connected computer", k)), k));
    let mut list: Vec<Part<'a>> = Vec::new();
    let mut last = "";
    let target = inbox::shift_target(s).map(Decision::id);
    let ids: Vec<String> = rest.iter().map(|d| d.id()).collect();
    for (d, id) in rest.iter().copied().zip(&ids) {
        let group = d.group_title();
        if group != last {
            let n = s.ov.counted(rest.iter().filter(|x| x.group_title() == group).count());
            let first = last.is_empty();
            list.push(Part::row(format!("decisions-group-{group}"), (group, n, first), move || text(n.map_or_else(|| group.to_string(), |n| format!("{group} · {n}"))).font(k.text(META)).color(weak(k)).px(14.0).pt(if first { 6.0 } else { 12.0 }).pb(2.0)));
            last = group;
        }
        list.push(line(s, d, id.clone(), target.as_deref() == Some(id.as_str()), k, main_kit));
    }
    let listed: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    s.ov.inbox.drawn.borrow_mut().keep(|id| listed.contains(id) || backed.contains(id));
    if rest.is_empty() {
        let quiet = found.notes.is_empty() && !found.pending;
        let others = !s.ov.needs.is_empty();
        list.push(Part::row("decisions-none", (quiet, others), move || {
            let said = match (quiet, others) {
                (true, false) => "Nothing needs you.",
                (false, false) => "Nothing needs you on the computers that answered.",
                (true, true) => "Nothing else needs you.",
                (false, true) => "Nothing else needs you on the computers that answered.",
            };
            row().gap(8.0).items_center().px(14.0).py(10.0).child(icon(&icons::CIRCLE_CHECK, k.text_size(14.0)).color(weak(k))).child(text(said.to_string()).font(k.text(BODY)).color(weak(k)))
        }));
    }
    let v = agenthail_ui::rows::version(&notes, list.iter().chain([&head]));
    Part::group("decisions", v, move || {
        let mut c = col().w_full().gap(6.0).child(head.el());
        for n in notes {
            c = c.child(row().w_full().gap(6.0).items_start().child(icon(&icons::INFO, k.text_size(13.0)).color(weak(k))).child(text(n).font(k.text(META)).color(weak(k)).wrap().grow(1.0).min_w(0.0)));
        }
        let mut l = col().w_full().gap(2.0).padding(4.0);
        for p in list {
            l = l.child(p.el());
        }
        c.child(ui::card(l))
    })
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
