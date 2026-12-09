use rune_kit::Kit;
use super::*;
use feed::composer::Busy;
use crate::Confirm;

const COMPOSER_BELOW: f32 = 18.0;
const COMPOSER_OVER: f32 = 120.0;
// Taller than the composer's overlap, so the composer covers only conversation, never a waiting card.
const CONVERSATION_MIN: f32 = COMPOSER_OVER + 48.0;
const REFUSED_MAX: f32 = 220.0;

pub(crate) fn header(s: &App, x: &Session, k: &Kit) -> El {
    let (label_value, tone) = x.status(feed::derive::sessions::listed_need(x, &s.ov.needs), s.ov.d.shown);
    let mut chips = row().w_full().flex_wrap().gap(6.0).items_center().child(chip(&icons::FOLDER, x.project_name(), k));
    if let Some(branch) = &x.checkout.branch {
        chips = chips.child(chip(&icons::BRANCH, branch.clone(), k));
    }
    chips = chips.child(chip(&icons::SERVER, x.host.name.clone(), k)).child(chip(&icons::SPARKLES, x.surface.clone(), k));
    if x.checkout.dirty {
        let note = feed::edits::checkout_note(x, &s.sessions).unwrap_or_default();
        chips = chips.child(row().gap(5.0).items_center().px(8.0).py(3.0).radius(7.0).fill(attention().alpha(0.10)).help(note).child(el().size(6.0, 6.0).radius(3.0).fill(attention())).child(text("uncommitted").font(k.text(META)).color(attention())));
    }
    row()
        .w_full()
        .gap(14.0)
        .items_center()
        .px(32.0)
        .pt(22.0)
        .pb(16.0)
        .window_drag()
        .child(avatar_with_state(&x.title(), tone, 40.0))
        .child(
            row()
                .grow(1.0)
                .w(1.0)
                .min_w(0.0)
                .flex_wrap()
                .gap(12.0)
                .items_center()
                .child(col().grow(1.0).w(1.0).min_w(260.0).gap(7.0).child(text(x.title()).font(k.text(HEADING)).color(theme::text()).truncate()).child(chips).child(crate::ui::chips::turn(s, x, k)))
                .child(pill(tone_icon(tone), label_value.clone(), tone_color(tone), k).help(label_value).key("session-status")),
        )
        .child(session_menu::button(x, k))
}

pub(crate) fn composer(s: &App, x: &Session, k: &Kit) -> El {
    let input = super::paste::field(text_input(&s.composer, k.text(BODY))
        .key("composer")
        .w_full()
        .min_h(26.0)
        .color(theme::text())
        .placeholder(format!("Message {}", x.title()), faint())
        .on_edit(|s: &mut App| &mut s.composer))
        .on_input_key(super::complete::key)
        .on_submit(|s: &mut App, tx: &mut Tx| send(s, tx));
    let ready = !s.composer.text.trim().is_empty() || super::attach::has(s, &x.id);
    let send_button = col()
        .key("send")
        .size(30.0, 30.0)
        .radius(15.0)
        .items_center()
        .justify_center()
        .linear_gradient(150.0, [(0.0, if ready { accent() } else { raised() }), (1.0, if ready { accent_deep() } else { raised() })])
        .shadow(2.0, 10.0, if ready { accent().alpha(0.45) } else { Color::TRANSPARENT })
        .press_scale(0.92)
        .motion(SPRING)
        .on_press_tx(|s: &mut App, tx: &mut Tx| {
            if let Some(id) = s.selected.clone() {
                super::complete::submit(s, &id, tx);
            }
        })
        .child(icon(&icons::ARROW_UP, k.text_size(15.0)).color(if ready { theme::on_accent() } else { faint() }));
    let busy = crate::busy_delivery(s, &x.id);
    let unsent = s.unsent.has(&x.id);
    let status = match crate::composer_note(s, &x.id) {
        note if x.moving.is_some() => {
            let moving = text(feed::moves::COMPOSER_NOTE).font(k.text(META)).color(muted()).key("move-note");
            match note {
                Some(note) => moving.help(note),
                None => moving,
            }
        }
        Some(note) => text(note).font(k.text(META)).color(if unsent { attention() } else { muted() }),
        None if x.capabilities.reaches_as_note => text(feed::notice::SENDS_AS_NOTE).font(k.text(META)).color(faint()),
        None => text(crate::send_busy(s, &x.id).map(|b| b.hint()).unwrap_or("Return to send · Shift-Return for a new line")).font(k.text(META)).color(faint()),
    };
    let mut controls = row().w_full().px(10.0).pb(10.0).gap(8.0).items_center().children(super::attach::button(s, &x.id, k)).child(chip(&icons::SPARKLES, x.surface.clone(), k)).children(super::turn_options::chip(s, x, k)).children(super::holders::picker(s, x, k));
    if let Some(choice) = busy {
        let id = x.id.clone();
        controls = controls.child(
            row()
                .key("busy-delivery")
                .gap(5.0)
                .items_center()
                .px(8.0)
                .py(3.0)
                .radius(7.0)
                .fill(wash())
                .hover(crate::theme::ink(0.08))
                .motion(SPRING)
                .on_press(move |s: &mut App| crate::pick_busy(s, &id, choice.other()))
                .child(icon(if choice == Busy::Steer { &icons::BOLT } else { &icons::CLOCK }, k.text_size(12.0)).color(accent()))
                .child(text(choice.label()).font(k.text(META_BOLD)).color(theme::text())),
        );
    }
    let stuck = if unsent {
        Some(stuck(s, &x.id, status, k))
    } else {
        controls = controls.child(status.truncate());
        None
    };
    controls = controls.child(spacer());
    if crate::can_stop(s, &x.id) {
        let id = x.id.clone();
        controls = controls.child(
            col()
                .key("stop")
                .size(30.0, 30.0)
                .radius(15.0)
                .items_center()
                .justify_center()
                .fill(failed().alpha(if s.stopping.contains(&x.id) { 0.35 } else { 0.85 }))
                .press_scale(0.92)
                .motion(SPRING)
                .on_press(move |s: &mut App| crate::stop(s, &id))
                .child(icon(&icons::STOP, k.text_size(13.0)).color(Color::WHITE)),
        );
    }
    let box_el = col()
        .key("composer-box")
        .w_full()
        .max_w(780.0)
        .radius(18.0)
        .backdrop_blur(theme::paint().blur)
        .fill(theme::glass_tint())
        .border(if s.attach.dropping { 1.5 } else { 1.0 }, if s.attach.dropping { accent() } else { theme::line() })
        .shadow(10.0, 34.0, Color::BLACK.alpha(0.45))
        .child(
            col()
                .key("composer-stack")
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: false })
                .children(super::notice::above(s, x, k))
                .children(crate::ui::background::dock(s, x, k))
                .children(crate::ui::queue::dock(s, x, k))
                .children(super::attach::chips(s, &x.id, k).map(|c| col().w_full().px(12.0).pt(10.0).child(c))),
        )
        .children(super::complete::search(s, x, k))
        .children(super::complete::menu(s, x, k))
        .children(super::paste::editor(s, k))
        .child(col().w_full().px(16.0).pt(13.0).pb(4.0).child(input))
        .children(stuck)
        .child(controls.child(send_button))
        .on_layout(|s: &mut App, r: [f32; 4]| {
            s.cover.set_composer(r);
            crate::trace::composer(r);
        });
    let box_el = match s.cover.room(COMPOSER_BELOW) {
        Some(room) => box_el.max_h(room),
        None => box_el,
    };
    col().w_full().items_center().px(28.0).pb(COMPOSER_BELOW).mt(-COMPOSER_OVER).child(box_el)
}

pub(crate) fn counts(diff: &rune_kit::diff::FileDiff) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for hunk in &diff.hunks {
        for line in &hunk.lines {
            match line.kind {
                rune_kit::diff::LineKind::Added => added += 1,
                rune_kit::diff::LineKind::Removed => removed += 1,
                rune_kit::diff::LineKind::Context => {}
            }
        }
    }
    (added, removed)
}

pub(crate) struct FileTotal {
    pub(crate) path: String,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) edits: usize,
}

pub(crate) fn file_totals(s: &App, id: &str) -> Vec<FileTotal> {
    let mut out: Vec<FileTotal> = Vec::new();
    for e in session_edits(s, id) {
        let path = short_path(s, id, &e.path);
        let (a, r) = counts(&rune_kit::diff::FileDiff::from_texts(path.clone(), &e.old, &e.new));
        match out.iter_mut().find(|f| f.path == path) {
            Some(f) => {
                f.added += a;
                f.removed += r;
                f.edits += 1;
            }
            None => out.push(FileTotal { path, added: a, removed: r, edits: 1 }),
        }
    }
    out
}

pub(crate) fn tabs(s: &App, id: &str, k: &Kit) -> El {
    let files = file_totals(s, id).len();
    let tab = |key: &'static str, glyph: &'static Icon, title: String, on: bool| {
        let mut t = row()
            .key(key)
            .gap(6.0)
            .items_center()
            .px(11.0)
            .py(5.0)
            .radius(8.0)
            .motion(SPRING)
            .hover(crate::theme::ink(0.06))
            .child(icon(glyph, k.text_size(13.0)).color(if on { theme::text() } else { faint() }))
            .child(text(title).font(k.text(META_BOLD)).color(if on { theme::text() } else { faint() }));
        if on {
            t = t.fill(crate::theme::ink(0.10)).border(1.0, crate::theme::ink(0.08));
        }
        t
    };
    row()
        .w_full()
        .gap(4.0)
        .flex_wrap()
        .px(28.0)
        .pb(10.0)
        .child(tab("tab-conversation", &icons::MESSAGE, "Conversation".into(), s.tab == Tab::Conversation).on_press(|s: &mut App| s.tab = Tab::Conversation))
        .child(tab("tab-changes", &icons::BRANCH, if files == 0 { "Changes".into() } else { format!("Changes · {files} files") }, s.tab == Tab::Changes).on_press(show_changes))
        .child(spacer())
        .children((s.tab == Tab::Conversation).then(|| focus_switch(k)))
}

fn focus_switch(k: &Kit) -> El {
    let on = transcript::focused();
    let side = |key: &'static str, label: &'static str, chosen: bool, to: bool| {
        let mut t = row().key(key).px(9.0).py(4.0).radius(7.0).role("button").label(label).on_press(move |s: &mut App| transcript::set_focus(s, to)).child(text(label).font(k.text(META_BOLD)).color(if chosen { theme::text() } else { faint() }));
        if chosen {
            t = t.fill(crate::theme::ink(0.10));
        } else {
            t = t.hover(crate::theme::ink(0.06));
        }
        t
    };
    row()
        .key("focus-switch")
        .gap(2.0)
        .padding(2.0)
        .radius(9.0)
        .border(1.0, crate::theme::ink(0.08))
        .help(if on { "Show each turn's tool work where it happened" } else { "Fold each turn's tool work just before its reply" })
        .child(side("focus-on", "Focus", on, true))
        .child(side("focus-off", "Show work", !on, false))
}

pub(crate) fn changes_view(s: &App, id: &str, k: &Kit) -> El {
    if session_edits(s, id).is_empty() {
        let note = session(s, id).and_then(|x| feed::edits::checkout_note(x, &s.sessions)).map(|n| format!("{n} Only edits made in this conversation show here."));
        return col()
            .w_full()
            .grow(1.0)
            .items_center()
            .justify_center()
            .gap(10.0)
            .child(col().size(44.0, 44.0).radius(14.0).items_center().justify_center().fill(wash()).child(icon(&icons::BRANCH, k.text_size(20.0)).color(faint())))
            .child(text("No file edits in this conversation yet").font(k.text(BODY_BOLD)).color(muted()))
            .child(text("Edits the agent makes show here as diffs, newest first.").font(k.text(META)).color(faint()))
            .children(note.map(|n| text(n).font(k.text(META)).color(attention()).key("changes-checkout-note")))
            .child(el().h(80.0));
    }
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(20.0)
        .pt(10.0)
        .pb(s.cover.reserve())
        .on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_view(r))
        .child(rune_kit::diff::DiffView::new(|s: &App| &s.diff, |s: &mut App| &mut s.diff).key("diff").build(s, k))
}

pub(crate) fn waiting_part(s: &App, x: &Session, k: &Kit) -> Option<El> {
    waiting_content(s, x, k).map(card_region)
}

pub(crate) fn card_region(card: El) -> El {
    col().key("card-region").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(card)
}

fn waiting_content(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let open = open_request(s, x).is_some();
    let sent = has_settled(s, x);
    if let Some(stop) = x.limit(s.now).filter(|_| !open) {
        return Some(super::limit::card(s, x, &stop, k));
    }
    let listed = crate::over::need_acts::first_for(s, &x.id).is_some();
    if open || feed::inspect::unreached(x).is_some() || ((x.state(s.ov.d.shown) == State::NeedsYou || listed) && !sent) {
        return Some(waiting_card(s, x, k));
    }
    if !sent {
        return None;
    }
    let request = settled_request(s, x).map(|r| r.id.clone()).unwrap_or_default();
    let in_flight = s.answering.as_deref() == Some(request.as_str());
    let (glyph, label, color) = match (in_flight, s.answer_status.get(&request)) {
        (true, _) => (&icons::CLOCK, "Sending your answer…", muted()),
        (_, Some(status)) if status.starts_with("Sent, not confirmed") => (&icons::CLOCK, "Answer sent, not confirmed yet", attention()),
        _ => (&icons::CHECK_CIRCLE, "Answer sent, waiting for the agent", done()),
    };
    Some(col().w_full().items_center().px(32.0).pb(12.0).child(pill(glyph, label, color, k)))
}

pub(crate) fn session_screen(s: &App, k: &Kit) -> El {
    let Some(id) = s.selected.clone() else { return transcript::loading("Pick a session".into(), k) };
    let refused = refused_replies(s, &id, k);
    let Some(x) = session(s, &id).filter(|x| !x.archived) else {
        let gone = super::gone::screen(s, &id, k);
        return match refused {
            Some(panel) => col().w_full().grow(1.0).h_full().min_h(0.0).child(panel).child(gone),
            None => gone,
        };
    };
    let center = col().grow(1.0).h_full().min_w(0.0).child(header(s, x, k)).children(refused).children(waiting_part(s, x, k));
    let bottom = match feed::notice::read_only(x) {
        Some(why) => read_only(s, x, why, k),
        None => composer(s, x, k),
    };
    let screen = conversation(s, &id, center, k).child(bottom).on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_bottom(r[1] + r[3]));
    if x.read_only || !x.capabilities.send { screen } else { super::attach::drop_target(screen) }
}

pub(crate) fn every_refused_reply(s: &App, k: &Kit) -> Option<El> {
    refused_panel(crate::notify::every_refused(s), k)
}

fn refused_replies(s: &App, id: &str, k: &Kit) -> Option<El> {
    refused_panel(crate::notify::refused(s, id), k)
}

fn refused_panel(rows: Vec<(usize, String)>, k: &Kit) -> Option<El> {
    let list = col().w_full().children(rows.iter().map(|(i, words)| refused_reply(*i, words.clone(), k)));
    (!rows.is_empty()).then(|| col().key("refused-replies").w_full().max_h(REFUSED_MAX).px(32.0).pb(8.0).scroll(ScrollSpec { stick_bottom: false }).child(list))
}

fn refused_reply(index: usize, words: String, k: &Kit) -> El {
    let copy = words.clone();
    let buttons = row()
        .gap(6.0)
        .child(Button::new("Copy").variant(ButtonVariant::Ghost).build(k).key(format!("refused-reply-copy-{index}")).on_press_tx(move |_: &mut App, tx: &mut Tx| tx.copy(copy.clone())))
        .child(Button::new("Dismiss").variant(ButtonVariant::Ghost).build(k).key(format!("refused-reply-dismiss-{index}")).on_press(move |s: &mut App| crate::notify::forget_refused(s, index)));
    col()
        .key(format!("refused-reply-{index}"))
        .w_full()
        .gap(6.0)
        .py(8.0)
        .child(text("Your reply from a notification wasn't sent:").font(k.text(META)).color(attention()))
        .child(text(words).font(k.text(BODY)).wrap())
        .child(buttons)
}

pub(crate) fn closed_note(why: String, k: &Kit) -> El {
    col().w_full().px(15.0).py(13.0).child(text(why).font(k.text(BODY)).color(muted()).wrap())
}

pub(crate) fn read_only(s: &App, x: &Session, why: String, k: &Kit) -> El {
    let notice = col()
        .key("read-only")
        .w_full()
        .max_w(780.0)
        .radius(18.0)
        .backdrop_blur(theme::paint().blur)
        .fill(theme::glass_tint())
        .border(1.0, theme::line())
        .children(crate::ui::background::dock(s, x, k))
        .child(closed_note(why, k))
        .on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_composer(r));
    col().w_full().items_center().px(28.0).pb(COMPOSER_BELOW).mt(-COMPOSER_OVER).child(notice)
}

pub(crate) fn conversation(s: &App, id: &str, center: El, k: &Kit) -> El {
    let center = center.child(tabs(s, id, k)).child(el().w_full().h(1.0).fill(line()).on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_top(r[1] + r[3])));
    let empty = s.panes.get(id).is_none_or(|p| p.blocks.is_empty());
    let body = if s.tab == Tab::Changes && !empty {
        changes_view(s, id, k)
    } else if empty {
        let status = s.panes.get(id).map(|p| p.status.clone()).unwrap_or_default();
        let note = if matches!(status.as_str(), "" | "loading" | "live") { "Loading the transcript…".to_string() } else { status };
        transcript::empty(s, id, note, k)
    } else {
        transcript::view(s, id, k)
    };
    center.child(col().w_full().grow(1.0).min_h(CONVERSATION_MIN).child(body))
}

pub(crate) fn stuck(s: &App, id: &str, status: El, k: &Kit) -> El {
    let status = match crate::confirm_question(s, id) {
        Some(q) => text(q).font(k.text(META_BOLD)).color(theme::text()).key("send-confirm"),
        None => status,
    };
    let actions = stuck_actions(s, id, k);
    col().key(format!("send-stuck-{id}")).w_full().px(10.0).pb(6.0).gap(4.0).child(status.wrap().max_lines(2).w_full()).child(row().w_full().gap(8.0).items_center().flex_wrap().children(actions))
}

fn stuck_actions(s: &App, id: &str, k: &Kit) -> Vec<El> {
    let (again, back, drop, new) = (id.to_string(), id.to_string(), id.to_string(), id.to_string());
    let mut out = Vec::new();
    if crate::unsent_held(s, id) {
        out.push(Button::new(crate::confirm_label(s, id, Confirm::PutBack)).variant(ButtonVariant::Ghost).build(k).key("send-put-back").on_press(move |s: &mut App| crate::put_back_unsent(s, &back)));
    }
    out.push(Button::new(crate::confirm_label(s, id, Confirm::Discard)).variant(ButtonVariant::Ghost).build(k).key("send-dismiss").on_press(move |s: &mut App| crate::dismiss_unsent(s, &drop)));
    if crate::offers_new_send(s, id) {
        out.push(Button::new(crate::confirm_label(s, id, Confirm::SendNew)).variant(ButtonVariant::Ghost).build(k).key("send-new").on_press_tx(move |s: &mut App, tx: &mut Tx| crate::send_as_new(s, &new, tx)));
    }
    if crate::can_retry(s, id) {
        out.push(Button::new("Retry").variant(ButtonVariant::Ghost).icon(&icons::ROTATE).build(k).key("send-retry").on_press_tx(move |s: &mut App, tx: &mut Tx| crate::retry(s, &again, tx)));
    }
    out
}
