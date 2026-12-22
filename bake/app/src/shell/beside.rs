use std::cell::RefCell;
use std::collections::HashMap;

use agenthail_ui::form;
use agenthail_ui::nav::{ProjectView, Route};
use rune::{Drag, El, Phase, ScrollPos, Tx, el};

use crate::App;

const FLUNG: f32 = 50.0;

thread_local! {
    static AT: RefCell<HashMap<String, f32>> = RefCell::default();
}

pub fn remember(list: &str) -> impl Fn(ScrollPos) + 'static {
    let list = list.to_string();
    move |at| {
        AT.with_borrow_mut(|lists| match lists.get_mut(&list) {
            Some(y) => *y = at.offset[1],
            None => drop(lists.insert(list.clone(), at.offset[1])),
        });
    }
}

pub fn scrolls(list: &str, scroller: El, inset: f32) -> El {
    if !form::touch() {
        return scroller.key(list.to_string());
    }
    let scroller = scroller.key(list.to_string()).chain_scroll_offset(remember(list));
    match form::beside_clock() {
        0.0 => scroller,
        clock => scroller.w(form::column() - inset + clock).shrink_by(0.0).pr(inset + clock),
    }
}

pub fn strip<S: 'static>(key: &str, wide: f32, list: impl Fn(&S) -> Option<String> + 'static) -> El {
    el().key(key.to_string()).w(wide).a11y_hidden().claims_drag_axis(false).on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
        let Some(list) = list(s) else { return tx.live_only() };
        match d.phase {
            Phase::Down => d.data = AT.with_borrow(|lists| lists.get(&list).copied().unwrap_or_default()),
            Phase::Move => tx.scroll_to_y(list, d.data - d.dy),
            Phase::Up if d.velocity()[1].abs() > FLUNG && !d.cancelled() => tx.fling(list, [0.0, d.velocity()[1]]),
            Phase::Up => {}
        }
        tx.live_only();
    })
}

pub fn edge<S: 'static>(key: &str, wide: f32, list: impl Fn(&S) -> Option<String> + 'static) -> Option<El> {
    (wide > 0.0).then(|| strip(key, wide, list).pin(None, Some(0.0), Some(0.0), Some(0.0)))
}

pub fn page(s: &App) -> Option<String> {
    let list = match s.route() {
        None | Some(Route::Home) => "home-page",
        Some(Route::Project { view: ProjectView::Overview, .. }) => "board",
        Some(Route::Project { view: ProjectView::Decisions, .. }) => "decisions-page",
        Some(Route::Project { view: ProjectView::Work, .. }) => "lanes",
        Some(Route::Project { view: ProjectView::Page(_), .. } | Route::Page { .. }) => return None,
        Some(Route::Work { key }) => return Some(format!("work-{}-{}", key.ledger, key.id)),
        Some(Route::Sessions { .. }) => "sessions",
        Some(Route::Apps) => "extensions",
        Some(Route::NewSession { .. }) => "new-session",
        Some(Route::Session { .. }) => {
            let id = s.selected()?;
            return Some(if s.ov.d.session(id).is_some() { format!("transcript-{id}") } else { "gone-exchanges".into() });
        }
    };
    Some(list.into())
}

pub fn panel(s: &App) -> Option<String> {
    let x = s.ov.d.session(s.selected()?)?;
    let list = match crate::ui::panel::selected(s, x).as_str() {
        crate::ui::panel::OVERVIEW => "rail",
        crate::ui::panel::CHANGES => crate::ui::session::DIFF_SCROLL,
        crate::ui::panel_decisions::DECISIONS => "panel-decisions",
        _ => return None,
    };
    Some(list.into())
}

pub fn sidebar(_: &App) -> Option<String> {
    Some("sidebar-scroll".into())
}
