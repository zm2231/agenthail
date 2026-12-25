use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use feed::catalog::{OpenRequest, RequestQuestion};
use rune::{El, Key, KeyEvent, Mods, SecretInput, Tx, col, icon, row, secret_input};
use rune_kit::{Kit, glyphs};

use super::waiting::{Submit, own_words, typed_key};
use crate::App;
use agenthail_ui::theme;

const UNLISTED_KEPT_SECS: f64 = 600.0;

#[derive(Default)]
pub struct Secrets {
    typed: HashMap<String, SecretInput>,
    asked: HashMap<String, Asked>,
    shown_at: Option<Place>,
}

#[derive(Clone, PartialEq)]
struct Place {
    route: Option<agenthail_ui::nav::Route>,
    panel: Option<String>,
}

struct Asked {
    session: String,
    unlisted: Option<f64>,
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

    fn conceal(&mut self, request: Option<&str>) {
        for (key, secret) in &mut self.typed {
            if request.is_none_or(|r| request_of(key) == Some(r)) {
                secret.set_revealed(false);
            }
        }
    }
}

pub(crate) fn forget(s: &mut App, request: &str) {
    s.secrets.typed.retain(|key, _| request_of(key) != Some(request));
    s.typed.retain(|key, _| request_of(key) != Some(request));
    s.secrets.asked.remove(request);
    super::waiting::forget_picks(s, request);
}

fn blank() -> SecretInput {
    SecretInput::empty().multiline()
}

pub(crate) fn has_words(s: &App, request: &OpenRequest, qi: usize, q: &RequestQuestion) -> bool {
    let key = typed_key(&request.id, qi);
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

pub(crate) fn words(s: &App, request: &OpenRequest, qi: usize, q: &RequestQuestion) -> Option<String> {
    let key = typed_key(&request.id, qi);
    if !has_words(s, request, qi, q) {
        None
    } else if q.is_secret() {
        s.secrets.typed.get(&key).map(|x| x.expose_secret(str::to_string))
    } else {
        s.typed.get(&key).map(|t| t.text.trim().to_string())
    }
}

pub(crate) fn forget_words(s: &mut App, request: &str, qi: usize) -> bool {
    let key = typed_key(request, qi);
    let secret = s.secrets.typed.remove(&key).is_some_and(|x| filled(&x));
    s.typed.remove(&key).is_some_and(|t| !t.text.trim().is_empty()) || secret
}

fn in_decisions(s: &App) -> impl Iterator<Item = (&str, &str)> {
    s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).flat_map(|d| d.requests.iter().map(|r| (r.id.as_str(), d.session_id.as_str())))
}

pub(crate) fn ordinary_typed(s: &mut App) -> HashMap<String, rune::TextEdit> {
    let listed = s.requests.values().flatten().chain(s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).flat_map(|d| &d.requests));
    let ordinary: HashSet<String> = listed.filter(|r| r.known_ordinary()).map(|r| r.id.clone()).collect();
    s.typed.drain().filter(|(key, _)| request_of(key).is_some_and(|r| ordinary.contains(r))).collect()
}

pub(crate) fn follow(s: &mut App) {
    let place = Some(Place {
        route: s.route().cloned(),
        panel: crate::over::panel::is_open(s).then(|| s.selected().and_then(|id| crate::session(s, id)).map(|x| super::panel::selected(s, x))).flatten(),
    });
    if s.secrets.shown_at != place {
        s.secrets.shown_at = place;
        s.secrets.conceal(None);
    }
    if s.secrets.typed.is_empty() && s.typed.is_empty() {
        s.secrets.asked.clear();
        return;
    }
    let shown = s.requests.iter().flat_map(|(id, open)| open.iter().map(|r| (r.id.as_str(), id.as_str())));
    let open: HashMap<String, String> = in_decisions(s).chain(shown).map(|(request, session)| (request.to_string(), session.to_string())).collect();
    let typed: HashSet<String> = s.secrets.typed.keys().chain(s.typed.keys()).filter_map(|key| request_of(key)).map(str::to_string).collect();
    s.secrets.asked.retain(|request, _| typed.contains(request));
    for request in typed {
        if let Some(session) = open.get(&request) {
            s.secrets.asked.insert(request, Asked { session: session.clone(), unlisted: None });
            continue;
        }
        let now = s.clock;
        let going = s.secrets.asked.get(&request).is_some_and(|asked| super::answers::sending(s, &asked.session, &request));
        match s.secrets.asked.get_mut(&request) {
            Some(Asked { session, unlisted: unlisted @ None }) => {
                *unlisted = Some(now);
                let session = feed::composer::current(&s.rekeyed, session).to_string();
                crate::fetch_requests(s, &session);
            }
            Some(asked) if going => asked.unlisted = None,
            Some(Asked { unlisted: Some(since), .. }) if now - *since < UNLISTED_KEPT_SECS => {}
            _ => forget(s, &request),
        }
    }
}

pub(crate) fn listed(s: &mut App, session: &str, requests: &[OpenRequest], fetched_at: std::time::Instant) {
    if s.secrets.asked.is_empty() {
        return;
    }
    let current = |id: &str| feed::composer::current(&s.rekeyed, id).to_string();
    if s.requests_at.iter().any(|(id, newest)| *newest > fetched_at && current(id) == current(session)) {
        return;
    }
    let closed: Vec<String> = s.secrets.asked.iter().filter(|(request, asked)| current(&asked.session) == current(session) && !requests.iter().any(|r| r.id == **request) && !in_decisions(s).any(|(id, _)| id == request.as_str())).map(|(request, _)| request.clone()).collect();
    for request in closed {
        // The daemon leaves out a question while it passes on an answer, and puts it back if that's refused.
        if !super::answers::sending(s, session, &request) && !super::answers::unproven(s, session, &request, fetched_at) {
            forget(s, &request);
        }
    }
}

pub(crate) fn away(s: &mut App) {
    if agenthail_ui::form::follows_width() && s.secrets.showing() {
        s.secrets.conceal(None);
        agenthail_ui::wake::poke();
    }
}

/// Its answer was sent. A comment being written isn't part of that.
pub(crate) fn forget_sent(s: &mut App, request: &str) {
    let key = crate::over::inbox::comment_key(request);
    let kept = s.typed.remove(&key).map(|comment| (comment, s.secrets.asked.remove(request)));
    forget(s, request);
    if let Some((comment, asked)) = kept {
        s.typed.insert(key, comment);
        // Without whose question it is, it would be cleaned up while no list has the question.
        asked.map(|asked| s.secrets.asked.insert(request.to_string(), asked));
    }
}

pub(crate) fn refused(s: &mut App, request: &str) {
    s.secrets.conceal(Some(request));
}

pub(crate) fn paste_into(s: &mut App, session: &str, pasted: &str, tx: &mut Tx) -> bool {
    let Some(request) = crate::session(s, session).and_then(|x| super::waiting::open_request(s, x)).filter(|r| r.asks_secret()).cloned() else { return false };
    let Some(qi) = request.questions.iter().flatten().position(RequestQuestion::is_secret) else { return false };
    if request.uses_pager() {
        s.asks.turn_to(&request.id, qi);
    }
    let key = typed_key(&request.id, qi);
    let secret = s.secrets.typed.entry(key.clone()).or_insert_with(blank);
    let joined = secret.expose_secret(|held| format!("{held}{pasted}"));
    secret.replace_str(&joined);
    tx.focus(s.chat().key(&format!("other-{key}")), true);
    true
}

fn request_of(key: &str) -> Option<&str> {
    key.split_once('|').map(|(request, _)| request)
}

pub(crate) fn answer_box(s: &App, request: &OpenRequest, qi: usize, q: &RequestQuestion, placeholder: &str, submit: Option<Submit>, k: &Kit) -> El {
    let key = typed_key(&request.id, qi);
    if !q.is_secret() {
        return own_words(s, key, placeholder, submit, k);
    }
    let empty = blank();
    let secret = s.secrets.typed.get(&key).unwrap_or(&empty);
    let shown = secret.is_revealed();
    let (lens, eye) = (key.clone(), key.clone());
    let input = secret_input(secret, k.text(theme::BODY))
        .key(s.chat().key(&format!("other-{key}")))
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
    let size = agenthail_ui::form::target(k.text_size(28.0));
    let toggle = col()
        .key(format!("reveal-{eye}"))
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
        .on_press(move |s: &mut App| {
            s.secrets.typed.entry(eye.clone()).or_insert_with(blank).toggle_visibility();
        });
    row().w_full().items_center().pr(4.0).radius(theme::radius::CONTROL).fill(theme::raised()).border(1.0, theme::line()).child(input).child(toggle)
}
