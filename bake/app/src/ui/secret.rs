use std::collections::{HashMap, HashSet};

use feed::catalog::{OpenRequest, RequestQuestion};
use rune::{El, SecretInput, Tx, col, icon, row, secret_input};
use rune_kit::{Kit, glyphs};

use super::waiting::{Submit, own_words, typed_key};
use crate::App;
use agenthail_ui::theme;

#[derive(Default)]
pub struct Secrets(HashMap<String, SecretInput>);

impl Secrets {
    #[cfg(test)]
    pub fn holds_words(&self) -> bool {
        self.0.values().any(filled)
    }
}

fn blank() -> SecretInput {
    SecretInput::empty().multiline()
}

pub(crate) fn has_words(s: &App, request: &OpenRequest, qi: usize, q: &RequestQuestion) -> bool {
    let key = typed_key(&request.id, qi);
    if request.options_only {
        false
    } else if q.is_secret() {
        s.secrets.0.get(&key).is_some_and(filled)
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
        s.secrets.0.get(&key).map(|x| x.expose_secret(str::to_string))
    } else {
        s.typed.get(&key).map(|t| t.text.trim().to_string())
    }
}

pub(crate) fn forget_words(s: &mut App, request: &str, qi: usize) -> bool {
    let key = typed_key(request, qi);
    let secret = s.secrets.0.remove(&key).is_some_and(|x| filled(&x));
    s.typed.remove(&key).is_some_and(|t| !t.text.trim().is_empty()) || secret
}

pub(crate) fn forget_closed(s: &mut App) {
    if s.secrets.0.is_empty() {
        return;
    }
    let decisions = s.ov.inbox.inbox.iter().flat_map(|i| &i.decisions).flat_map(|d| &d.requests);
    let open: HashSet<String> = s.requests.values().flatten().chain(decisions).map(|r| r.id.clone()).collect();
    s.secrets.0.retain(|key, _| request_of(key).is_some_and(|request| open.contains(request)));
}

pub(crate) fn forget_sent(s: &mut App, request: &str) {
    s.secrets.0.retain(|key, _| request_of(key) != Some(request));
}

fn request_of(key: &str) -> Option<&str> {
    key.rsplit_once('|').map(|(request, _)| request)
}

pub(crate) fn answer_box(s: &App, request: &OpenRequest, qi: usize, q: &RequestQuestion, placeholder: &str, submit: Option<Submit>, k: &Kit) -> El {
    let key = typed_key(&request.id, qi);
    if !q.is_secret() {
        return own_words(s, key, placeholder, submit, k);
    }
    let empty = blank();
    let secret = s.secrets.0.get(&key).unwrap_or(&empty);
    let shown = secret.is_revealed();
    let (lens, eye) = (key.clone(), key.clone());
    let input = secret_input(secret, k.text(theme::BODY))
        .key(format!("other-{key}"))
        .label(if q.question.is_empty() { "Secret answer".to_string() } else { q.question.clone() })
        .grow(1.0)
        .min_w(0.0)
        .px(12.0)
        .py(8.0)
        .color(theme::ink())
        .placeholder(placeholder.to_string(), theme::ink3())
        .on_secret_edit(move |s: &mut App| s.secrets.0.entry(lens.clone()).or_insert_with(blank));
    let input = match submit {
        Some(send) => input.on_submit(move |s: &mut App, _: &mut Tx| {
            if let Some(words) = s.secrets.0.get(&key).filter(|x| filled(x)).map(|x| x.expose_secret(str::to_string)) {
                send(s, words);
            }
        }),
        None => input,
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
        .on_press(move |s: &mut App| {
            s.secrets.0.entry(eye.clone()).or_insert_with(blank).toggle_visibility();
        });
    row().w_full().items_center().pr(4.0).radius(theme::radius::CONTROL).fill(theme::raised()).border(1.0, theme::line()).child(input).child(toggle)
}
