use feed::catalog::Session;
use feed::decisions::Decision;
use rune::{El, ScrollSpec, col};
use rune_kit::Kit;

use crate::App;
use crate::icons;

use super::panel::Entry;

pub const DECISIONS: &str = "decisions";

pub fn open<'a>(s: &'a App, x: &Session) -> Vec<&'a Decision> {
    let me = feed::composer::current(&s.rekeyed, &x.id);
    let Some(found) = &s.ov.inbox.inbox else { return Vec::new() };
    let mut list: Vec<&Decision> = found.decisions.iter().filter(|d| !d.session_id.is_empty() && feed::composer::current(&s.rekeyed, &d.session_id) == me && crate::over::need_acts::answers(d) && !crate::over::need_acts::stale(s, d)).collect();
    for p in s.ov.d.projects.iter().filter(|p| p.lead.as_deref().is_some_and(|l| feed::composer::current(&s.rekeyed, l) == me)) {
        for d in crate::over::crew_asks(s, &p.key) {
            if !list.iter().any(|o| o.id() == d.id()) {
                list.push(d);
            }
        }
    }
    list
}

pub fn entries(s: &App, x: &Session) -> Vec<Entry> {
    let n = open(s, x).len();
    if n == 0 {
        return Vec::new();
    }
    vec![Entry { id: DECISIONS.to_string(), title: format!("Decisions · {n}"), icon: &icons::HAND, closes: false }]
}

pub fn body(s: &App, x: &Session, _: &str, k: &Kit) -> El {
    col()
        .key("panel-decisions")
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w_full().pt(12.0).children(open(s, x).into_iter().map(|d| crate::over::decisions::ask_card(s, d, k))))
}
