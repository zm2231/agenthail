use agenthail_ui::icons;
use rune::{El, text};
use rune_kit::Kit;

use super::{Cx, action, toggle_in};
use crate::App;
use crate::history::{Loading, copy_full, load_body, sighted};

pub(super) fn body_tools_copying(cx: &Cx, item: &feed::Item, mut head: El, copy: String, k: &Kit) -> El {
    let cut = item.truncated && item.body_ref.is_some();
    let behind = item.body_ref.is_some() && cx.pane.transcript.behind(&item.id);
    if behind && !cx.pane.held {
        if let Some(Loading::Missed(m)) = cx.pane.expanding.get(&item.id) {
            let (sid, iid) = (cx.session.to_string(), item.id.clone());
            head = head
                .child(text(m.note.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::fail()).truncate().max_w(320.0))
                .children(m.retry.then(|| action(format!("full-{}", item.id), &icons::ROTATE, "Try again", k).on_press(move |s: &mut App| load_body(s, &sid, &iid, None, true))));
        }
    }
    if cut && !cx.pane.held {
        let (sid, iid) = (cx.session.to_string(), item.id.clone());
        head = match cx.pane.expanding.get(&item.id) {
            Some(Loading::Pending(..)) => head.child(text("Loading all of it…").font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3())),
            Some(Loading::Missed(m)) => head
                .child(text(m.note.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::fail()).truncate().max_w(320.0))
                .children(m.retry.then(|| action(format!("full-{}", item.id), &icons::ROTATE, "Try again", k).on_press(move |s: &mut App| load_body(s, &sid, &iid, None, true)))),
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
        let open = s.open.contains(&id);
        for item in &cut {
            if open {
                load_body(s, &session, item, None, false);
            } else if let Some(pane) = s.panes.get_mut(&session) {
                pane.seen.remove(item);
            }
        }
    }
}
