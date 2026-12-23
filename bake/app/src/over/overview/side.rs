use rune::{El, Tx, col, el, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use rune_theme_opencode::icons;

use feed::derive::overview::{AGENTS_CAP, Lead, Standing, lead};
use feed::projects::{self, Offer, Worktree};

use agenthail_ui::theme::{self, radius, space, BODY, BODY_STRONG, CAPTION, META};
use super::parts;
use crate::marks::Mark;
use crate::over::projects::Job;
use agenthail_ui::nav::Route;
use crate::over::Project;
use crate::over::nav::go;
use crate::App;

pub const AGENTS: &str = "overview-agents";
const HELD_ROWS: usize = 3;

pub fn glyph(st: Standing, k: &Kit) -> El {
    let mark = match st {
        Standing::WaitingOnYou => Mark::YourMove,
        Standing::Working => Mark::Working,
        Standing::WaitingOnOthers => Mark::OnAgent,
        Standing::Queued => Mark::Queued,
        Standing::Idle => {
            let side = k.text_size(14.0);
            return el().size(side, side);
        }
    };
    crate::marks::glyph(mark, k)
}

fn held(s: &App, p: &Project, lead: &str, k: &Kit) -> Option<El> {
    let held = s.ov.d.held_by(lead);
    if held.is_empty() {
        return None;
    }
    let fold = format!("{}/held", p.key);
    let open = s.ov.open_lanes.contains(&fold);
    let mut c = col().w_full().gap(space::S2).child(parts::words(format!("Holds {}", held.len()), META, theme::ink3(), k).pb(space::S2));
    for w in held.iter().take(if open { held.len() } else { HELD_ROWS }) {
        let key = w.key();
        c = c.child(
            row()
                .key(format!("held-{}-{}", w.ledger_key(), w.id))
                .w_full()
                .gap(space::S8)
                .px(space::S4)
                .py(space::S4)
                .radius(radius::CONTROL)
                .hover(theme::hover())
                .on_press(move |s: &mut App| go(s, Route::Work { key: key.clone() }))
                .child(parts::words(crate::over::plain(&w.text), META, theme::ink(), k).truncate().grow(1.0).min_w(0.0))
                .child(parts::words(crate::over::ui::mini_shown(w).1, CAPTION, theme::ink3(), k)),
        );
    }
    if held.len() > HELD_ROWS {
        let label = if open { "Show fewer".to_string() } else { format!("{} more", held.len() - HELD_ROWS) };
        c = c.child(parts::text_button(&label, "held-more".into(), k).on_press(move |s: &mut App| super::catchup::toggle(s, &fold)));
    }
    Some(c)
}

pub fn lead_block(s: &App, p: &Project, archived: bool, k: &Kit) -> El {
    let pk = p.key.clone();
    let c = col().key("overview-lead").w_full().gap(space::S8);
    match lead(p) {
        Lead::Live(id) => {
            let x = s.ov.d.session(id);
            let st = x.map_or(Standing::Idle, |x| feed::derive::overview::standing(x, &s.ov.needs, s.ov.d.now));
            let gist = x.map(|x| crate::over::lead::waiting_words(&s.ov.d.gist(x))).unwrap_or_default();
            let head = row().w_full().gap(space::S8).items_center().child(parts::words(super::lead_name(s, p), BODY_STRONG, theme::ink(), k).truncate().shrink().min_w(0.0)).child(parts::pill("Lead", k)).child(crate::over::ui::spacer()).child(glyph(st, k));
            let chat = id.to_string();
            let open = crate::ui::quiet_button(Button::new("Open chat"), k).control_size(ControlSize::Small).on_press(move |s: &mut App| go(s, Route::session(chat.clone()))).build(k).key("lead-open").w_full();
            c.child(head).children((!gist.is_empty()).then(|| parts::words(gist, META, theme::ink2(), k).wrap().max_lines(2))).children(held(s, p, id, k)).child(open)
        }
        Lead::Pending { surface, note } => {
            let change = parts::text_button("Change lead…", "lead-change".into(), k).on_press(move |s: &mut App, tx: &mut Tx| crate::over::projects::set_lead(s, &pk, tx));
            let c = c.child(parts::heading("Lead", None, k)).child(parts::words("Starting…", BODY_STRONG, theme::ink(), k)).child(parts::words(format!("{} · {surface} · {note}", p.lead_name), META, theme::ink2(), k).wrap());
            let c = if archived { c } else { c.child(crate::over::project::pending_composer(s, &p.key, &p.lead_name, 0.0, k)) };
            c.child(row().child(change))
        }
        Lead::None => {
            let set = crate::ui::quiet_button(Button::new("Set lead…"), k).control_size(ControlSize::Small).disabled(archived).on_press(move |s: &mut App, tx: &mut Tx| crate::over::projects::set_lead(s, &pk, tx)).build(k).key("lead-set");
            c.child(parts::heading("Lead", None, k)).child(parts::words("No lead. A lead plans the work and runs the agents.", META, theme::ink2(), k).wrap()).child(row().child(set))
        }
    }
}

fn agent_row(s: &App, x: &feed::catalog::Session, st: Standing, k: &Kit) -> El {
    let id = x.id.clone();
    let asks = !s.ov.d.asks(&x.id).iter().all(|a| a.answer.is_some()) || feed::derive::sessions::listed_need(x, &s.ov.needs);
    let end = feed::derive::turn_end::turn_end(x, asks);
    let on_others = end.label.starts_with("Waiting on ") && !end.label.starts_with("Waiting on you");
    let said = crate::over::lead::waiting_words(&end.label);
    let second = match st {
        Standing::WaitingOnYou if !on_others => Some(parts::words(said, META, theme::you(), k)),
        Standing::WaitingOnYou | Standing::WaitingOnOthers => Some(parts::words(said, META, theme::ink3(), k)),
        _ => None,
    };
    row()
        .key(format!("agent-{}", x.id))
        .w_full()
        .min_h(agenthail_ui::form::target(0.0))
        .gap(space::S8)
        .px(edge())
        .py(space::S4)
        .radius(radius::CONTROL)
        .items_center()
        .hover(theme::hover())
        .on_press(move |s: &mut App| go(s, Route::session(id.clone())))
        .children((!agenthail_ui::form::touch()).then(|| glyph(st, k)))
        .child(col().grow(1.0).min_w(0.0).child(parts::words(s.ov.d.title(x), BODY, theme::ink(), k).truncate()).children(second.map(|e| e.truncate())))
        .children((agenthail_ui::form::touch() && st != Standing::Idle).then(|| glyph(st, k)))
        .child(parts::words(s.ov.d.ago(&x.last_active), CAPTION, theme::ink3(), k))
}

pub fn agents(s: &App, p: &Project, k: &Kit) -> Option<El> {
    let list = s.ov.d.agents(p, &s.ov.needs);
    if list.is_empty() {
        return None;
    }
    let working = list.iter().filter(|(_, st)| *st == Standing::Working).count();
    let mut c = col().key(AGENTS).w_full().gap(space::S2).child(parts::heading("Agents", (working > 0).then(|| format!("{working} working")), k).pb(space::S4));
    c = c.children(list.iter().take(AGENTS_CAP).map(|(x, st)| agent_row(s, x, *st, k)));
    let all = p.sessions.len();
    if list.len() > AGENTS_CAP {
        let key = p.key.clone();
        c = c.child(parts::text_button(&format!("All chats ({all}) →"), "agents-all".into(), k).on_press(move |s: &mut App| {
            s.ov.sessions_project = Some(key.clone());
            go(s, crate::over::sessions::route());
        }));
    }
    Some(c)
}

fn worktree_row(s: &App, x: &feed::catalog::Session, w: &Worktree, k: &Kit) -> El {
    let id = x.id.clone();
    let cleaning = s.ov.projects.cleaning.contains(&id);
    let kept = s.ov.projects.kept.get(&id).cloned();
    let title = crate::over::ui::short_title(&s.ov.d.title(x), 28);
    let ago = s.ov.d.ago(&x.last_active);
    let shows = (&id, cleaning, &kept, &title, &ago, format!("{w:?}"), k.text_size(1.0).to_bits());
    agenthail_ui::rows::memo(format!("worktree-{id}"), shows, || worktree_card(id.clone(), cleaning, kept.clone(), &format!("{title} · {ago}"), w, k))
}

fn worktree_card(id: String, cleaning: bool, kept: Option<String>, about: &str, w: &Worktree, k: &Kit) -> El {
    let offer = w.offer();
    let clean = Job::Clean { session: id.clone(), ignored: Vec::new() };
    let mut choices = vec![match &offer {
        Offer::Remove => ("Remove…", "remove", clean, projects::confirm_worktree(w)),
        Offer::Check | Offer::Ignored(_) => ("Check again…", "check", clean, projects::confirm_worktree(w)),
    }];
    if let Offer::Ignored(paths) = &offer {
        choices.push(("Remove anyway…", "ignored", Job::Clean { session: id.clone(), ignored: paths.clone() }, projects::confirm_ignored(w, paths)));
    }
    let mut actions = row().gap(space::S4).items_center();
    for (label, tag, job, confirm) in choices {
        let button = parts::text_button(if cleaning { "Removing…" } else { label }, format!("worktree-{id}-{tag}"), k);
        actions = actions.child(if cleaning { button } else { button.on_press(move |s: &mut App| crate::over::projects::ask(s, confirm.clone(), job.clone(), None)) });
    }
    let why = w.hint.as_ref().map(|h| h.reason.clone()).filter(|_| offer != Offer::Remove);
    let mut second = row().w_full().gap(space::S4).items_center();
    if offer != Offer::Remove {
        second = second.child(parts::dot(5.0, theme::ink3()));
    }
    second = second.child(parts::words(about.to_string(), META, theme::ink3(), k).truncate().shrink().min_w(0.0));
    col()
        .key(format!("worktree-{id}"))
        .w_full()
        .gap(space::S2)
        .px(space::S4)
        .py(space::S4)
        .radius(radius::CONTROL)
        .hover(theme::hover())
        .child(row().w_full().gap(space::S8).items_center().child(parts::words(w.name().to_string(), BODY, theme::ink(), k).truncate().grow(1.0).min_w(0.0)).child(actions))
        .child(second)
        .children(why.map(|r| parts::words(r, META, theme::ink3(), k).wrap()))
        .children(kept.map(|n| parts::words(n, META, theme::fail(), k).wrap()))
}

fn edge() -> f32 {
    if agenthail_ui::form::touch() { 0.0 } else { space::S4 }
}

fn disclosure(id: &str, label: String, fold: String, open: bool, k: &Kit) -> El {
    row()
        .key(id.to_string())
        .w_full()
        .min_h(agenthail_ui::form::target(0.0))
        .gap(space::S8)
        .px(edge())
        .py(space::S4)
        .radius(radius::CONTROL)
        .items_center()
        .hover(theme::hover())
        .on_press(move |s: &mut App| super::catchup::toggle(s, &fold))
        .child(rune::icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(theme::ink3()))
        .child(parts::words(label, BODY, theme::ink2(), k))
}

pub fn worktrees(s: &App, key: &str, k: &Kit) -> Option<El> {
    let rows = projects::settled_rows(&s.ov.d.sessions, crate::over::worktrees::archived(s, key), key);
    let failed = crate::over::worktrees::error(s, key);
    if rows.is_empty() && failed.is_none() {
        return None;
    }
    let fold = format!("{key}/worktrees");
    let open = s.ov.open_lanes.contains(&fold);
    let mut c = col().key("overview-worktrees").w_full().gap(space::S2);
    if !rows.is_empty() {
        c = c.child(disclosure("worktrees-disclosure", format!("Worktrees · {} left behind", rows.len()), fold, open, k));
    }
    if let Some(error) = failed {
        let again = Button::new("Retry").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(crate::over::worktrees::changed).build(k).key("worktrees-retry");
        c = c.child(row().w_full().gap(space::S8).items_center().child(parts::words(format!("Couldn't read the worktrees of archived chats: {error}"), META, theme::fail(), k).wrap().grow(1.0).min_w(0.0)).child(again));
    }
    if open {
        c = c.children(rows.iter().map(|(x, w)| worktree_row(s, x, w, k)));
    }
    Some(c)
}

pub fn earlier(s: &App, key: &str, k: &Kit) -> Option<El> {
    let fold = format!("{key}/earlier");
    let open = s.ov.open_lanes.contains(&fold);
    let folders = s.ov.d.record(key).map_or(0, |r| r.checkouts.len());
    let listed = s.ov.d.project(key).map_or(0, |p| p.sessions.len());
    let chats = s.ov.d.record(key).map_or(0, |r| (r.session_count.max(0) as usize).saturating_sub(listed));
    let mut parts = Vec::new();
    if chats > 0 {
        parts.push(format!("{chats} chat{}", if chats == 1 { "" } else { "s" }));
    }
    if folders > 0 {
        parts.push(format!("{folders} folder{}", if folders == 1 { "" } else { "s" }));
    }
    if parts.is_empty() && agenthail_ui::form::touch() {
        return None;
    }
    let label = if parts.is_empty() { "Earlier".to_string() } else { format!("Earlier · {}", parts.join(", ")) };
    let mut c = col().key("overview-earlier").w_full().gap(space::S8).child(disclosure("earlier-disclosure", label, fold, open, k));
    if open {
        c = c.child(col().w_full().gap(space::S12).pl(space::S8).child(crate::over::earlier::section(s, key, k)).children(crate::over::earlier::folders(s, key, k)));
    }
    Some(c)
}
