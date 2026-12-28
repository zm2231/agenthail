use feed::catalog::Session;
use feed::decisions::Decision;
use agenthail_ui::theme::{radius, space};
use rune::{El, ScrollSpec, col, text};
use rune_kit::Kit;

use crate::App;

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

fn shown<'a>(s: &'a App, x: &Session) -> (Vec<&'a Decision>, bool) {
    let mine = super::session::waits_for_answer(s, x);
    let me = feed::composer::current(&s.rekeyed, &x.id);
    let listed = open(s, x).into_iter().filter(|d| !mine || feed::composer::current(&s.rekeyed, &d.session_id) != me).collect();
    (listed, mine)
}

pub fn count(s: &App, x: &Session) -> usize {
    let (listed, mine) = shown(s, x);
    let own = if mine { super::waiting::questions(&super::waiting::open_requests(s, x)).max(1) } else { 0 };
    listed.len() + own
}

pub fn entries(s: &App, x: &Session) -> Vec<Entry> {
    let n = count(s, x);
    vec![Entry { id: DECISIONS.to_string(), title: if n == 0 { "Decisions".to_string() } else { format!("Decisions · {n}") }, closes: false }]
}

/// What an empty list says: that nothing waits only where that was read and still holds.
fn nothing(s: &App, x: &Session, k: &Kit) -> El {
    use super::answers::{Checked, check_again, checked};
    let checked = checked(s, &x.id);
    let (words, detail) = match (feed::gone::away(x), &checked) {
        (Some(away), _) => away,
        (None, Checked::Fine) => ("Nothing waiting on you".into(), "Questions from this chat land here and stay until you answer them.".into()),
        (None, Checked::Reading) => ("Checking what this chat waits on…".into(), String::new()),
        (None, Checked::Failed(why)) => ("Couldn't check what this chat waits on".into(), why.clone()),
    };
    let id = x.id.clone();
    let again = matches!((feed::gone::away(x), checked), (None, Checked::Failed(_))).then(|| rune_kit::Button::new("Try again").variant(rune_kit::ButtonVariant::Neutral).on_press(move |s: &mut App| check_again(s, &id)).build(k).key("decisions-again"));
    col()
        .key("panel-decisions")
        .w_full()
        .grow(1.0)
        .items_center()
        .justify_center()
        .gap(space::S8)
        .padding(space::S24)
        .child(text(words).font(k.text(agenthail_ui::theme::BODY_STRONG)).color(agenthail_ui::theme::ink2()).wrap().max_w(320.0))
        .children((!detail.is_empty()).then(|| text(detail).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()).wrap().max_w(260.0)))
        .children(again)
}

pub fn body(s: &App, x: &Session, _: &str, k: &Kit) -> El {
    let (listed, mine) = shown(s, x);
    let mine = mine.then(|| col().w_full().pb(space::S12).child(col().key("own-asks").w_full().radius(radius::CARD).fill(agenthail_ui::theme::you_wash()).child(super::waiting::waiting_card(s, x, super::waiting::question, false, k))));
    if listed.is_empty() && mine.is_none() {
        return nothing(s, x, k);
    }
    let name = super::spot::Spot::drawn(s).key("panel-decisions");
    let list = col().w_full().h_full().scroll(ScrollSpec { stick_bottom: false });
    super::spot::Spot::drawn(s).column(s, "panel-decisions", &x.id, crate::shell::beside::scrolls(&name, list, 0.0), col().w_full().px(super::panel::INSET).gap(space::S12).pt(space::S4).pb(space::S48).children(mine).children(listed.into_iter().map(|d| crate::over::decision_card::card(s, d, None, k, k))))
}
