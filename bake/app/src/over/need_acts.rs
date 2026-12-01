use rune::{El, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::App;
use crate::over::decisions::{ReviewShown, shown_review_buttons};
use crate::over::{Need, NeedKind, Target, open_target};

#[derive(Hash)]
pub enum Acts {
    Review { id: String, rev: u64, shown: ReviewShown },
    OpenOnly,
    Pr(Option<String>),
    Primary { open: bool },
    Answer { id: String, open: bool },
}

pub fn answering<'a>(s: &'a App, n: &Need) -> Option<&'a feed::decisions::Decision> {
    let Target::Session(session) = &n.target else { return None };
    if !matches!(n.kind, NeedKind::Question | NeedKind::Approval) {
        return None;
    }
    let held: Option<Vec<&feed::catalog::OpenRequest>> = crate::over::request_led(s, session).then(|| s.requests.get(session).into_iter().flatten().filter(|r| !s.is_settled(&r.id)).collect());
    let shown = |d: &feed::decisions::Decision| {
        let Some(held) = &held else { return true };
        let has = |id: &str| held.iter().any(|r| r.id == id);
        match n.kind {
            NeedKind::Question => {
                let asks: Vec<&str> = held.iter().filter(|r| r.kind == "ask").map(|r| r.id.as_str()).collect();
                d.requests.len() == asks.len() && d.requests.iter().all(|r| asks.contains(&r.id.as_str()))
            }
            _ => d.requests.iter().all(|r| has(&r.id)),
        }
    };
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|d| d.session_id == *session && !d.is_review() && d.answerable && !d.requests.is_empty() && shown(d))
}

pub fn focus_answers(s: &App) -> Option<String> {
    if s.screen != crate::Screen::Now || s.ov.now_brief {
        return None;
    }
    answering(s, s.ov.needs.get(s.ov.need_ix)?).map(feed::decisions::Decision::id)
}

impl Acts {
    pub fn of(s: &App, n: &Need) -> Acts {
        let (work, listed) = match &n.target {
            Target::Work(key) => (s.ov.d.work.get(key), crate::over::listed_review(s, key)),
            _ => (None, None),
        };
        match (n.kind, work) {
            (NeedKind::Check, _) if let Some(d) = listed => {
                let id = d.id();
                let rev = s.ov.inbox.drawn.borrow_mut().of(&id, d);
                Acts::Review { id, rev, shown: ReviewShown::of(s, d, true) }
            }
            (NeedKind::Check, _) => Acts::OpenOnly,
            (NeedKind::CiFailing, Some(w)) => Acts::Pr(s.ov.d.failing_pr(w).map(|p| p.url).filter(|url| url.starts_with("https://") || url.starts_with("http://"))),
            _ if let Some(d) = answering(s, n) => {
                let id = d.id();
                Acts::Answer { open: s.ov.inbox.open.as_deref() == Some(id.as_str()), id }
            }
            _ => Acts::Primary { open: n.kind != NeedKind::CiFailing && !matches!(n.target, Target::Session(_)) },
        }
    }

    pub fn build(&self, s: &App, n: &Need, compact: bool, k: &Kit) -> El {
        let size = if compact { ControlSize::Small } else { ControlSize::Regular };
        let r = row().gap(6.0).items_center();
        let opens = |variant| {
            let t = n.target.clone();
            Button::new("Open").variant(variant).control_size(size).on_press(move |s: &mut App| open_target(s, &t)).build(k)
        };
        match self {
            Acts::Review { id, shown, .. } => {
                let Some(d) = (match &n.target {
                    Target::Work(key) => crate::over::listed_review(s, key),
                    _ => None,
                }) else {
                    return r;
                };
                let (da, dc) = (d.clone(), d.clone());
                let approve = move |s: &mut App| crate::over::inbox::review(s, &da, feed::review::Verdict::Approve, "");
                let changes = move |s: &mut App| crate::over::inbox::ask_changes(s, &dc);
                let key = format!("{}-{id}", if compact { "need-row" } else { "need-focus" });
                shown_review_buttons(shown, size, &key, r, k, approve, changes).child(opens(ButtonVariant::Ghost))
            }
            Acts::OpenOnly => r.child(opens(ButtonVariant::Contrast)),
            Acts::Pr(url) => {
                let (t, url) = (n.target.clone(), url.clone());
                r.child(
                    Button::new(n.kind.primary())
                        .variant(ButtonVariant::Contrast)
                        .control_size(size)
                        .on_press(move |s: &mut App| match &url {
                            Some(url) => crate::open_link(url),
                            None => open_target(s, &t),
                        })
                        .build(k),
                )
            }
            Acts::Answer { id, open } => {
                let Some(d) = answering(s, n).cloned() else { return r };
                let t = n.target.clone();
                let key = format!("{}-answer", if compact { format!("need-row-{id}") } else { "need-focus".into() });
                let toggle = move |s: &mut App, tx: &mut rune::Tx| {
                    if let Some(at) = s.ov.needs.iter().position(|n| n.target == t) {
                        s.ov.need_ix = at;
                    }
                    crate::over::inbox::toggle_open(s, &d, tx);
                    if s.ov.inbox.open.is_some() {
                        tx.scroll_into_view(format!("decision-answer-{}", d.id()));
                    }
                };
                r.child(Button::new(if *open { "Hide" } else { "Answer…" }).variant(ButtonVariant::Contrast).control_size(size).on_press_tx(toggle).build(k).key(key)).child(opens(ButtonVariant::Ghost))
            }
            Acts::Primary { open } => {
                let t = n.target.clone();
                let r = r.child(Button::new(n.kind.primary()).variant(ButtonVariant::Contrast).control_size(size).on_press(move |s: &mut App| open_target(s, &t)).build(k));
                if *open { r.child(opens(ButtonVariant::Ghost)) } else { r }
            }
        }
    }
}
