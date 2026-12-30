use rune::{El, KeyEvent, Tx, col, row, text};
use agenthail_ui::menu::{Menu, MenuItem};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};

use feed::catalog::OpenRequest;
use feed::decisions::Decision;
use feed::review::Verdict;

use crate::ui::spot::Spot;
use crate::App;
use agenthail_ui::theme::{BODY, META, READ, TITLE};
use crate::over::{WorkKey, World, inbox, need_acts};
use crate::ui::waiting::{self, Route};

pub const MAX_W: f32 = 760.0;

enum Kind<'a> {
    Question(&'a OpenRequest, Vec<&'a OpenRequest>),
    Review,
    Turn,
}

fn kind<'a>(s: &App, d: &'a Decision) -> Kind<'a> {
    if d.is_review() {
        return Kind::Review;
    }
    let open: Vec<&OpenRequest> = crate::ui::answers::open_of(s, d);
    match waiting::shown_of(s, &d.session_id, &open).filter(|_| d.answerable) {
        Some(request) => Kind::Question(request, open),
        None => Kind::Turn,
    }
}

pub fn asked<'a>(s: &App, d: &'a Decision) -> Option<&'a str> {
    match kind(s, d) {
        Kind::Question(request, _) => Some(&request.id),
        _ => None,
    }
}

pub fn who(w: &World, d: &Decision) -> String {
    w.shown_who(d).unwrap_or_else(|| "A chat".into())
}

pub fn project_name(w: &World, d: &Decision) -> String {
    w.project(&d.project_id).map(|p| p.name.clone()).or_else(|| Some(d.project_name.clone()).filter(|n| !n.is_empty())).unwrap_or_default()
}

fn heading(w: &World, d: &Decision, request: Option<&OpenRequest>) -> String {
    let said = match request {
        Some(request) => waiting::request_heading(request, &who(w, d)),
        None if !d.work_title.is_empty() => d.work_title.clone(),
        None => shortened(d).unwrap_or_else(|| d.reason_text()),
    };
    crate::over::plain(&said)
}

fn shortened(d: &Decision) -> Option<String> {
    feed::derive::stopped::title(&d.reason_text())
}

/// What a decision that was just settled asked, open or not.
pub fn title_was(w: &World, d: &Decision) -> String {
    heading(w, d, d.requests.first().filter(|_| d.answerable && !d.is_review()))
}

pub fn title_of(s: &App, d: &Decision) -> String {
    heading(&s.ov.d, d, crate::ui::answers::open_of(s, d).first().copied().filter(|_| d.answerable && !d.is_review()))
}

fn asks_only(request: &OpenRequest, title: &str) -> bool {
    let plain = |t: &str| crate::over::plain(t).trim().trim_end_matches('?').trim().to_lowercase();
    request.uses_pager() && matches!(request.questions.as_deref(), Some([q]) if plain(&q.question) == plain(title))
}

fn chats(n: usize) -> String {
    if n == 1 { "1 chat".into() } else { format!("{n} chats") }
}

pub fn work_line(d: &Decision) -> Option<String> {
    if !d.covers.is_empty() {
        return None;
    }
    let held = d.holds_up.len();
    if d.work_item.is_empty() {
        return (held > 0).then(|| format!("Holds up {}", chats(held)));
    }
    let item = crate::over::short_id(&d.work_item);
    let said = match held {
        0 => item,
        1 => format!("Holds up {item}"),
        n => format!("Holds up {item} and {}", chats(n)),
    };
    Some(said)
}

fn head(s: &App, d: &Decision, id: &str, switcher: Option<El>, k: &Kit) -> El {
    let project = project_name(&s.ov.d, d);
    let age = s.ov.d.ago(&d.since);
    let host = s.ov.d.shown_host(d);
    let who = feed::derive::on_host(&crate::over::ui::short_title(&who(&s.ov.d, d), 28), &host);
    let (who, project, whole_age) = if agenthail_ui::form::compact() {
        let here = s.route().and_then(|at| at.view()) == Some(agenthail_ui::nav::ProjectView::Decisions);
        let named = [who, project].into_iter().filter(|p| !p.is_empty()).take(if here { 1 } else { 2 }).collect::<Vec<_>>();
        (named.join(" · "), String::new(), true)
    } else {
        (who, project, false)
    };
    let mut facts = row().gap(4.0).items_center().shrink().min_w(0.0).child(text(who).font(k.text(META)).color(agenthail_ui::theme::ink2()).truncate().shrink().min_w(0.0));
    for (part, whole) in [(project, false), (age, whole_age)].into_iter().filter(|(p, _)| !p.is_empty()) {
        let part = text(format!("· {part}")).font(k.text(META)).color(agenthail_ui::theme::ink3());
        facts = facts.child(if whole { part } else { part.truncate().shrink().min_w(0.0) });
    }
    let at = Spot::drawn(s);
    let menu_key = at.key(&menu_key(id));
    let more = IconButton::new(&agenthail_ui::icons::MORE)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .label("Decision actions")
        .on_press({
            let id = id.to_string();
            move |s: &mut App| s.ov.inbox.menu = if std::mem::replace(&mut s.menus.at, at) == at && s.ov.inbox.menu.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) }
        })
        .build(k)
        .key(format!("{menu_key}-trigger"));
    row().w_full().gap(8.0).items_center().child(crate::marks::glyph(crate::marks::Mark::YourMove, k)).child(facts).child(crate::over::ui::spacer()).children(switcher).child(more)
}

fn work_link(s: &App, d: &Decision, k: &Kit) -> Option<El> {
    let mut said = work_line(d)?;
    let key = WorkKey::new(&d.ledger_key, &d.work_item);
    if !d.phase.is_empty() && !d.work_item.is_empty() {
        let labels = s.ov.d.work.get(&key).map(|w| w.labels.as_slice()).unwrap_or_default();
        said = format!("{said} · {}", feed::derive::phase::step_word(&d.phase, "", labels, &s.ov.d.steps_of(&d.ledger_key)));
    }
    let line = text(said).font(k.text(META)).color(agenthail_ui::theme::ink2()).truncate();
    Some(if d.ledger_key.is_empty() || d.work_item.is_empty() { line } else { line.on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::work(key.clone()))) })
}

fn covers(d: &Decision, k: &Kit) -> Option<El> {
    if d.covers.is_empty() {
        return None;
    }
    let mut c = col().w_full().gap(4.0).child(text(format!("Covers {} items", d.covers.len())).font(k.text(META)).color(agenthail_ui::theme::ink2()));
    for item in &d.covers {
        let title = if item.work_title.is_empty() { item.reason_text() } else { item.work_title.clone() };
        c = c.child(text(format!("{} · {}", crate::over::short_id(&item.work_item), crate::over::plain(&title))).font(k.text(META)).color(agenthail_ui::theme::ink2()).truncate());
    }
    Some(c)
}

fn review_body(s: &App, d: &Decision, tag: &str, k: &Kit) -> El {
    let shown = crate::over::decisions::ReviewShown::of(s, d, false);
    let (da, dc) = (d.clone(), d.clone());
    let approve = move |s: &mut App| inbox::review(s, &da, Verdict::Approve, "");
    let changes = move |s: &mut App| inbox::ask_changes(s, &dc);
    let mut c = col().w_full().gap(12.0);
    if let Some(proof) = d.proof_line() {
        c = c.child(text(proof).font(k.text(META)).color(agenthail_ui::theme::ink2()));
    }
    let actions = row().w_full().flex_wrap().gap(8.0).items_center().justify_end();
    let buttons = crate::over::decisions::shown_review_buttons(&shown, ControlSize::Regular, tag, actions, k, approve, changes);
    c.child(crate::ui::answers::saying(s, &[&d.id()], shown.note.as_deref().unwrap_or_default(), true, buttons))
}

fn turn_body(s: &App, d: &Decision, tag: &str, k: &Kit) -> El {
    let mut c = col().w_full().gap(12.0);
    if !d.work_title.is_empty() && !d.reason.is_empty() {
        c = c.child(text(crate::over::plain(&d.reason_text())).font(k.text(READ)).color(agenthail_ui::theme::ink()).wrap().max_w(680.0));
    }
    if need_acts::replies(s, d) {
        return c.child(crate::over::decisions::reply_panel(s, tag, d, &who(&s.ov.d, d), k));
    }
    let session = d.session_id.clone();
    if session.is_empty() {
        return c;
    }
    let open = Button::new("Open chat").variant(ButtonVariant::Neutral).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(session.clone()))).build(k).key(format!("{tag}-open-session"));
    c.child(row().w_full().justify_end().child(open))
}

fn state_lines(s: &App, d: &Decision, k: &Kit) -> Vec<El> {
    let mut out = Vec::new();
    if !d.request_error.is_empty() {
        out.push(text(d.request_error.clone()).font(k.text(META)).color(agenthail_ui::theme::fail()).wrap());
    }
    let st = &s.ov.inbox;
    let named = |note: String| if crate::pairing::on() { note.replace("Agenthail isn't reachable", &format!("{} isn't reachable", crate::pairing::here())).replace("Agenthail didn't answer", &format!("{} didn't answer", crate::pairing::here())) } else { note };
    let said = inbox::note_of(st, d);
    match said.clone().map(named) {
        Some(note) if note.starts_with("Sent, not confirmed") || note.starts_with("Comment sent, not confirmed") || note.starts_with("Fixture mode") => out.push(text(note).font(k.text(META)).color(agenthail_ui::theme::ink2()).wrap()),
        Some(note) => out.push(text(note).font(k.text(META)).color(agenthail_ui::theme::fail()).wrap()),
        None if st.unconfirmed.iter().any(|hold| d.holds(hold)) => out.push(text("Sent, not confirmed".to_string()).font(k.text(META)).color(agenthail_ui::theme::ink2())),
        None => {}
    }
    if let Some(said) = said
        && let Some(line) = out.pop()
    {
        out.push(crate::ui::answers::saying(s, &[&d.id(), &d.session_id], &said, true, line));
    }
    out
}

pub fn card(s: &App, d: &Decision, questions_max: Option<f32>, k: &Kit, main_kit: &Kit) -> El {
    let id = d.id();
    let tag = format!("ask-card-{id}");
    let kind = kind(s, d);
    let title = heading(&s.ov.d, d, if let Kind::Question(request, _) = &kind { Some(*request) } else { None });
    let repeated = matches!(&kind, Kind::Question(request, _) if asks_only(request, &title));
    let switcher = match &kind {
        Kind::Question(request, open) => waiting::switcher(&d.session_id, open, &request.id, k),
        _ => None,
    };
    let mut c = col()
        .key(tag.clone())
        .w_full()
        .max_w(MAX_W)
        .gap(8.0)
        .padding(agenthail_ui::theme::space::S16)
        .radius(agenthail_ui::theme::radius::CARD)
        .fill(agenthail_ui::theme::you_wash())
        .child(head(s, d, &id, switcher, k))
        .children((!repeated).then(|| {
            let full = (!matches!(kind, Kind::Question(..)) && d.work_title.is_empty() && shortened(d).is_some()).then(|| d.reason_text());
            let shown = text(title).font(k.text(TITLE)).color(agenthail_ui::theme::ink()).wrap();
            match full {
                Some(full) => shown.help(full),
                None => shown,
            }
        }))
        .children(work_link(s, d, k))
        .children(covers(d, k));
    let body = match kind {
        Kind::Question(request, _) => {
            let busy = inbox::held(s, d, &request.id);
            waiting::request_body(s, request, Route::Decision(Box::new(d.clone())), busy, questions_max, main_kit)
        }
        Kind::Review => review_body(s, d, &tag, k),
        Kind::Turn => turn_body(s, d, &tag, k),
    };
    c = c.child(col().w_full().pt(4.0).child(body)).children(state_lines(s, d, k));
    let route = Route::Decision(Box::new(d.clone()));
    c.focusable(true).on_press(waiting::put_down_composer).on_key(move |s: &mut App, ev: &KeyEvent, _: &mut Tx| waiting::pager_key(s, ev, &route))
}

pub fn placed(card: El) -> El {
    col().w_full().items_center().px(agenthail_ui::form::gutter(32.0)).pb(12.0).child(card)
}

pub fn answered_line(said: &str, ago: &str, k: &Kit) -> El {
    let line = if ago.is_empty() { said.to_string() } else { format!("{said} · {ago}") };
    row().w_full().max_w(MAX_W).px(agenthail_ui::theme::space::S16).py(8.0).child(text(line).font(k.text(BODY)).color(agenthail_ui::theme::ink3()).truncate())
}

fn menu_key(id: &str) -> String {
    format!("decision-menu-{id}")
}

fn dismiss_label(d: &Decision, held: &std::collections::HashSet<String>) -> String {
    match d.open_dismissals(held).len() {
        n if n > 1 => format!("Dismiss all {n}"),
        _ => "Dismiss".into(),
    }
}

fn listed<'a>(s: &'a App, id: &str) -> Option<&'a Decision> {
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|d| d.id() == id && !crate::ui::answers::over(s, d))
}

pub fn menu_open(s: &App) -> bool {
    s.ov.inbox.menu.as_deref().is_some_and(|id| listed(s, id).is_some())
}

pub fn forget_gone_menu(s: &mut App) -> bool {
    let gone = s.ov.inbox.menu.is_some() && !menu_open(s);
    if gone {
        s.ov.inbox.menu = None;
    }
    gone
}

pub fn menu(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some(id) = s.ov.inbox.menu.as_deref() else { return };
    let Some(d) = listed(s, id) else { return };
    let mut m = Menu::new(s.menus.at.key(&menu_key(id))).title("Decision").open(true).min_width(200.0).on_close(|s: &mut App| s.ov.inbox.menu = None);
    if !d.session_id.is_empty() {
        let session = d.session_id.clone();
        m = m.item(MenuItem::new("Open chat").key("decision-open-session").on_select(move |s: &mut App| {
            s.ov.inbox.menu = None;
            crate::over::nav::go(s, agenthail_ui::nav::Route::session(session.clone()));
        }));
    }
    if !d.work_item.is_empty() && !d.ledger_key.is_empty() {
        let key = WorkKey::new(&d.ledger_key, &d.work_item);
        m = m.item(MenuItem::new("Open work item").key("decision-open-work").on_select(move |s: &mut App| {
            s.ov.inbox.menu = None;
            crate::over::nav::go(s, agenthail_ui::nav::Route::work(key.clone()));
        }));
    }
    if let Some(pr) = d.is_review().then(|| s.ov.d.review_pr(d)).flatten() {
        let label = if pr.number > 0 { format!("Open PR #{}", pr.number) } else { "Open PR".into() };
        let url = pr.url;
        m = m.item(MenuItem::new(label).key("decision-open-pr").on_select(move |s: &mut App| {
            s.ov.inbox.menu = None;
            crate::open_link(&url);
        }));
    }
    if !d.is_review() {
        let blocked = !inbox::dismissable(s, d, None);
        let dd = d.clone();
        m = m.separator().item(MenuItem::new(dismiss_label(d, &crate::ui::answers::undismissable(s, d))).key("decision-dismiss").description("Take it off your list without answering").disabled(blocked).on_select(move |s: &mut App| {
            s.ov.inbox.menu = None;
            inbox::not_now(s, &dd);
        }));
    }
    m.build(k, layer);
}
