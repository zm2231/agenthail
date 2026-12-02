use feed::decisions::Decision;
use rune::{El, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::App;
use crate::over::decisions::{ReviewShown, shown_review_buttons};
use crate::over::ui::{META, base, needs_color};
use crate::over::{Need, NeedKind, Target, open_target};

#[derive(Hash)]
pub enum Acts {
    Review { id: String, rev: u64, shown: ReviewShown },
    OpenOnly,
    Pr(Option<String>),
    Primary { open: bool },
    Answer { id: String, open: bool },
}

pub(crate) fn first_for<'a>(s: &'a App, session: &str) -> Option<&'a Decision> {
    s.ov.inbox.inbox.as_ref()?.decisions.iter().find(|d| d.session_id == session && !d.is_review())
}

pub fn answering<'a>(s: &'a App, n: &Need) -> Option<&'a feed::decisions::Decision> {
    if !matches!(n.target, Target::Session(_)) || !matches!(n.kind, NeedKind::Question | NeedKind::Approval) {
        return None;
    }
    backing(s, n).filter(|d| answers(d))
}

fn current(s: &App, session: &str, d: &Decision) -> bool {
    if !crate::over::request_led(s, session) {
        return true;
    }
    let held: Vec<&feed::catalog::OpenRequest> = s.requests.get(session).into_iter().flatten().filter(|r| !s.is_settled(&r.id)).collect();
    let sorted = |ids: Vec<&str>| -> Vec<String> {
        let mut ids: Vec<String> = ids.into_iter().map(String::from).collect();
        ids.sort();
        ids
    };
    sorted(held.iter().filter(|r| r.kind == "ask").map(|r| r.id.as_str()).collect()) == sorted(d.requests.iter().filter(|r| r.kind == "ask").map(|r| r.id.as_str()).collect())
        && d.requests.iter().filter(|r| r.kind != "ask").all(|r| held.iter().any(|h| h.id == r.id))
}

pub fn stale(s: &App, d: &Decision) -> bool {
    !d.session_id.is_empty() && !d.is_review() && !current(s, &d.session_id, d)
}

pub fn backing<'a>(s: &'a App, n: &Need) -> Option<&'a Decision> {
    match &n.target {
        Target::Session(session) => first_for(s, session).filter(|d| current(s, session, d)),
        Target::Work(key) => crate::over::listed_review(s, key),
        Target::Project(_) => None,
    }
}

pub fn backed(s: &App) -> std::collections::HashSet<String> {
    s.ov.needs.iter().filter_map(|n| backing(s, n)).map(Decision::id).collect()
}

pub fn focus_answers(s: &App) -> Option<String> {
    if s.screen != crate::Screen::Now || s.ov.now_brief {
        return None;
    }
    backing(s, s.ov.needs.get(s.ov.need_ix)?).map(Decision::id)
}

pub fn replies(s: &App, d: &Decision) -> bool {
    d.is_parked() && !d.session_id.is_empty() && !crate::closed(s, &d.session_id)
}

fn answers(d: &Decision) -> bool {
    !d.is_review() && d.answerable && !d.requests.is_empty()
}

pub fn panel(s: &App, n: &Need, tag: &str, k: &Kit, main_kit: &Kit) -> Option<El> {
    let d = backing(s, n)?;
    if s.ov.inbox.open.as_deref() != Some(d.id().as_str()) {
        return None;
    }
    if answers(d) {
        return Some(crate::over::decisions::answer_panel(s, d, k, main_kit));
    }
    replies(s, d).then(|| crate::over::decisions::reply_panel(s, tag, d, &s.ov.d.shown_who(d).unwrap_or_else(|| "A session".into()), k))
}

#[derive(Hash, Default)]
pub struct Extras {
    id: String,
    rev: u64,
    accept: Option<(&'static str, bool, bool)>,
    reply: Option<bool>,
    not_now: Option<(String, bool)>,
    pr: Option<(u64, String)>,
    lines: Vec<String>,
    notes: Vec<String>,
}

impl Extras {
    pub fn of(s: &App, n: &Need) -> Extras {
        let Some(d) = backing(s, n) else { return Extras::default() };
        let st = &s.ov.inbox;
        let id = d.id();
        let acting = st.acting.contains(&id);
        let unconfirmed = st.unconfirmed.contains(&d.hold_key());
        let shift = crate::over::inbox::shift_target(s).map(Decision::id).as_deref() == Some(id.as_str());
        let mut lines: Vec<String> = d.recommended_lines().into_iter().map(|(q, a)| format!("{} → {a}", crate::over::plain(&q))).collect();
        if !d.holds_up.is_empty() {
            lines.push(format!("Holds up {}", d.holds_up.len()));
        }
        if d.is_parked() && !d.work_title.is_empty() && crate::over::plain(&d.work_title) != n.title {
            lines.insert(0, crate::over::plain(&d.work_title));
        }
        if d.is_review() {
            let said = crate::over::plain(&d.reason_text());
            if !said.trim().is_empty() && said != n.title {
                lines.push(said);
            }
            lines.extend(d.proof_line());
        }
        if !d.covers.is_empty() {
            lines.push(format!("Covers {} items", d.covers.len()));
            lines.extend(d.covers.iter().map(|c| crate::over::plain(if c.work_title.is_empty() { &c.reason } else { &c.work_title })));
        }
        Extras {
            accept: d.recommended().map(|_| (if acting { "Answering…" } else if unconfirmed { "Sent, not confirmed" } else { "Accept recommended" }, acting || unconfirmed, shift)),
            reply: (replies(s, d) && !answers(d)).then(|| st.open.as_deref() == Some(id.as_str())),
            not_now: (!d.is_review()).then(|| (d.not_now_label(&st.unconfirmed), acting || d.open_dismissals(&st.unconfirmed).is_empty())),
            pr: match (n.kind, &n.target) {
                (NeedKind::CiFailing, Target::Work(key)) => s.ov.d.work.get(key).and_then(|w| s.ov.d.failing_pr(w)).or_else(|| s.ov.d.review_pr(d)),
                (NeedKind::Check, _) if d.is_review() => s.ov.d.review_pr(d),
                _ => None,
            }
            .map(|p| (p.number, p.url))
            .filter(|(_, url)| url.starts_with("https://") || url.starts_with("http://")),
            lines,
            notes: [Some(d.request_error.clone()).filter(|e| !e.trim().is_empty()), crate::over::inbox::note_of(st, d).filter(|_| !d.is_review())].into_iter().flatten().fold(Vec::new(), |mut all, n| {
                if !all.contains(&n) {
                    all.push(n);
                }
                all
            }),
            rev: st.drawn.borrow_mut().of(&id, d),
            id,
        }
    }

    pub fn buttons(&self, s: &App, n: &Need, size: ControlSize, tag: &str, mut r: El, k: &Kit) -> El {
        let Some(d) = backing(s, n).filter(|d| d.id() == self.id).cloned() else { return r };
        if let Some((label, disabled, shift)) = self.accept {
            let dd = d.clone();
            let mut accept = Button::new(label).variant(ButtonVariant::Ghost).control_size(size).disabled(disabled).on_press(move |s: &mut App| crate::over::inbox::accept(s, &dd));
            if shift {
                accept = accept.shortcut("⇧↩");
            }
            r = r.child(accept.build(k).key(format!("{tag}-accept")));
        }
        if let Some(open) = self.reply {
            let dd = d.clone();
            r = r.child(Button::new(if open { "Hide" } else { "Reply…" }).variant(ButtonVariant::Ghost).control_size(size).on_press_tx(move |s: &mut App, tx: &mut rune::Tx| crate::over::inbox::toggle_open(s, &dd, tx)).build(k).key(format!("{tag}-reply-open")));
        }
        if let Some((number, url)) = self.pr.clone() {
            let label = if number > 0 { format!("Open PR #{number}") } else { "Open PR".into() };
            r = r.child(Button::new(label).variant(ButtonVariant::Ghost).control_size(size).on_press(move |_: &mut App| crate::open_link(&url)).build(k).key(format!("{tag}-pr")));
        }
        if let Some((label, disabled)) = &self.not_now {
            r = r.child(
                Button::new(label.clone())
                    .variant(ButtonVariant::Ghost)
                    .control_size(size)
                    .disabled(*disabled)
                    .help("Take this off Needs you without answering")
                    .on_press(move |s: &mut App| crate::over::inbox::not_now(s, &d))
                    .build(k)
                    .key(format!("{tag}-not-now")),
            );
        }
        r
    }

    pub fn details(&self, k: &Kit) -> Option<El> {
        if self.lines.is_empty() && self.notes.is_empty() {
            return None;
        }
        let mut c = col().w_full().gap(3.0);
        for (i, l) in self.lines.iter().enumerate() {
            c = c.child(text(l.clone()).font(k.text(META)).color(base(k)).wrap().key(format!("need-detail-{i}")));
        }
        for note in &self.notes {
            c = c.child(text(note.clone()).font(k.text(META)).color(needs_color(k)).wrap());
        }
        Some(c)
    }
}

impl Acts {
    pub fn of(s: &App, n: &Need) -> Acts {
        let (work, listed) = match &n.target {
            Target::Work(key) => (s.ov.d.work.get(key), crate::over::listed_review(s, key)),
            _ => (None, None),
        };
        match (n.kind, work) {
            (NeedKind::Check | NeedKind::CiFailing, _) if let Some(d) = listed => {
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
            _ if backing(s, n).is_some_and(|d| replies(s, d) && !answers(d)) => Acts::OpenOnly,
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
                let r = r.child(Button::new(if *open { "Hide" } else { "Answer…" }).variant(ButtonVariant::Contrast).control_size(size).on_press_tx(toggle).build(k).key(key));
                if matches!(&n.target, Target::Session(id) if feed::decisions::outside_every_session(id)) { r } else { r.child(opens(ButtonVariant::Ghost)) }
            }
            Acts::Primary { open } => {
                let t = n.target.clone();
                let r = r.child(Button::new(n.kind.primary()).variant(ButtonVariant::Contrast).control_size(size).on_press(move |s: &mut App| open_target(s, &t)).build(k));
                if *open { r.child(opens(ButtonVariant::Ghost)) } else { r }
            }
        }
    }
}
