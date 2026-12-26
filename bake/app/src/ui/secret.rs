use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use feed::catalog::{OpenRequest, RequestQuestion};
use rune::{El, Key, KeyEvent, Mods, SecretInput, Tx, col, icon, row, secret_input};
use rune_kit::{Kit, glyphs};

use super::answers::asked_of;
use super::waiting::{Submit, on_screen, own_words, typed_key};
use crate::App;
use agenthail_ui::theme;

const UNLISTED_KEPT_SECS: f64 = 600.0;

#[derive(Default)]
pub struct Secrets {
    typed: HashMap<String, SecretInput>,
    /// The questions no list has any more, by `answers::key`, and since when.
    unlisted: HashMap<String, f64>,
    shown_at: Option<Place>,
    /// The one field "Show answer" was pressed in.
    revealed_in: Option<Field>,
}

/// One drawing of an answer's field. Every window has a first pane, and a pane's tabs can show the same chat.
#[derive(Clone, PartialEq)]
struct Field {
    window: super::window::Id,
    pane: super::chat_pane::Id,
    tab: agenthail_ui::nav::TabId,
    /// Or the panel beside it.
    page: bool,
    key: String,
}

impl Field {
    fn drawn(s: &App, key: &str) -> Field {
        let nav = &s.chat().nav;
        Field { window: s.windows.current(), pane: s.chat().id, tab: nav.ids()[nav.active()], page: super::spot::Spot::drawn(s) != super::spot::Spot::Panel, key: key.to_string() }
    }
}

#[derive(Clone, PartialEq)]
struct Place {
    route: Option<agenthail_ui::nav::Route>,
    panel: Option<String>,
}

impl Secrets {
    #[cfg(test)]
    pub fn holds_words(&self) -> bool {
        self.typed.values().any(filled)
    }

    #[cfg(test)]
    pub fn held(&self, key: &str) -> Option<String> {
        self.typed.get(key).map(|x| x.expose_secret(str::to_string))
    }

    pub fn showing(&self) -> bool {
        self.typed.values().any(SecretInput::is_revealed)
    }

    fn conceal(&mut self, asked: Option<&str>) {
        for (key, secret) in &mut self.typed {
            if asked.is_none_or(|asked| asked_of(key) == asked) {
                secret.set_revealed(false);
            }
        }
    }
}

/// Its answer was sent, or it was dismissed: what was picked goes, and a secret answer isn't kept a moment longer.
pub(crate) fn sent(s: &mut App, asked: &str) {
    forget(s, asked);
    super::waiting::forget_picks(s, asked);
}

fn forget(s: &mut App, asked: &str) {
    s.secrets.typed.retain(|key, _| asked_of(key) != asked);
    s.secrets.unlisted.remove(asked);
}

fn blank() -> SecretInput {
    SecretInput::empty().multiline()
}

pub(crate) fn has_words(s: &App, asked: &str, request: &OpenRequest, qi: usize, q: &RequestQuestion) -> bool {
    let key = typed_key(asked, qi);
    if request.options_only {
        false
    } else if q.is_secret() {
        s.secrets.typed.get(&key).is_some_and(filled)
    } else {
        s.typed.get(&key).is_some_and(|t| !t.text.trim().is_empty())
    }
}

fn filled(secret: &SecretInput) -> bool {
    secret.expose_secret(|t| !t.trim().is_empty())
}

pub(crate) fn words(s: &App, asked: &str, request: &OpenRequest, qi: usize, q: &RequestQuestion) -> Option<String> {
    let key = typed_key(asked, qi);
    if !has_words(s, asked, request, qi, q) {
        None
    } else if q.is_secret() {
        s.secrets.typed.get(&key).map(|x| x.expose_secret(str::to_string))
    } else {
        s.typed.get(&key).map(|t| t.text.trim().to_string())
    }
}

pub(crate) fn forget_words(s: &mut App, asked: &str, qi: usize) -> bool {
    let key = typed_key(asked, qi);
    let secret = s.secrets.typed.remove(&key).is_some_and(|x| filled(&x));
    s.typed.remove(&key).is_some_and(|t| !t.text.trim().is_empty()) || secret
}

/// What's typed for questions known not to be secret, to take along to another computer.
pub(crate) fn ordinary_typed(s: &mut App) -> HashMap<String, rune::TextEdit> {
    keep(s);
    let ordinary: HashSet<String> = s.asks.kept.iter().filter(|k| k.ordinary).map(|k| k.asked.clone()).collect();
    s.typed.drain().filter(|(key, _)| ordinary.contains(asked_of(key))).collect()
}

/// A question something was typed, picked or quoted for.
pub(crate) struct Kept {
    /// By its chat and its id, as in `answers::key`.
    pub(crate) asked: String,
    /// Known not to be secret.
    pub(crate) ordinary: bool,
}

/// How many questions' words are kept. Those of the ones longest without any go first.
const KEPT: usize = 200;

/// Keeps track of what was typed for which question. A person's words outlast their question's being listed, as a list can
/// leave one out that's open: only sending them, the person or the chat's removal takes them away, or there being too many.
fn keep(s: &mut App) {
    let has = with_words(s);
    s.asks.kept.retain(|k| has.contains(&k.asked));
    if has.len() > s.asks.kept.len() {
        let known: HashSet<String> = s.asks.kept.iter().map(|k| k.asked.clone()).collect();
        s.asks.kept.extend(has.into_iter().filter(|asked| !known.contains(asked)).map(|asked| Kept { asked, ordinary: false }));
    }
    let mut kept = std::mem::take(&mut s.asks.kept);
    for k in &mut kept {
        k.ordinary = super::answers::ordinary(s, &k.asked).unwrap_or(k.ordinary);
    }
    let over = kept.len().saturating_sub(KEPT);
    kept.drain(..over).for_each(|oldest| drop_words(s, &oldest.asked));
    s.asks.kept = kept;
}

fn with_words(s: &App) -> HashSet<String> {
    s.typed.keys().chain(s.asks.quotes.keys()).chain(s.asks.comment_views.keys()).chain(s.picks.keys()).map(|key| asked_of(key).to_string()).collect()
}

fn drop_words(s: &mut App, asked: &str) {
    s.typed.retain(|key, _| asked_of(key) != asked);
    s.asks.quotes.remove(asked);
    s.asks.comment_views.remove(asked);
    s.asks.unsettled.retain(|u| asked_of(&u.said.words.key) != asked);
    super::waiting::forget_picks(s, asked);
}

/// The chat was removed, and what was typed for its questions with it.
pub(crate) fn forget_chat(s: &mut App, chat: &str) {
    let secret = s.secrets.typed.keys().map(|key| asked_of(key).to_string());
    let sent = s.asks.unsettled.iter().map(|u| asked_of(&u.said.words.key).to_string());
    let all: Vec<String> = with_words(s).into_iter().chain(secret).chain(sent).filter(|asked| asked.split_once('|').is_some_and(|(of, _)| of == chat)).collect();
    for asked in &all {
        drop_words(s, asked);
        forget(s, asked);
    }
}

/// What the comment in the box `old` is about, where the one it's joined with in `new` is about something else: a comment
/// quotes one part and is on one view, so the words have to say it.
fn joined_about(s: &mut App, old: &str, new: &str) -> Option<String> {
    let (was, now) = (super::answers::comment_box(s, asked_of(old)), super::answers::comment_box(s, asked_of(new)));
    if was.key != old || (&was.quote, &was.view) == (&now.quote, &now.view) {
        return None;
    }
    s.asks.quotes.remove(asked_of(old));
    s.asks.comment_views.remove(asked_of(old));
    let view = was.view.map(|v| format!("{} v{}", v.name, v.version));
    let about: Vec<String> = was.quote.map(|q| format!("“{q}”")).into_iter().chain(view).collect();
    (!about.is_empty()).then(|| format!("On {}: ", about.join(", ")))
}

/// A chat has a new id. Words in the same box under both ids are put together.
pub(crate) fn rekey(s: &mut App, moved: &dyn Fn(&str) -> Option<String>) {
    fn moving<V>(map: &HashMap<String, V>, moved: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
        map.keys().filter_map(|key| Some((key.clone(), moved(key)?))).collect()
    }
    for (old, new) in moving(&s.typed, moved) {
        let Some(was) = s.typed.remove(&old) else { continue };
        let there = s.typed.get(&new).map(|now| now.text.trim().to_string()).filter(|now| !now.is_empty() && !was.text.trim().is_empty());
        let about = there.as_ref().and_then(|_| joined_about(s, &old, &new));
        let both = there.filter(|now| *now != was.text.trim() || about.is_some()).map(|now| format!("{}{}\n{now}", about.unwrap_or_default(), was.text.trim()));
        match both {
            Some(both) => _ = s.typed.insert(new, rune::TextEdit::new(both)),
            None if was.text.trim().is_empty() => _ = s.typed.entry(new).or_insert(was),
            None => _ = s.typed.insert(new, was),
        }
    }
    for (old, new) in moving(&s.picks, moved) {
        crate::move_key(&mut s.picks, &old, &new);
    }
    for (old, new) in moving(&s.secrets.typed, moved) {
        if s.secrets.typed.get(&new).is_some_and(|now| !filled(now)) {
            s.secrets.typed.remove(&new);
        }
        crate::move_key(&mut s.secrets.typed, &old, &new);
    }
    for (old, new) in moving(&s.secrets.unlisted, moved) {
        crate::move_key(&mut s.secrets.unlisted, &old, &new);
    }
    s.asks.rekey(moved);
}

fn here(s: &App) -> Place {
    Place {
        route: s.route().cloned(),
        panel: crate::over::panel::is_open(s).then(|| s.selected().and_then(|id| crate::session(s, id)).map(|x| super::panel::selected(s, x))).flatten(),
    }
}

pub(crate) fn follow(s: &mut App) {
    if s.secrets.showing() {
        // As the window it's shown in has it.
        let window = s.secrets.revealed_in.as_ref().map(|field| field.window).filter(|w| super::window::alive(s, *w));
        let mut place = None;
        if let Some(window) = window {
            super::window::within(s, window, |s| place = Some(here(s)));
        }
        if place.is_none() || s.secrets.shown_at != place {
            s.secrets.conceal(None);
        }
    }
    keep(s);
    // A secret answer doesn't outlast its question: it goes once that's closed, or when no list has had it for a while.
    let typed: HashSet<String> = s.secrets.typed.keys().map(|key| asked_of(key).to_string()).collect();
    s.secrets.unlisted.retain(|asked, _| typed.contains(asked));
    for asked in typed {
        let Some((chat, request)) = asked.split_once('|') else { continue };
        if super::answers::closed(s, chat, request) {
            forget(s, &asked);
        } else if super::answers::sending(s, chat, request) || super::answers::in_sight(s, &asked) {
            s.secrets.unlisted.remove(&asked);
        } else if let Some(since) = s.secrets.unlisted.get(&asked) {
            if s.clock - since >= UNLISTED_KEPT_SECS {
                forget(s, &asked);
            }
        } else {
            crate::fetch_requests(s, chat);
            s.secrets.conceal(Some(&asked));
            s.secrets.unlisted.insert(asked, s.clock);
        }
    }
}

pub(crate) fn away(s: &mut App) {
    if agenthail_ui::form::follows_width() && s.secrets.showing() {
        s.secrets.conceal(None);
        agenthail_ui::wake::poke();
    }
}

pub(crate) fn refused(s: &mut App, asked: &str) {
    s.secrets.conceal(Some(asked));
}

pub(crate) fn paste_into(s: &mut App, session: &str, pasted: &str, tx: &mut Tx) -> bool {
    let Some(request) = crate::session(s, session).and_then(|x| super::waiting::open_request(s, x)).filter(|r| r.asks_secret()).cloned() else { return false };
    let Some(qi) = request.questions.iter().flatten().position(RequestQuestion::is_secret) else { return false };
    let asked = super::answers::key(s, session, &request.id);
    if request.uses_pager() {
        s.asks.turn_to(&asked, qi);
    }
    let key = typed_key(&asked, qi);
    let secret = s.secrets.typed.entry(key.clone()).or_insert_with(blank);
    let joined = secret.expose_secret(|held| format!("{held}{pasted}"));
    secret.replace_str(&joined);
    tx.focus(s.chat().key(&format!("other-{}", on_screen(&key))), true);
    true
}

pub(crate) fn answer_box(s: &App, asked: &str, qi: usize, q: &RequestQuestion, placeholder: &str, submit: Option<Submit>, k: &Kit) -> El {
    let key = typed_key(asked, qi);
    if !q.is_secret() {
        return own_words(s, key, placeholder, submit, k);
    }
    let empty = blank();
    let secret = s.secrets.typed.get(&key).unwrap_or(&empty);
    let field = s.chat().key(&format!("other-{}", on_screen(&key)));
    let shown = secret.is_revealed() && s.secrets.revealed_in.as_ref() == Some(&Field::drawn(s, &key));
    let (lens, eye) = (key.clone(), key.clone());
    let input = secret_input(secret, k.text(theme::BODY))
        .key(field.clone())
        .chain_on_focus_change(super::chat_pane::focused(s.chat().id))
        .label(if q.question.is_empty() { "Secret answer".to_string() } else { q.question.clone() })
        .w_full()
        .px(12.0)
        .py(8.0)
        .color(theme::ink())
        .placeholder("Your answer", theme::ink3())
        .on_secret_edit(move |s: &mut App| s.secrets.typed.entry(lens.clone()).or_insert_with(blank));
    let send: Option<Rc<dyn Fn(&mut App)>> = submit.map(|send| {
        Rc::new(move |s: &mut App| {
            if let Some(words) = s.secrets.typed.get(&key).filter(|x| filled(x)).map(|x| x.expose_secret(str::to_string)) {
                send(s, words);
            }
        }) as Rc<dyn Fn(&mut App)>
    });
    let input = match send {
        // Shown in another place, which has the one field that's plain to read.
        _ if secret.is_revealed() && !shown => {
            let to = field.clone();
            row().grow(1.0).min_w(0.0).px(12.0).py(8.0).key(format!("{field}-hidden")).label("Secret answer, shown elsewhere").child(rune::text("••••••••").font(k.text(theme::BODY)).color(theme::ink2())).on_press(move |s: &mut App, tx: &mut Tx| {
                s.secrets.conceal(None);
                tx.focus(to.clone(), true);
            })
        }
        Some(go) => {
            let enter = go.clone();
            col().grow(1.0).min_w(0.0).clip_soft(0.0).child(input.on_submit(move |s: &mut App, _: &mut Tx| go(s))).on_key_preview(move |s: &mut App, ev: &KeyEvent, _: &mut Tx| {
                let plain = (ev.key == Key::Enter && ev.mods == Mods::default()) || super::waiting::keyboard_return(ev);
                if plain {
                    enter(s);
                }
                plain
            })
        }
        None => col().grow(1.0).min_w(0.0).clip_soft(0.0).child(input),
    };
    let at = Field::drawn(s, &eye);
    let size = agenthail_ui::form::target(k.text_size(28.0));
    let toggle = col()
        .key(format!("reveal-{}", on_screen(&eye)))
        .role("button")
        .label(if shown { "Hide answer" } else { "Show answer" })
        .focusable(true)
        .size(size, size)
        .shrink_by(0.0)
        .radius(theme::radius::CONTROL)
        .items_center()
        .justify_center()
        .hover(theme::hover())
        .child(icon(if shown { &glyphs::EYE_OFF } else { &glyphs::EYE }, k.text_size(16.0)).color(theme::ink2()))
        .press_on_return()
        .on_press(super::chat_pane::act(s.chat().id, move |s: &mut App, _: &mut Tx| {
            // One at a time, so none stays shown somewhere else.
            s.secrets.conceal(None);
            s.secrets.typed.entry(eye.clone()).or_insert_with(blank).set_revealed(!shown);
            s.secrets.revealed_in = Some(at.clone());
            // The press may have come from another pane, and going to one hides answers.
            s.secrets.shown_at = Some(here(s));
        }));
    row().w_full().items_center().pr(4.0).radius(theme::radius::CONTROL).fill(theme::raised()).border(1.0, theme::line()).child(input).child(toggle)
}
