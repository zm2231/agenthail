use std::collections::{HashMap, HashSet};

use feed::catalog::OpenRequest;
use feed::request::{Field, Form, PagerKey, Response};
use rune::{Key, KeyEvent};
use rune_kit::{Kit, Switch};

use super::*;

#[derive(Default)]
pub struct Asks {
    pub(crate) quotes: HashMap<String, String>,
    pub(crate) comment_views: HashMap<String, feed::basis::ViewPin>,
    pub(crate) enlarged: Option<(feed::basis::BasisView, crate::views::Key)>,
    shown: HashMap<String, String>,
    step: HashMap<String, usize>,
    forms: HashMap<String, Form>,
    replying: HashSet<String>,
    pub(crate) kept: Vec<super::secret::Kept>,
    /// Comments that may have got there.
    pub(crate) unsettled: Vec<super::answers::Unsettled>,
}

impl Asks {
    pub(crate) fn turn_to(&mut self, asked: &str, step: usize) {
        self.step.insert(asked.to_string(), step);
    }

    #[cfg(test)]
    pub(crate) fn step_of(&self, asked: &str) -> Option<usize> {
        self.step.get(asked).copied()
    }

    /// Its chat has a new id. What the new one has already stays.
    pub(crate) fn rekey(&mut self, moved: &dyn Fn(&str) -> Option<String>) {
        fn moves<V>(map: &mut HashMap<String, V>, moved: &dyn Fn(&str) -> Option<String>) {
            for (old, new) in map.keys().filter_map(|key| Some((key.clone(), moved(key)?))).collect::<Vec<_>>() {
                crate::move_key(map, &old, &new);
            }
        }
        moves(&mut self.quotes, moved);
        moves(&mut self.comment_views, moved);
        moves(&mut self.step, moved);
        moves(&mut self.forms, moved);
        self.replying = self.replying.drain().map(|key| moved(&key).unwrap_or(key)).collect();
        self.kept.iter_mut().for_each(|k| k.asked = moved(&k.asked).unwrap_or_else(|| std::mem::take(&mut k.asked)));
        for u in &mut self.unsettled {
            u.said.words.key = moved(&u.said.words.key).unwrap_or_else(|| std::mem::take(&mut u.said.words.key));
        }
        let mut had = HashSet::new();
        self.kept.retain(|k| had.insert(k.asked.clone()));
    }

    /// Takes along to another computer where each question was, and what's known of what was typed for it.
    pub(crate) fn carry(&mut self, next: &mut Asks, named: &dyn Fn(&str) -> String, chat: &dyn Fn(&str) -> String) {
        next.unsettled = std::mem::take(&mut self.unsettled);
        for words in next.unsettled.iter_mut().map(|u| &mut u.said.words) {
            words.key = named(&words.key);
            words.view.iter_mut().for_each(|view| view.session_id = chat(&view.session_id));
        }
        next.step = self.step.drain().map(|(key, step)| (named(&key), step)).collect();
        next.forms = self.forms.drain().map(|(key, form)| (named(&key), form)).collect();
        next.replying = self.replying.drain().map(|key| named(&key)).collect();
        next.kept = self.kept.drain(..).map(|k| super::secret::Kept { asked: named(&k.asked), ..k }).collect();
    }

    pub(crate) fn show(&mut self, owner: &str, request: &str) {
        self.shown.insert(owner.to_string(), request.to_string());
    }
}

#[derive(Clone)]
pub(crate) enum Route {
    Session(String),
    Decision(Box<feed::decisions::Decision>),
}

impl Route {
    fn answer(&self, s: &mut App, request: &str, response: Response) {
        match self {
            Route::Session(id) => answer_request(s, id, request, response),
            Route::Decision(d) => crate::over::inbox::answer(s, d, request, response),
        }
    }

    /// The question by its chat and its id, which is what everything typed and picked for it is kept by.
    fn asked(&self, s: &App, request: &str) -> String {
        match self {
            Route::Session(id) => super::answers::key(s, id, request),
            Route::Decision(d) => super::answers::key(s, &d.session_id, request),
        }
    }

    fn sending(&self, s: &App, request: &str) -> bool {
        match self {
            Route::Session(id) => super::answers::sending(s, id, request),
            Route::Decision(d) => super::answers::sending(s, &d.session_id, request),
        }
    }
}

pub(crate) struct Choice {
    label: String,
    detail: String,
    recommended: bool,
    request: (String, Vec<String>),
}

pub(crate) fn plain(text: &str, max: usize) -> String {
    let t = text.replace("**", "").replace('`', "");
    if t.chars().count() > max { format!("{}…", t.chars().take(max).collect::<String>()) } else { t }
}

pub(crate) fn recent_answers(s: &App, x: &Session) -> Vec<(String, String)> {
    s.panes.get(&x.id).map(|p| feed::question::open_question(p.transcript.items(), 1)).unwrap_or_default()
}

pub(crate) fn waiting_reason(x: &Session) -> Option<String> {
    let reason = x.attention.as_ref().map(|a| a.reason.trim()).filter(|r| !r.is_empty())?;
    Some(feed::derive::stopped::title(reason).unwrap_or_else(|| reason.to_string()))
}

pub(crate) fn question_in(body: &str) -> Option<String> {
    let paragraphs: Vec<&str> = body.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).collect();
    let pick = paragraphs.iter().rev().find(|p| p.contains('?')).or(paragraphs.last())?;
    Some(plain(pick, 320))
}

pub(crate) fn open_requests<'a>(s: &'a App, x: &Session) -> Vec<&'a OpenRequest> {
    super::answers::open_in(s, &x.id)
}

pub(crate) fn shown_of<'a>(s: &App, owner: &str, open: &[&'a OpenRequest]) -> Option<&'a OpenRequest> {
    let shown = s.asks.shown.get(owner);
    open.iter().find(|r| shown == Some(&r.id)).or(open.first()).copied()
}

pub(crate) fn open_request<'a>(s: &'a App, x: &Session) -> Option<&'a OpenRequest> {
    shown_of(s, &x.id, &open_requests(s, x))
}

pub(crate) fn switcher(owner: &str, open: &[&OpenRequest], shown: &str, k: &Kit) -> Option<El> {
    if open.len() < 2 {
        return None;
    }
    let at = open.iter().position(|r| r.id == shown).unwrap_or(0);
    let step = |by: isize, glyph: &'static rune::Icon, key: &str| {
        let target = at.checked_add_signed(by).and_then(|i| open.get(i)).map(|r| r.id.clone());
        let owner = owner.to_string();
        let el = col().key(format!("ask-switch-{key}")).size(k.text_size(22.0), k.text_size(22.0)).radius(6.0).items_center().justify_center().fill(agenthail_ui::theme::tone(0.06)).child(icon(glyph, k.text_size(12.0)).color(if target.is_some() { theme::ink() } else { ink3() }));
        match target {
            Some(id) => el.hover(agenthail_ui::theme::tone(0.12)).on_press(move |s: &mut App| {
                s.asks.shown.insert(owner.clone(), id.clone());
            }),
            None => el.opacity(0.5),
        }
    };
    Some(row().key("ask-switcher").gap(6.0).items_center().child(step(-1, &icons::CHEVRON_LEFT, "back")).child(text(format!("{} of {}", at + 1, open.len())).font(k.text(CAPTION)).color(ink2())).child(step(1, &icons::CHEVRON_RIGHT, "next")))
}

fn clock_line(s: &App, request: &OpenRequest, k: &Kit) -> Option<El> {
    let offset = |t: time::OffsetDateTime| rune::time::LocalTime::at(t.unix_timestamp() * 1000).offset;
    request.deadline_label(s.now, super::background::clock(), offset).map(|t| row().key("request-deadline").gap(5.0).items_center().child(icon(&icons::CLOCK, k.text_size(12.0)).color(you())).child(text(t).font(k.text(CAPTION)).color(you())))
}

fn replaced_note(s: &App, request: &OpenRequest, route: &Route, busy: bool, k: &Kit) -> Option<El> {
    if request.replaced_by.is_empty() {
        return None;
    }
    let lead = session(s, &request.replaced_by).map(|x| x.title()).unwrap_or_else(|| crate::over::short_id(&request.replaced_by));
    let mut note = row().key("request-replaced").w_full().gap(10.0).items_center().child(text(format!("From a replaced lead. {lead} leads this project now, so this request no longer needs you.")).font(k.text(META)).color(ink2()).wrap().grow(1.0).min_w(0.0));
    if let Route::Session(owner) = route {
        let (owner, id) = (owner.clone(), request.id.clone());
        let withdraw = Button::new("Withdraw").variant(ButtonVariant::Neutral).build(k).key("request-withdraw");
        note = note.child(if busy { withdraw.opacity(0.5) } else { withdraw.on_press(move |s: &mut App| crate::withdraw_request(s, &owner, &id)) });
    }
    Some(note)
}

pub(crate) fn has_settled(s: &App, x: &Session) -> bool {
    settled_request(s, x).is_some()
}

pub(crate) fn settled_request<'a>(s: &'a App, x: &Session) -> Option<&'a feed::catalog::OpenRequest> {
    let settled = s.requests.get(&x.id)?.iter().filter(|r| super::answers::settled(s, &x.id, &r.id));
    settled.max_by_key(|r| s.settled.get(&super::answers::key(s, &x.id, &r.id)).copied().flatten().map_or((1, None), |at| (0, Some(at))))
}

pub(crate) fn question_context(q: &feed::catalog::RequestQuestion, k: &Kit) -> Option<El> {
    let links: Vec<&feed::catalog::RequestLink> = q.links.iter().filter(|l| l.is_web() && !l.title.trim().is_empty()).collect();
    if q.detail.trim().is_empty() && links.is_empty() {
        return None;
    }
    Some(
        col()
            .w_full()
            .gap(4.0)
            .children((!q.detail.trim().is_empty()).then(|| text(q.detail.trim().to_string()).font(k.text(META)).color(ink2()).wrap()))
            .children((!links.is_empty()).then(|| {
                row().gap(10.0).items_center().children(links.into_iter().enumerate().map(|(i, l)| {
                    let url = l.url.clone();
                    row()
                        .key(format!("link-{i}-{}", l.url))
                        .gap(4.0)
                        .items_center()
                        .child(icon(&icons::ARROW_RIGHT, k.text_size(11.0)).color(ink()))
                        .child(text(l.title.clone()).font(k.text(CAPTION)).color(ink()))
                        .on_press(move |_: &mut App| open_link(&url))
                }))
            })),
    )
}

struct PickState {
    pane: super::chat_pane::Id,
    multi: bool,
    picked: bool,
    recommended: bool,
    busy: bool,
}

fn pick_el(asked: &str, (qi, count): (usize, usize), siblings: Vec<String>, option: &feed::catalog::RequestOption, PickState { pane, multi, picked, recommended, busy }: PickState, k: &Kit) -> El {
    let label = option.label.replace(" (Recommended)", "").replace(" (recommended)", "");
    let mut el = option_row(format!("pick-{}", option.id), picked, label, &option.description, recommended, k);
    if busy {
        return el.opacity(0.5);
    }
    let (request, id) = (asked.to_string(), option.id.clone());
    el = el.on_press(super::chat_pane::act(pane, move |s, tx| {
        put_down_composer(s, tx);
        s.asks.step.insert(request.clone(), if multi || count < 2 { qi } else { qi + 1 });
        let was_typed = super::secret::forget_words(s, &request, qi);
        if was_typed {
            s.picks.entry(request.clone()).or_default().retain(|p| !siblings.contains(p));
        }
        if multi || !s.picks.get(&request).is_some_and(|p| p.contains(&id)) {
            toggle_pick(s, &request, &siblings, &id, multi)
        }
    }));
    el
}

fn option_row(key: String, picked: bool, label: String, detail: &str, recommended: bool, k: &Kit) -> El {
    let size = k.text_size(14.0);
    let mut radio = col().size(size, size).radius(size / 2.0).items_center().justify_center().border(1.5, if picked { agenthail_ui::theme::you() } else { agenthail_ui::theme::ink3() });
    if picked {
        let inner = size * 0.5;
        radio = radio.child(el().size(inner, inner).radius(inner / 2.0).fill(agenthail_ui::theme::you()));
    }
    let pill = recommended.then(|| row().key("recommended").px(5.0).py(1.0).radius(agenthail_ui::theme::radius::PILL).fill(agenthail_ui::theme::raised()).child(text("Recommended").font(k.text(agenthail_ui::theme::CAPTION)).color(agenthail_ui::theme::ink2())));
    let title = row().w_full().flex_wrap().gap(6.0).items_center().child(text(label).font(k.text(BODY)).color(agenthail_ui::theme::ink()).wrap().shrink().min_w(0.0)).children(pill);
    let words = col().grow(1.0).min_w(0.0).gap(2.0).child(title).children((!detail.is_empty()).then(|| text(detail.to_string()).font(k.text(META)).color(agenthail_ui::theme::ink2()).wrap()));
    row()
        .key(key)
        .w_full()
        .min_h(agenthail_ui::form::target(k.text_size(36.0)))
        .gap(10.0)
        .items_center()
        .px(8.0)
        .py(6.0)
        .radius(agenthail_ui::theme::radius::CONTROL)
        .fill(if picked { agenthail_ui::theme::selected() } else { rune::Color::TRANSPARENT })
        .hover(agenthail_ui::theme::hover())
        .child(radio)
        .child(words)
}

fn takes_note(request: &OpenRequest) -> bool {
    request.takes_note() && !request.asks_secret()
}

/// The box for one of a question's parts. Like all of its boxes, it starts with the question's chat and id.
pub(crate) fn typed_key(asked: &str, qi: usize) -> String {
    format!("{asked}|{qi}")
}

/// What a box is called on screen: without its chat, so it keeps the keyboard when the chat gets a new id.
pub(crate) fn on_screen(key: &str) -> &str {
    key.split_once('|').map_or(key, |(_, rest)| rest)
}

pub(crate) type Submit = Box<dyn Fn(&mut App, String)>;

pub(crate) fn own_words(s: &App, key: String, placeholder: &str, submit: Option<Submit>, k: &Kit) -> El {
    let empty = rune::TextEdit::new("");
    let edit = s.typed.get(&key).unwrap_or(&empty);
    let lens = key.clone();
    let input = text_input(edit, k.text(agenthail_ui::theme::BODY))
        .key(s.chat().key(&format!("other-{}", on_screen(&key))))
        .chain_on_focus_change(super::chat_pane::focused(s.chat().id))
        .w_full()
        .px(12.0)
        .py(8.0)
        .radius(agenthail_ui::theme::radius::CONTROL)
        .fill(agenthail_ui::theme::raised())
        .border(1.0, agenthail_ui::theme::line())
        .color(agenthail_ui::theme::ink())
        .placeholder(placeholder.to_string(), agenthail_ui::theme::ink3())
        .on_edit(move |s: &mut App| s.typed.entry(lens.clone()).or_insert_with(|| rune::TextEdit::new("")));
    let Some(send) = submit else { return input };
    let go: std::rc::Rc<dyn Fn(&mut App)> = std::rc::Rc::new(move |s: &mut App| {
        let words = s.typed.get(&key).map(|t| t.text.trim().to_string()).unwrap_or_default();
        if !words.is_empty() {
            send(s, words);
        }
    });
    let enter = go.clone();
    col().w_full().child(input.on_submit(move |s: &mut App, _: &mut Tx| go(s))).on_key_preview(move |s: &mut App, ev: &KeyEvent, _: &mut Tx| {
        let ours = keyboard_return(ev);
        if ours {
            enter(s);
        }
        ours
    })
}

pub(crate) fn forget_picks(s: &mut App, asked: &str) {
    s.picks.remove(asked);
    s.asks.forms.remove(asked);
    s.asks.step.remove(asked);
    s.asks.replying.remove(asked);
}

fn compound_ready(s: &App, asked: &str, request: &OpenRequest) -> bool {
    let picks = s.picks.get(asked);
    let picked = |q: &feed::catalog::RequestQuestion| q.options.iter().any(|o| picks.is_some_and(|p| p.contains(&o.id)));
    request.questions.as_ref().is_some_and(|all| !all.is_empty() && all.iter().enumerate().all(|(qi, q)| super::secret::has_words(s, asked, request, qi, q) || picked(q)))
}

pub(crate) fn compound_answer(s: &App, asked: &str, request: &OpenRequest) -> Option<Response> {
    if !compound_ready(s, asked, request) {
        return None;
    }
    let questions = request.questions.as_deref().unwrap_or_default();
    let mut chosen: Vec<String> = s.picks.get(asked).into_iter().flatten().filter(|p| questions.iter().any(|q| q.options.iter().any(|o| &o.id == *p))).cloned().collect();
    let mut answers = std::collections::BTreeMap::new();
    for (qi, q) in questions.iter().enumerate() {
        if let Some(own) = super::secret::words(s, asked, request, qi, q) {
            chosen.retain(|p| !q.options.iter().any(|o| &o.id == p));
            answers.insert(q.question.clone(), own);
        }
    }
    let note = if takes_note(request) { s.typed.get(&format!("{asked}|note")).map(|t| t.text.trim().to_string()).unwrap_or_default() } else { String::new() };
    Some(Response { message: note, ..Response::picks(chosen, answers) })
}

fn compound_el(s: &App, request: &OpenRequest, route: &Route, busy: bool, k: &Kit) -> El {
    let asked = &route.asked(s, &request.id);
    let picks = s.picks.get(asked).cloned().unwrap_or_default();
    let questions = request.questions.clone().unwrap_or_default();
    let step = s.asks.step.get(asked).copied().unwrap_or(0);
    let reviewing = questions.len() > 1 && step >= questions.len();
    let mut list = col().w_full().gap(12.0).pt(4.0);
    for (qi, q) in questions.iter().enumerate() {
        let key = typed_key(asked, qi);
        let siblings: Vec<String> = q.options.iter().map(|o| o.id.clone()).collect();
        let hint = (!q.options.is_empty()).then_some(if q.multi_select { "Pick any" } else { "Pick one" });
        let current = questions.len() > 1 && qi == step;
        let (rid, at) = (asked.clone(), qi);
        list = list.child(
            col()
                .key(format!("question-{}", on_screen(&key)))
                .w_full()
                .gap(6.0)
                .px(if questions.len() > 1 { 10.0 } else { 0.0 })
                .py(if questions.len() > 1 { 8.0 } else { 0.0 })
                .radius(12.0)
                .border(1.0, if current { you().alpha(0.45) } else { rune::Color::TRANSPARENT })
                .on_press(super::chat_pane::act(s.chat().id, move |s, tx| {
                    put_down_composer(s, tx);
                    s.asks.step.insert(rid.clone(), at);
                }))
                .child(row().w_full().gap(8.0).items_start().children((questions.len() > 1).then(|| text(format!("{}/{}", qi + 1, questions.len())).font(k.text(CAPTION)).color(if current { you() } else { ink3() }))).child(text(q.question.clone()).font(k.text(BODY_STRONG)).color(theme::ink()).wrap().grow(1.0).shrink()).children(hint.map(|h| text(h).font(k.text(META)).color(ink3()))))
                .children(question_context(q, k))
                .children(q.options.iter().enumerate().map(|(i, o)| {
                    let recommended = feed::catalog::suggests(q.suggested, i, &o.label);
                    pick_el(asked, (qi, questions.len()), siblings.clone(), o, PickState { pane: s.chat().id, multi: q.multi_select, picked: picks.contains(&o.id) && !super::secret::has_words(s, asked, request, qi, q), recommended, busy }, k)
                }))
                .children((!request.options_only).then(|| super::secret::answer_box(s, asked, qi, q, "Or answer in your own words", None, k))),
        );
    }
    if takes_note(request) {
        list = list.child(own_words(s, format!("{asked}|note"), "Add a note for the agent (optional)", None, k));
    }
    let ready = !busy && compound_ready(s, asked, request);
    let submit = crate::ui::send_button(Button::new(if route.sending(s, &request.id) { "Sending…" } else { "Send answers" }).icon(&icons::ARROW_UP), ready, k).build(k).key("pick-submit").preserve_focus_on_press(agenthail_ui::form::touch());
    let (question, to, by) = (request.clone(), route.clone(), asked.clone());
    let submit = if ready {
        submit.on_press(move |s: &mut App| {
            if let Some(response) = compound_answer(s, &by, &question) {
                to.answer(s, &question.id, response);
            }
        })
    } else {
        submit
    };
    let submit = if reviewing { row().radius(10.0).border(1.0, you().alpha(0.6)).child(submit) } else { submit };
    list.child(row().w_full().flex_wrap().gap(10.0).items_center().child(submit).children(decline(s, request, route, busy, k)).child(spacer()).child(pager_hint(questions.iter().any(|q| !q.options.is_empty()), true, k)))
}

fn answer_button(s: &App, by: &str, request: &OpenRequest, q: &feed::catalog::RequestQuestion, route: &Route, busy: bool, send: std::rc::Rc<dyn Fn(&mut App, String)>, k: &Kit) -> El {
    let ready = !busy && super::secret::has_words(s, by, request, 0, q);
    let button = crate::ui::send_button(Button::new(if route.sending(s, &request.id) { "Sending…" } else { "Send" }).icon(&icons::ARROW_UP), ready, k).build(k).key("answer-send").preserve_focus_on_press(agenthail_ui::form::touch());
    if !ready {
        return button;
    }
    let (by, asked, q) = (by.to_string(), request.clone(), q.clone());
    button.on_press(move |s: &mut App| {
        if let Some(words) = super::secret::words(s, &by, &asked, 0, &q) {
            send(s, words);
        }
    })
}

fn decline(s: &App, request: &OpenRequest, route: &Route, busy: bool, k: &Kit) -> Option<El> {
    if request.kind == "ask" {
        let Route::Session(session) = route else { return None };
        let b = Button::new("Dismiss").variant(ButtonVariant::Neutral).build(k).key("question-dismiss");
        let (session, id) = (session.clone(), request.id.clone());
        let ready = !busy && crate::over::inbox::can_dismiss(s, &session, Some(&id));
        return Some(if !ready { b.opacity(0.5) } else { b.on_press(move |s: &mut App| crate::over::inbox::dismiss_in_session(s, &session, Some(&id))) });
    }
    let b = Button::new("Decline").variant(ButtonVariant::Neutral).build(k).key("question-decline");
    let (id, route) = (request.id.clone(), route.clone());
    Some(if busy { b.opacity(0.5) } else { b.on_press(move |s: &mut App| route.answer(s, &id, Response::choose("deny"))) })
}

pub(crate) fn put_down_composer(s: &mut App, _: &mut Tx) {
    s.chat_mut().composer.focused = false;
}

fn pager_hint(numbers: bool, arrows: bool, k: &Kit) -> El {
    if agenthail_ui::form::touch() {
        return row();
    }
    row().gap(4.0).items_center().children(numbers.then(|| keys(&["1–9"], k))).children(arrows.then(|| keys(&["←", "→"], k))).child(keys(&["↩"], k))
}

fn field_only(r: &OpenRequest) -> bool {
    r.elicitation.is_none() && single_question(r).is_some_and(|q| q.options.is_empty())
}

pub(crate) fn keyboard_return(ev: &KeyEvent) -> bool {
    ev.mods == rune::Mods::default() && matches!(&ev.key, Key::Text(t) if t == "\n")
}

pub(crate) fn request_heading(request: &OpenRequest, who: &str) -> String {
    if let Some(e) = request.elicitation.as_ref().filter(|_| request.is_input()) {
        return if e.message.trim().is_empty() { format!("{} asks for input", e.asker()) } else { e.message.clone() };
    }
    if request.kind == "ask"
        && let Some(title) = request.title.as_ref().filter(|t| !t.trim().is_empty())
    {
        return title.clone();
    }
    if request.uses_pager() {
        let count = request.questions.as_ref().map_or(0, Vec::len);
        return if count > 1 { format!("The agent has {count} questions") } else { "The agent has a question".to_string() };
    }
    if let Some(q) = single_question(request) {
        return q.question.clone();
    }
    request.title.clone().or(request.description.clone()).unwrap_or_else(|| format!("{who} wants to use {}", request.tool))
}

fn single_question(request: &OpenRequest) -> Option<&feed::catalog::RequestQuestion> {
    request.questions.as_ref().and_then(|q| q.first()).filter(|q| !q.multi_select && !request.uses_pager())
}

fn request_choices(request: &OpenRequest) -> Vec<Choice> {
    if let Some(q) = single_question(request) {
        return q
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| Choice {
                label: o.label.replace(" (Recommended)", "").replace(" (recommended)", ""),
                detail: o.description.clone(),
                recommended: feed::catalog::suggests(q.suggested, i, &o.label),
                request: (request.id.clone(), vec![o.id.clone()]),
            })
            .collect();
    }
    let actions: Vec<(String, String)> = if request.actions.is_empty() {
        vec![("allow".into(), "Allow".into()), ("deny".into(), "Deny".into())]
    } else {
        request.actions.iter().map(|a| (a.id.clone(), a.title.clone())).collect()
    };
    actions.into_iter().map(|(id, label)| Choice { recommended: id == "allow", label, detail: String::new(), request: (request.id.clone(), vec![id]) }).collect()
}

fn field_key(asked: &str, field: &Field) -> String {
    format!("{asked}|field|{}", field.name)
}

fn form_content(s: &App, asked: &str, fields: &[Field]) -> Option<serde_json::Value> {
    let form = s.asks.forms.get(asked).cloned().unwrap_or_default();
    form.content(fields, |f| s.typed.get(&field_key(asked, f)).map(|t| t.text.clone()).unwrap_or_else(|| f.default_text()))
}

fn field_el(s: &App, asked: &str, field: &Field, busy: bool, k: &Kit) -> El {
    let form = s.asks.forms.get(asked).cloned().unwrap_or_default();
    let mut c = col().key(format!("field-{}", field.name)).w_full().gap(5.0);
    if field.is_switch() {
        let (rid, f) = (asked.to_string(), field.clone());
        c = c.child(Switch::new(form.is_on(field)).label(field.label()).disabled(busy).on_toggle(move |s: &mut App| s.asks.forms.entry(rid.clone()).or_default().flip(&f)).build(k).min_h(agenthail_ui::form::target(0.0)));
    } else if field.is_choice() {
        let picked = form.picked(field);
        c = c.child(text(field.label()).font(k.text(CAPTION)).color(ink2())).child(row().w_full().flex_wrap().gap(6.0).children(field.options.iter().map(|o| {
            let on = picked.contains(&o.value);
            let pill = row()
                .key(format!("field-{}-{}", field.name, o.value))
                .gap(6.0)
                .items_center()
                .px(10.0)
                .py(6.0)
                .radius(8.0)
                .fill(if on { you().alpha(0.22) } else { agenthail_ui::theme::tone(0.05) })
                .border(1.0, if on { you().alpha(0.6) } else { agenthail_ui::theme::tone(0.10) })
                .child(icon(if on { &icons::CHECK_CIRCLE } else { &icons::TARGET }, k.text_size(12.0)).color(if on { you() } else { ink3() }))
                .child(text(if o.label.is_empty() { o.value.clone() } else { o.label.clone() }).font(k.text(CAPTION)).color(theme::ink()));
            if busy {
                return pill.opacity(0.5);
            }
            let (rid, f, value) = (asked.to_string(), field.clone(), o.value.clone());
            pill.hover(agenthail_ui::theme::tone(0.10)).on_press(move |s: &mut App| s.asks.forms.entry(rid.clone()).or_default().pick(&f, &value))
        })));
    } else {
        let key = field_key(asked, field);
        let fresh = rune::TextEdit::new(field.default_text());
        let edit = s.typed.get(&key).unwrap_or(&fresh);
        let (lens, initial) = (key.clone(), field.default_text());
        c = c.child(text(field.label()).font(k.text(CAPTION)).color(ink2())).child(
            text_input(edit, k.text(META))
                .key(format!("field-input-{}", on_screen(&key)))
                .w_full()
                .px(12.0)
                .py(8.0)
                .radius(10.0)
                .fill(agenthail_ui::theme::tone(0.04))
                .border(1.0, agenthail_ui::theme::tone(0.10))
                .color(theme::ink())
                .placeholder(if matches!(field.kind.as_str(), "integer" | "number") { "A number" } else { "" }.to_string(), ink3())
                .on_edit(move |s: &mut App| s.typed.entry(lens.clone()).or_insert_with(|| rune::TextEdit::new(initial.clone()))),
        );
    }
    c.children((!field.description.trim().is_empty()).then(|| text(field.description.clone()).font(k.text(META)).color(ink2()).wrap()))
}

fn input_el(s: &App, request: &OpenRequest, e: &feed::request::Elicitation, route: &Route, busy: bool, k: &Kit) -> El {
    let mut c = col().w_full().gap(10.0).pt(4.0).child(row().gap(6.0).items_center().child(icon(&icons::MESSAGE, k.text_size(12.0)).color(ink2())).child(text(format!("{} asks for input", e.asker())).font(k.text(CAPTION)).color(ink2())));
    let answer = |label: &str, variant: ButtonVariant, response: Option<Response>, key: &str| {
        let b = Button::new(label.to_string()).variant(variant).build(k).key(format!("input-{key}"));
        match response.filter(|_| !busy) {
            Some(response) => {
                let (id, route) = (request.id.clone(), route.clone());
                b.on_press(move |s: &mut App| route.answer(s, &id, response.clone()))
            }
            None => b.opacity(0.5),
        }
    };
    if e.is_link() {
        let link = match e.web_url() {
            Some(url) => {
                text(url.clone()).font(k.text(CAPTION)).color(ink()).wrap().on_press(move |_: &mut App| open_link(&url))
            }
            None => text(e.url.clone()).font(k.text(META)).color(ink2()).wrap(),
        };
        return c.child(link).child(row().gap(8.0).child(answer("Opened, continue", ButtonVariant::Submit, Some(Response::choose("allow")), "continue")).child(spacer()).child(answer("Decline", ButtonVariant::Neutral, Some(Response::choose("deny")), "decline")));
    }
    let asked = route.asked(s, &request.id);
    for field in &e.fields {
        c = c.child(field_el(s, &asked, field, busy, k));
    }
    let content = form_content(s, &asked, &e.fields);
    let submit = if e.fields.is_empty() { Some(Response::choose("allow")) } else { content.map(Response::form) };
    c.child(row().gap(8.0).pt(2.0).child(answer("Submit", ButtonVariant::Submit, submit, "submit")).child(spacer()).child(answer("Decline", ButtonVariant::Neutral, Some(Response::choose("deny")), "decline")))
}

fn reply_box(s: &App, request: &OpenRequest, route: &Route, busy: bool, k: &Kit) -> El {
    let key = format!("{}|reply", route.asked(s, &request.id));
    let words = s.typed.get(&key).map(|t| t.text.trim().to_string()).unwrap_or_default();
    let send = {
        let (id, route) = (request.id.clone(), route.clone());
        move |s: &mut App, words: String| route.answer(s, &id, Response::with_message(feed::request::REPLY, &words))
    };
    let button = Button::new("Send").variant(ButtonVariant::Neutral).build(k).key("request-reply-send");
    let button = if busy || words.is_empty() {
        button.opacity(0.5)
    } else {
        let send = send.clone();
        button.on_press(move |s: &mut App| send(s, words.clone()))
    };
    let input = own_words(s, key, "Tell the agent why, or what to do instead", if busy { None } else { Some(Box::new(send)) }, k);
    row().w_full().gap(8.0).items_center().child(col().grow(1.0).min_w(0.0).child(input)).child(button)
}

pub(crate) const QUESTIONS_MAX: f32 = 420.0;

pub(crate) fn request_body(s: &App, request: &OpenRequest, route: Route, busy: bool, questions_max: Option<f32>, k: &Kit) -> El {
    let session = match &route {
        Route::Session(id) => id.clone(),
        Route::Decision(d) => d.session_id.clone(),
    };
    if let Some(basis) = super::basis::basis_el(s, request, &session, busy, k) {
        return col().w_full().gap(12.0).child(basis).child(request_body_plain(s, request, route, busy, questions_max, k));
    }
    request_body_plain(s, request, route, busy, questions_max, k)
}

fn request_body_plain(s: &App, request: &OpenRequest, route: Route, busy: bool, questions_max: Option<f32>, k: &Kit) -> El {
    let mut c = col().w_full().gap(8.0).children(clock_line(s, request, k)).children(replaced_note(s, request, &route, busy, k));
    if let Some(e) = request.elicitation.as_ref().filter(|_| request.is_input()) {
        return c.child(input_el(s, request, e, &route, busy, k));
    }
    if request.uses_pager() {
        let questions = compound_el(s, request, &route, busy, k);
        return c.child(match questions_max {
            Some(most) => col().key("compound-scroll").w_full().max_h(most).scroll(ScrollSpec { stick_bottom: false }).child(questions),
            None => questions,
        });
    }
    let question = single_question(request);
    if let Some(q) = question {
        c = c.children(question_context(q, k));
    } else {
        c = c
            .children(request.description.as_ref().filter(|d| !d.trim().is_empty() && request.title.is_some()).map(|d| text(d.clone()).font(k.text(META)).color(ink2()).wrap()))
            .children(request.reason.as_ref().filter(|r| !r.trim().is_empty()).map(|r| text(r.clone()).font(k.text(META)).color(ink2()).wrap()))
            .children(request.shown_detail().map(|d| col().key("request-detail").w_full().max_h(140.0).scroll(ScrollSpec { stick_bottom: false }).px(10.0).py(8.0).radius(8.0).fill(agenthail_ui::theme::tone(0.06)).child(text(d).font(k.text(META.mono())).color(theme::ink()).wrap())))
            .children((!request.blocked_path.trim().is_empty()).then(|| text(request.blocked_path.clone()).font(k.text(META.mono())).color(ink2()).wrap()));
    }
    let by = route.asked(s, &request.id);
    let replying = s.asks.replying.contains(&by);
    c = c.child(col().w_full().gap(6.0).pt(4.0).children(request_choices(request).into_iter().enumerate().map(|(i, choice)| choice_el(s, i, choice, busy, &route, k))));
    if let Some(q) = question.filter(|_| !request.options_only) {
        let (id, to, asked) = (request.id.clone(), route.clone(), q.question.clone());
        let send: std::rc::Rc<dyn Fn(&mut App, String)> = std::rc::Rc::new(move |s: &mut App, words: String| to.answer(s, &id, Response::picks(Vec::new(), [(asked.clone(), words)].into_iter().collect())));
        let button = (q.is_secret() || q.options.is_empty()).then(|| answer_button(s, &by, request, q, &route, busy, send.clone(), k));
        let submit: Option<Submit> = (!busy).then(|| Box::new(move |s: &mut App, words: String| send(s, words)) as Submit);
        c = c.child(super::secret::answer_box(s, &by, 0, q, "Or answer in your own words, then press Return", submit, k)).child(row().w_full().flex_wrap().gap(10.0).items_center().children(button).children(decline(s, request, &route, busy, k)).child(spacer()).child(pager_hint(!q.options.is_empty(), !q.options.is_empty(), k)));
    } else if replying {
        c = c.child(reply_box(s, request, &route, busy, k));
    }
    c
}

pub(crate) fn choice_el(s: &App, i: usize, c: Choice, busy: bool, route: &Route, k: &Kit) -> El {
    let card_el = option_row(format!("choice-{i}"), false, c.label.clone(), &c.detail, c.recommended, k).child(text((i + 1).to_string()).font(k.text(agenthail_ui::theme::CAPTION)).color(agenthail_ui::theme::ink3()));
    if busy {
        return card_el.opacity(0.5);
    }
    let (request, choices) = c.request;
    if choices == [feed::request::REPLY] {
        let request = route.asked(s, &request);
        return card_el.on_press(move |s: &mut App| {
            if !s.asks.replying.remove(&request) {
                s.asks.replying.insert(request.clone());
            }
        });
    }
    let route = route.clone();
    card_el.on_press(move |s: &mut App| route.answer(s, &request, Response::picks(choices.clone(), Default::default())))
}

fn pager_target(s: &App, route: &Route) -> Option<(Route, OpenRequest, bool)> {
    let (route, request, busy) = match route {
        Route::Session(owner) => {
            let x = session(s, owner).filter(|x| !x.archived)?;
            let request = open_request(s, x)?.clone();
            let busy = s.answering.is_some() || super::answers::busy(s, &x.id, &request.id);
            (Route::Session(x.id.clone()), request, busy)
        }
        Route::Decision(d) => {
            let d = s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|x| x.id() == d.id())?.clone();
            let open = super::answers::open_of(s, &d);
            let request = shown_of(s, &d.session_id, &open)?.clone();
            let busy = crate::over::inbox::held(s, &d, &request.id);
            (Route::Decision(Box::new(d)), request, busy)
        }
    };
    let asks = request.questions.as_ref().is_some_and(|q| q.iter().any(|q| !q.options.is_empty()));
    (asks && !request.is_input()).then_some((route, request, busy))
}

pub(crate) fn pager_key(s: &mut App, ev: &KeyEvent, route: &Route) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift || ev.mods.logo {
        return false;
    }
    let key = match &ev.key {
        Key::Text(t) => t.parse::<usize>().ok().filter(|n| (1..=9).contains(n)).map(PagerKey::Pick),
        Key::Left => Some(PagerKey::Back),
        Key::Right => Some(PagerKey::Forward),
        Key::Enter => Some(PagerKey::Send),
        _ => None,
    };
    let Some(key) = key else { return false };
    let Some((route, request, busy)) = pager_target(s, route) else { return false };
    if busy {
        return true;
    }
    let questions = request.questions.clone().unwrap_or_default();
    let asked = &route.asked(s, &request.id);
    let step = s.asks.step.get(asked).copied().unwrap_or(0);
    let mut picks = s.picks.get(asked).cloned().unwrap_or_default();
    if let PagerKey::Pick(n) = key
        && let Some(q) = questions.get(step).filter(|q| n <= q.options.len())
        && super::secret::forget_words(s, asked, step)
    {
        picks.retain(|p| !q.options.iter().any(|o| &o.id == p));
    }
    let paged = feed::request::page(&questions, step, key, &mut picks, !request.uses_pager());
    s.picks.insert(asked.clone(), picks);
    s.asks.step.insert(asked.clone(), paged.step);
    if paged.send
        && let Some(response) = compound_answer(s, asked, &request)
    {
        route.answer(s, &request.id, response);
    }
    true
}

pub(crate) fn answer_field(s: &App, asked: &str, r: &OpenRequest) -> Option<String> {
    let parts = r.questions.as_ref().map_or(0, Vec::len);
    if parts > 0 && !r.options_only && !r.is_input() {
        let step = if r.uses_pager() { s.asks.step.get(asked).copied().unwrap_or(0).min(parts - 1) } else { 0 };
        return Some(format!("other-{}|{step}", r.id));
    }
    r.actions.iter().any(|a| a.id == feed::request::REPLY).then(|| format!("other-{}|reply", r.id))
}

pub(crate) fn focus_answer(s: &mut App, asked: &str, field: &str, tx: &mut Tx) {
    put_down_composer(s, tx);
    if field.ends_with("|reply") {
        s.asks.replying.insert(asked.to_string());
    }
    tx.focus(s.chat().key(field), true);
}

pub(crate) fn approval(r: &OpenRequest) -> bool {
    r.kind == "approval"
}

pub(crate) fn question(r: &OpenRequest) -> bool {
    !approval(r)
}

pub(crate) fn questions(open: &[&OpenRequest]) -> usize {
    open.iter().filter(|r| question(r)).map(|r| if r.uses_pager() { r.questions.as_ref().map_or(1, |q| q.len().max(1)) } else { 1 }).sum()
}

/// Whether this pane shows what a chat waits on without the chat, so there's no message box beside it.
fn on_page(s: &App) -> bool {
    super::spot::Spot::drawn(s) != super::spot::Spot::Panel
}

pub(crate) fn waiting_card(s: &App, x: &Session, pick: fn(&OpenRequest) -> bool, roomy: bool, k: &Kit) -> El {
    let open: Vec<&OpenRequest> = open_requests(s, x).into_iter().filter(|r| pick(r)).collect();
    let shown = shown_of(s, &x.id, &open);
    let busy = s.answering.is_some() || shown.is_some_and(|r| super::answers::busy(s, &x.id, &r.id));
    if let Some(place) = shown.is_none().then(|| feed::inspect::unreached(x)).flatten() {
        return unreached_card(s, x, place, roomy, k);
    }
    let summary = || Some(x.summary()).filter(|t| t != "Needs you" && t != "Working" && !t.is_empty());
    let asked = || recent_answers(s, x).first().and_then(|(_, body)| question_in(body));
    let question = shown.map(|r| request_heading(r, &x.title())).or_else(|| waiting_reason(x)).or_else(asked).or_else(summary).unwrap_or_else(|| "This chat is waiting for you.".into());
    let offers = shown.is_some();
    let reply = Button::new(if offers { "Something else" } else { "Reply" }).variant(if offers { ButtonVariant::Neutral } else { ButtonVariant::Submit }).icon(&icons::CORNER).build(k).key("waiting-reply");
    let reply = match shown.filter(|r| !field_only(r)).map(|r| super::answers::key(s, &x.id, &r.id)).zip(shown).map(|(asked, r)| (asked.clone(), answer_field(s, &asked, r))) {
        None if shown.is_some() => None,
        None if on_page(s) => {
            let id = x.id.clone();
            Some(reply.on_press(super::chat_pane::act(s.chat().id, move |s, tx| {
                crate::over::nav::go(s, agenthail_ui::nav::Route::session(id.clone()));
                super::chat_pane::take_cursor(s);
                tx.focus(s.chat().key("composer"), true);
            })))
        }
        None => Some(reply.on_press(super::chat_pane::act(s.chat().id, |s, tx| tx.focus(s.chat().key("composer"), true)))),
        Some((_, None)) => None,
        Some((asked, Some(field))) => Some(reply.on_press(super::chat_pane::act(s.chat().id, move |s, tx| focus_answer(s, &asked, &field, tx)))),
    };
    let next = (!on_page(s)).then(|| Button::new("Next waiting").variant(ButtonVariant::Ghost).icon(&icons::ARROW_RIGHT).build(k).key("waiting-next").on_press(crate::over::next_need));
    let dismiss = (shown.is_none() && crate::over::inbox::can_dismiss(s, &x.id, None)).then(|| {
        let id = x.id.clone();
        Button::new("Dismiss").variant(ButtonVariant::Neutral).build(k).key("waiting-dismiss").on_press(move |s: &mut App| crate::over::inbox::dismiss_in_session(s, &id, None))
    });
    let source = shown.map(|_| "Answers the agent's question directly");
    let mut body = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(row().w_full().gap(8.0).items_start().child(col().grow(1.0).w(1.0).min_w(0.0).gap(2.0).child(text("Waiting on you").font(k.text(BODY_STRONG)).color(you())).children(source.map(|t| text(t).font(k.text(META)).color(ink3()).wrap()))).children(shown.and_then(|r| switcher(&x.id, &open, &r.id, k))))
        .child(text(question).font(k.text(TITLE)).color(theme::ink()).wrap());
    if let Some(request) = shown {
        body = body.child(request_body(s, request, Route::Session(x.id.clone()), busy, None, k));
        // Beside its chat, the chat says it.
        if let Some(said) = super::answers::status(s, &x.id, &request.id).filter(|t| on_page(s) && t.starts_with("Not ")) {
            body = body.child(super::answers::saying(s, &[&x.id], said, true, text(said.to_string()).font(k.text(META)).color(fail()).wrap().key("answer-failed")));
        }
        if super::answers::unsure(s, &x.id, &request.id) {
            body = body.child(text("Sent, not confirmed yet").font(k.text(META)).color(ink2()).key("answer-not-confirmed"));
        }
    }
    body = body.child(row().w_full().flex_wrap().gap(8.0).pt(4.0).items_center().children(reply).children(dismiss).children(next.map(|next| [next, spacer(), keys(&["⌘", "J"], k)]).into_iter().flatten()));
    card_shell(s, body, Route::Session(x.id.clone()), s.chat().key("waiting-card"), roomy, k)
}

fn unreached_card(s: &App, x: &Session, place: feed::inspect::Unreached, roomy: bool, k: &Kit) -> El {
    let mut body = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(text("Waiting elsewhere").font(k.text(BODY_STRONG)).color(you()))
        .child(text(place.heading(x)).font(k.text(TITLE)).color(theme::ink()).wrap())
        .child(text(place.detail()).font(k.text(META)).color(ink2()).wrap());
    let mut actions = row().gap(8.0).pt(4.0).items_center();
    if place == feed::inspect::Unreached::Restart {
        let (busy, error) = super::inspect::acting(s, &x.id);
        let id = x.id.clone();
        let restart = Button::new(if busy { "Stopping and resuming…" } else { "Stop and resume" })
            .variant(ButtonVariant::Submit)
            .disabled(busy)
            .build(k)
            .key("waiting-restart")
            .on_press(move |s: &mut App| super::inspect::run(s, &id, feed::inspect::LifecycleAct::Restart, true));
        actions = actions.child(restart);
        if let Some(error) = error {
            body = body.child(text(error).font(k.text(META)).color(fail()).wrap());
        }
    }
    if x.focusable() && x.local() {
        let id = x.id.clone();
        let variant = if place == feed::inspect::Unreached::Restart { ButtonVariant::Neutral } else { ButtonVariant::Submit };
        actions = actions.child(Button::new("Open in terminal").variant(variant).icon(&icons::TERMINAL).build(k).key("waiting-terminal").on_press(move |s: &mut App| super::session_menu::run(s, &id, feed::menu::Act::Terminal)));
    }
    let next = (!on_page(s)).then(|| Button::new("Next waiting").variant(ButtonVariant::Ghost).icon(&icons::ARROW_RIGHT).build(k).key("waiting-next").on_press(crate::over::next_need));
    let dismiss = crate::over::inbox::can_dismiss(s, &x.id, None).then(|| {
        let id = x.id.clone();
        Button::new("Dismiss").variant(ButtonVariant::Neutral).build(k).key("waiting-dismiss").on_press(move |s: &mut App| crate::over::inbox::dismiss_in_session(s, &id, None))
    });
    card_shell(s, body.child(actions.children(dismiss).children(next)), Route::Session(x.id.clone()), s.chat().key("waiting-card"), roomy, k)
}

pub(crate) fn card_shell(s: &App, body: El, route: Route, key: String, roomy: bool, k: &Kit) -> El {
    let shell = row()
        .w_full()
        .gap(14.0)
        .items_start()
        .px(if roomy { 18.0 } else { 12.0 })
        .py(if roomy { 16.0 } else { 12.0 })
        .transition(Transition::scale(0.97))
        .on_press(super::chat_pane::act(s.chat().id, put_down_composer))
        .key(key)
        .focusable(true)
        .on_key(move |s: &mut App, ev: &KeyEvent, _: &mut Tx| pager_key(s, ev, &route));
    let shell = if roomy { shell.child(col().size(34.0, 34.0).radius(10.0).items_center().justify_center().fill(you().alpha(0.18)).child(icon(&icons::HAND, k.text_size(17.0)).color(you()))) } else { shell };
    shell.child(body)
}
