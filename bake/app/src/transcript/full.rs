use agenthail_ui::icons;
use rune::{El, text};
use rune_kit::Kit;

use super::{Cx, action, toggle_in};
use crate::App;
use crate::history::{Loading, copy_full, load_body, sighted};
use feed::blocks::Kind;

pub(super) fn body_tools_copying(cx: &Cx, item: &feed::Item, mut head: El, copy: String, k: &Kit) -> El {
    let cut = item.truncated && item.body_ref.is_some();
    let behind = item.body_ref.is_some() && cx.pane.transcript.behind(&item.id);
    if (cut || behind) && !cx.pane.held {
        let (sid, iid) = (cx.session.to_string(), item.id.clone());
        head = match cx.pane.expanding.get(&item.id) {
            Some(Loading::Missed(m)) => head
                .child(text(m.note.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::fail()).truncate().max_w(320.0))
                .children(m.retry.then(|| action(format!("full-{}", item.id), &icons::ROTATE, "Try again", k).on_press(move |s: &mut App| load_body(s, &sid, &iid, None, true)))),
            _ if behind => head,
            Some(Loading::Pending(..)) => head.child(text("Loading all of it…").font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3())),
            None => head.child(action(format!("full-{}", item.id), &icons::CHEVRON_DOWN, "Show all", k).on_press(move |s: &mut App| load_body(s, &sid, &iid, None, true))),
        };
    }
    let copying = action(format!("copy-{}", item.id), &icons::COPY, "Copy", k);
    head.child(if cut || behind { copying.on_press(copy_full(cx.session.to_string(), item.id.clone())) } else { copying.on_press(crate::history::copy(copy)) })
}

pub(super) fn loads_on_sight(cx: &Cx, item: &feed::Item) -> bool {
    item.kind == "toolResult" && item.body_ref.is_some() && !cx.pane.held
}

pub(super) fn on_sight(cx: &Cx, item: &feed::Item, shown: El) -> El {
    if !loads_on_sight(cx, item) {
        return shown;
    }
    let (sid, iid) = (cx.session.to_string(), item.id.clone());
    shown.on_visible(move |s: &mut App, visible, _| sighted(s, &sid, &iid, visible))
}

pub(super) fn open_entry(id: String, block: String, session: String, cut: Vec<String>) -> impl Fn(&mut App) + 'static {
    let toggled = toggle_in(id.clone(), block);
    move |s: &mut App| {
        toggled(s);
        if s.open.contains(&id) {
            for item in &cut {
                load_body(s, &session, item, None, false);
            }
        }
    }
}

pub(crate) fn on_screen(s: &App, session: &str, item: &str) -> bool {
    let Some(pane) = s.panes.get(session) else { return false };
    let found = pane.blocks.iter().enumerate().find_map(|(at, block)| match &block.kind {
        Kind::Work(work) => work.entries.iter().find(|e| e.bodies().iter().any(|(_, i)| i.id == item)).map(|entry| (at, block, work, entry)),
        _ => None,
    });
    let Some((at, block, work, entry)) = found else { return false };
    let drawn = s.open.contains(&block.id) || !work.folds || (work.live && work.waiting.iter().any(|w| w == entry.id()));
    drawn && s.open.contains(&format!("entry:{}", entry.id())) && pane.rows.iter().any(|(w, rows)| rows.contains(&at) && crate::ui::window::shows_session(s, *w, session))
}
