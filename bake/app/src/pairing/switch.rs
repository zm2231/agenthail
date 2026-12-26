use feed::computers;
use feed::moved::Move;
use serde_json::Value;

use super::Pairing;
use crate::App;
use crate::over::layout;

pub fn to(s: &mut App, host: &str) {
    let kept = kept(s);
    if computers::with(|b| b.choose(host)) != Some(true) {
        return;
    }
    let moved = s.pair.at.replace(host.to_string()).filter(|from| from != host);
    restart(s, kept, moved.as_deref().map(|from| Move { from, to: host }));
}

pub fn signed_out(s: &mut App) {
    let kept = kept(s);
    (s.pair.sheet, s.pair.back) = (false, false);
    restart(s, kept, None);
}

fn kept(s: &mut App) -> Value {
    crate::ui::chat_pane::each(s, crate::ui::paste::finish);
    crate::ui::window::keep_drafts(s);
    serde_json::from_str(&layout::encode(s)).unwrap_or(Value::Null)
}

fn restart(s: &mut App, kept: Value, moved: Option<Move>) {
    crate::kept::switched();
    let mut next = crate::beginning(s.ov.persist);
    next.clock = s.clock;
    next.attach.cache = s.attach.cache.take();
    next.new_session = s.new_session.take();
    next.pair = Pairing { invite: s.pair.invite.take(), adding: s.pair.adding, sheet: s.pair.sheet, code: s.pair.code, back: s.pair.back, error: s.pair.error.take(), standing: std::mem::take(&mut s.pair.standing), ..Pairing::default() };
    next.pair.at = s.pair.at.take();
    next.pair.removed_by = s.pair.removed_by.take();
    next.pair.link = std::mem::replace(&mut s.pair.link, rune::TextEdit::new(""));
    let moved_id = |id: &str| moved.as_ref().map_or_else(|| id.to_string(), |m| m.id(id));
    // What's typed and picked is kept by its question's chat and id. Only the chat is called something else over there.
    let named = |key: &str| key.split_once('|').map_or_else(|| key.to_string(), |(chat, rest)| format!("{}|{rest}", moved_id(chat)));
    next.picks = s.picks.drain().map(|(key, picks)| (named(&key), picks)).collect();
    next.asks.quotes = s.asks.quotes.drain().map(|(key, quote)| (named(&key), quote)).collect();
    next.asks.comment_views = s.asks.comment_views.drain().map(|(key, view)| (named(&key), feed::basis::ViewPin { session_id: moved_id(&view.session_id), ..view })).collect();
    next.typed = crate::ui::secret::ordinary_typed(s).into_iter().map(|(key, text)| (named(&key), text)).collect();
    s.asks.carry(&mut next.asks, &named, &moved_id);
    crate::over::inbox::carry(s, &mut next, moved.as_ref());
    crate::shell::panes::carry(s, &mut next);
    let drawer = s.ov.drawer.open;
    let kept = match &moved {
        Some(moved) => moved.layout(kept),
        None => kept,
    };
    *s = next;
    crate::ui::connect::start(s);
    layout::apply(s, &kept);
    crate::over::nav::restored(s);
    crate::shell::narrow::resumed(s, drawer);
    crate::ui::new_session::carried(s, moved.as_ref());
    s.ov.arrange();
    layout::save(s);
    crate::ui::text_size::left();
    crate::look::moved();
    crate::settings::moved(!super::unpaired());
}
