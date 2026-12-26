use feed::paste::{self, Piece};
use rune::{ClipboardContent, El, Key, KeyEvent, Mark, MarkRange, PillStyle, TextEdit, Tx, col, row, text, text_input};
use rune_kit::{Button, ButtonVariant, Kit};

use super::chat_pane::within;
use crate::App;
use agenthail_ui::theme::{self, BODY, META, ink3, line, hover};

pub struct Editing {
    marker: String,
    pending: String,
    pub(super) edit: TextEdit,
}

pub(crate) fn edit(draft: &str) -> TextEdit {
    let store = paste::shared();
    let mut text = String::with_capacity(draft.len());
    let mut marks = Vec::new();
    for piece in store.pieces(draft) {
        match piece {
            Piece::Plain(plain) => text.push_str(&plain),
            Piece::Token(marker) => {
                let start = text.len();
                text.push_str(&paste::label(store.text(&marker).unwrap_or_default()));
                marks.push(MarkRange { start, end: text.len(), mark: Mark::Pill(marker) });
            }
        }
    }
    let mut out = TextEdit::new(text);
    if !marks.is_empty() {
        out.set_marks(marks);
    }
    out
}

// An open edit lives under its own marker so every draft read, save and merge carries it.
pub fn draft(s: &App) -> String {
    let mut store = paste::shared();
    let Some(open) = &s.chat().paste else { return store.draft(&s.chat().composer.text, s.chat().composer.pills()) };
    store.restore(&open.pending, &open.edit.text);
    store.draft(&s.chat().composer.text, s.chat().composer.pills().map(|(r, id)| (r, if id == open.marker { open.pending.as_str() } else { id })))
}

pub fn expand(draft: &str) -> String {
    paste::shared().expand(draft)
}

pub fn tokenized(text: &str) -> String {
    if !paste::is_long(text) {
        return text.to_string();
    }
    paste::shared().add(text).unwrap_or_else(|| text.to_string())
}

/// Whether this pane is showing an older prompt nobody has changed. Opening its pasted text isn't a change.
pub fn recalling(s: &App) -> bool {
    s.chat().recall.as_ref().is_some_and(|r| !r.edited && expand(&r.shown) == expand(&draft(s)))
}

/// What this pane's message box holds that hasn't been sent, not an older prompt it's showing.
pub fn unsent(s: &App) -> String {
    match &s.chat().recall {
        Some(r) if recalling(s) => r.unsent.clone(),
        _ => draft(s),
    }
}

/// Shows an older prompt without saving it over the unsent words.
pub fn recall(s: &mut App, look: feed::complete::Look) {
    let unsent = unsent(s);
    set_composer(s, &unsent);
    let focused = s.chat().composer.focused;
    s.chat_mut().composer = edit(look.prompt());
    s.chat_mut().composer.focused = focused;
    s.chat_mut().recall = Some(super::chat_pane::Recall { look, shown: draft(s), unsent, edited: false });
}

/// Puts the unsent words back in place of an older prompt.
pub fn end_recall(s: &mut App) {
    if s.chat().recall.is_some() {
        let unsent = unsent(s);
        set_composer(s, &unsent);
    }
}

/// Replaces the message box and saves it at once, so only typing can leave it ahead of the saved draft.
pub fn set_composer(s: &mut App, text: &str) {
    finish(s);
    s.chat_mut().recall = None;
    let focused = s.chat().composer.focused;
    s.chat_mut().composer = edit(text);
    s.chat_mut().composer.focused = focused;
    if let Some(id) = s.chat().composer_for.clone() {
        let draft = draft(s);
        s.drafts.set(&id, &draft);
        s.chat_mut().agreed = draft;
    }
}

fn insert(s: &mut App, content: &ClipboardContent) -> bool {
    let pasted = content.text();
    if !paste::is_long(pasted) {
        return false;
    }
    let Some(marker) = paste::shared().add(pasted) else { return false };
    s.chat_mut().composer.insert_pill(marker, &paste::label(pasted));
    true
}

pub fn unfocused(s: &mut App, content: &ClipboardContent, tx: &mut Tx) {
    let Some(id) = crate::over::composer_target(s) else { return };
    if super::secret::paste_into(s, &id, content.text(), tx) || !crate::session(s, &id).is_some_and(|x| x.capabilities.send && !x.read_only) {
        return;
    }
    if !(super::attach::paste(s, content) || insert(s, content)) {
        if content.text().is_empty() {
            return;
        }
        s.chat_mut().composer.paste(content.text());
    }
    s.chat_mut().composer.focused = true;
    tx.focus(s.chat().key("composer"), false);
}

pub fn field(s: &App, input: El) -> El {
    let pane = s.chat().id;
    input
        .on_input_paste(move |s: &mut App, content, _: &mut Tx| within(s, pane, |s| super::attach::paste(s, content) || insert(s, content)).unwrap_or(true))
        .on_pill_press(move |s: &mut App, id, _, tx: &mut Tx| {
            super::chat_pane::activate(s, pane);
            within(s, pane, |s| open(s, id, tx)).unwrap_or(true)
        })
        .pill_copy_text(|id| paste::shared().text(id).map(str::to_string))
        .pill_style(|_| PillStyle::new().bg(hover()).fg(theme::ink()).ring(line(), 1.0).radius(5.0))
}

pub(crate) fn open(s: &mut App, marker: &str, tx: &mut Tx) -> bool {
    let reopened = s.chat().paste.as_ref().filter(|p| p.marker == marker).map(|p| p.pending.clone());
    finish(s);
    let there = |m: &str| s.chat().composer.pills().any(|(_, id)| id == m);
    let Some(marker) = std::iter::once(marker).chain(reopened.as_deref()).find(|m| there(m)) else { return false };
    let Some(pasted) = paste::shared().text(marker).map(str::to_string) else { return false };
    let Some(pending) = paste::shared().add(&pasted) else { return false };
    let mut edit = TextEdit::new(pasted);
    edit.focused = true;
    s.chat_mut().composer.focused = false;
    s.chat_mut().paste = Some(Editing { marker: marker.to_string(), pending, edit });
    tx.focus(s.chat().key("paste-editor"), false);
    true
}

pub fn unsent_draft(u: &feed::composer::Unsent) -> String {
    u.draft.clone().filter(|d| expand(d).trim() == u.text).unwrap_or_else(|| u.text.clone())
}

pub fn settle(s: &mut App) {
    if s.chat().paste.as_ref().is_some_and(|p| !p.edit.focused) {
        finish(s);
    }
}

fn done(s: &mut App, tx: &mut Tx) {
    finish(s);
    s.chat_mut().composer.focused = true;
    tx.focus(s.chat().key("composer"), false);
}

pub fn finish(s: &mut App) {
    let Some(done) = s.chat_mut().paste.take() else { return };
    let edited = done.edit.text.clone();
    paste::shared().restore(&done.pending, &edited);
    let Some(range) = s.chat().composer.pills().find(|(_, id)| *id == done.marker).map(|(r, _)| r) else { return };
    if paste::shared().text(&done.marker) == Some(edited.as_str()) {
        return;
    }
    let (caret, before) = (s.chat().composer.focus, s.chat().composer.text.len());
    let marker = (!edited.is_empty()).then_some(done.pending);
    match marker {
        Some(marker) => s.chat_mut().composer.replace_with_pill(range.clone(), marker, &paste::label(&edited)),
        None => {
            s.chat_mut().composer.set_selection(range.start, range.end);
            s.chat_mut().composer.insert(&edited);
        }
    }
    let after = s.chat().composer.text.len();
    s.chat_mut().composer.set_caret(if caret > range.start { (caret + after).saturating_sub(before) } else { caret });
}

fn key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let closes = ev.key == Key::Escape || ev.key == Key::Enter && (ev.mods.cmd || ev.mods.ctrl);
    if closes {
        done(s, tx);
    }
    closes
}

pub fn editor(s: &App, k: &Kit) -> Option<El> {
    let pane = s.chat().id;
    let editing = s.chat().paste.as_ref().filter(|_| !crate::shell::swipe::peeking(s))?;
    let input = text_input(&editing.edit, k.text(BODY.mono()))
        .key(s.chat().key("paste-editor"))
        .label("Pasted text")
        .w_full()
        .h(320.0)
        .px(10.0)
        .py(8.0)
        .radius(6.0)
        .fill(hover())
        .border(1.0, line())
        .color(theme::ink())
        .on_edit(move |s: &mut App| s.chats.edit(pane, |p| p.paste.as_mut().map(|e| &mut e.edit)))
        .on_input_key(super::chat_pane::keyed(pane, key))
        .chain_on_focus_change(super::chat_pane::focused(pane));
    let done = Button::new("Done").variant(ButtonVariant::Contrast).build(k).key("paste-done").on_press(super::chat_pane::act(pane, done));
    Some(
        col()
            .key("paste-edit")
            .w_full()
            .gap(8.0)
            .padding(10.0)
            .child(input)
            .child(row().w_full().items_center().child(text(paste::label(&editing.edit.text)).font(k.text(META)).color(ink3())).child(super::spacer()).child(done)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_with_a_token_shows_its_label_as_a_pill_and_sends_the_paste() {
        let pasted = "line\n".repeat(12);
        let marker = paste::shared().add(&pasted).unwrap();
        let e = edit(&format!("before {marker} after"));
        assert_eq!(e.text, "before Pasted text · 12 lines after");
        assert_eq!(e.pills().map(|(_, id)| id.to_string()).collect::<Vec<_>>(), vec![marker.clone()]);
        assert_eq!(paste::shared().draft(&e.text, e.pills()), format!("before {marker} after"));
    }

    #[test]
    fn only_long_text_becomes_a_token() {
        assert_eq!(tokenized("short"), "short");
        let long = "x".repeat(700);
        let marker = tokenized(&long);
        assert_ne!(marker, long);
        assert_eq!(expand(&marker), long);
    }

    #[test]
    fn a_plain_draft_stays_plain() {
        let e = edit("just words");
        assert_eq!(e.text, "just words");
        assert_eq!(e.pills().count(), 0);
        assert_eq!(paste::shared().draft(&e.text, e.pills()), "just words");
    }
}
