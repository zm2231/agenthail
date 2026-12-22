pub mod catchup;
mod lanes;
pub(crate) mod parts;
mod side;

use rune::{Cx, El, ScrollSpec, Tx, col, row};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, KitCx};
use rune_theme_opencode::icons;

use feed::derive::Rows;
use feed::derive::overview::{Lead, Standing, lead, your_move};

use agenthail_ui::theme::{self, radius, space, BODY, BODY_STRONG, META, PAGE, TITLE};
use crate::App;
use crate::over::{Need, Project, ui};

const WIDTH: &str = "overview-width";
const YOUR_MOVE: &str = "overview-your-move";

fn project(s: &App, key: &str) -> Option<(Project, bool)> {
    if let Some(p) = s.ov.d.project(key) {
        return Some((p.clone(), false));
    }
    let r = s.ov.d.record(key).filter(|r| r.archived)?;
    let name = if r.display_name.is_empty() { r.id.clone() } else { r.display_name.clone() };
    Some((Project { key: r.id.clone(), name, lead: None, lead_name: "no lead".into(), lead_pending: None, reviews_with_lead: false, sessions: Vec::new(), last_active: r.last_active.clone() }, true))
}

fn as_of(s: &App) -> Option<String> {
    let at = s.ov.live.kept_at()?;
    let local = at.to_offset(crate::ui::session_ops::offset(at));
    Some(format!("as of {}", crate::ui::background::clock().show(local.hour(), local.minute())))
}

pub(crate) fn working(s: &App, p: &Project) -> usize {
    let lead = p.lead.as_deref().and_then(|id| s.ov.d.session(id)).filter(|x| feed::derive::sessions::live(x, &s.ov.needs));
    s.ov.d.agents(p, &s.ov.needs).iter().filter(|(_, st)| *st == Standing::Working).count() + usize::from(lead.is_some())
}

fn clause(label: String, color: rune::Color, target: Option<&'static str>, k: &Kit) -> El {
    let t = parts::words(label, META, color, k);
    match target {
        Some(to) => row().min_h(agenthail_ui::form::target(0.0)).items_center().radius(radius::PILL).hover(theme::hover()).on_press(move |_: &mut App, tx: &mut Tx| tx.scroll_into_view(to.to_string())).child(t),
        None => t,
    }
}

fn sentence(s: &App, p: &Project, needs: usize, k: &Kit) -> El {
    let mut parts: Vec<El> = Vec::new();
    parts.push(clause(
        match lead(p) {
            Lead::Live(_) => format!("{} leads", p.lead_name),
            Lead::Pending { .. } => format!("{} is starting", p.lead_name),
            Lead::None => "No lead".into(),
        },
        theme::ink2(),
        None,
        k,
    ));
    let n = working(s, p);
    if n > 0 {
        parts.push(clause(format!("{n} working"), theme::ink2(), Some(side::AGENTS), k));
    }
    if needs > 0 {
        parts.push(clause(feed::derive::text::needs_you(needs), theme::you(), Some(YOUR_MOVE), k));
    }
    if let Some(at) = s.ov.d.last_shipped(&p.key).filter(|at| s.ov.d.hours(at) < 24.0 * 7.0) {
        parts.push(clause(format!("shipped {} ago", s.ov.d.ago(&at)), theme::ink2(), None, k));
    }
    if let Some(at) = as_of(s) {
        parts.push(clause(at, theme::ink3(), None, k));
    }
    let mut r = row().key("overview-sentence").gap(space::S4).items_center().flex_wrap();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            r = r.child(parts::words("·", META, theme::ink3(), k));
        }
        r = r.child(part);
    }
    r
}

fn catch_me_up(s: &App, p: &Project, archived: bool, k: &Kit) -> El {
    let key = p.key.clone();
    let live = p.lead.is_some() && !archived;
    let mut b = crate::ui::quiet_button(Button::new(crate::over::decisions::brief_label(s, &p.key)), k)
        .control_size(ControlSize::Small)
        .disabled(!live || s.ov.inbox.briefs.get(&p.key).is_some_and(|b| b.asking))
        .on_press(move |s: &mut App| catchup::ask(s, &key));
    b = b.help(if live { crate::over::decisions::brief_help(s, &p.key) } else { "Set a lead first".into() });
    b.build(k).key("overview-catch-me-up")
}

fn header(s: &App, p: &Project, archived: bool, needs: usize, k: &Kit) -> El {
    let mut title = row().gap(space::S12).items_center().shrink().min_w(0.0).child(crate::marks::monogram(&p.name, k)).child(parts::words(p.name.clone(), PAGE, theme::ink(), k).truncate().shrink().min_w(0.0));
    if archived {
        title = title.child(parts::pill("Archived", k));
    }
    let new = IconButton::new(&icons::PLUS).variant(IconButtonVariant::Ghost).control_size(ControlSize::Small).label("New chat").help("New chat ⌘N").shortcut("⌘N").disabled(archived);
    let pk = p.key.clone();
    let new = new.on_press(move |s: &mut App, tx: &mut Tx| crate::ui::new_session::open(s, crate::ui::new_session::project_prefill(s, &pk), tx)).build(k).key("overview-new-chat");
    let actions = row().key("overview-actions").gap(space::S8).items_center().child(catch_me_up(s, p, archived, k)).child(new);
    if agenthail_ui::form::one_page() {
        let archived = archived.then(|| parts::pill("Archived", k));
        return col().key("overview-header").w_full().gap(space::S12).child(sentence(s, p, needs, k)).child(actions.children(archived));
    }
    let actions = actions.child(crate::over::projects::menu_button(&p.key, k));
    if agenthail_ui::form::short() {
        let archived = archived.then(|| parts::pill("Archived", k));
        return row().key("overview-header").w_full().gap(space::S16).items_center().child(sentence(s, p, needs, k).grow(1.0).w(1.0).min_w(0.0)).children(archived).child(actions);
    }
    col()
        .key("overview-header")
        .w_full()
        .gap(space::S4)
        .child(row().w_full().gap(space::S16).items_center().child(title).child(ui::spacer()).child(actions))
        .child(sentence(s, p, needs, k).pl(crate::marks::tile(k) + space::S12))
}

pub(crate) fn need_card(n: &Need, k: &Kit) -> El {
    let t = n.target.clone();
    let about = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(space::S4)
        .children({
            let said = Some(crate::over::preview(&n.title)).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| n.who.clone());
            (!said.trim().is_empty()).then(|| {
                let title = parts::words(ui::short_title(&said, 140), BODY_STRONG, theme::ink(), k).wrap().max_lines(2);
                if n.full.is_empty() { title } else { title.help(n.full.clone()) }
            })
        })
        .child(row().w_full().gap(space::S8).items_center().child(parts::words(n.wanted(), META, theme::you(), k)).child(ui::spacer()).child(parts::words(n.who.clone(), META, theme::ink3(), k).truncate().shrink()));
    let open = row().gap(space::S4).items_center().child(parts::words("Open", META, theme::you(), k)).child(rune::icon(&icons::CHEVRON_RIGHT, k.text_size(12.0)).color(theme::you()));
    row()
        .key(format!("project-need-{}", agenthail_ui::rows::target_id(&n.target)))
        .w_full()
        .gap(space::S16)
        .padding(space::S16)
        .radius(radius::CARD)
        .items_center()
        .fill(theme::you_wash())
        .hover(theme::hover())
        .on_press(move |s: &mut App, tx: &mut Tx| crate::over::open_need(s, &t, tx))
        .child(about)
        .child(open)
}

fn decisions(s: &App, key: &str, k: &Kit, main_kit: &Kit) -> Option<El> {
    let capped = your_move(&s.ov.needs, key);
    let total = capped.shown.len() + capped.hidden;
    if total == 0 {
        return None;
    }
    let head = row().w_full().gap(space::S8).items_center().child(parts::words("Your move", TITLE, theme::ink(), k)).children(s.ov.needs_in(key).map(|n| parts::words(n.to_string(), META, theme::you(), k)));
    let mut c = col().key(YOUR_MOVE).w_full().gap(space::S12).child(head);
    for n in capped.shown {
        c = c.child(match crate::over::need_acts::answering(s, n) {
            Some(d) => crate::over::decisions::ask_card(s, d, main_kit),
            None => need_card(n, k),
        });
    }
    if capped.hidden > 0 {
        let label = if s.ov.needs_in(key).is_some() { format!("All {total} decisions →") } else { "All decisions →".to_string() };
        let key = key.to_string();
        c = c.child(parts::text_button(&label, "decisions-all".into(), k).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::Project { key: key.clone(), view: agenthail_ui::nav::ProjectView::Decisions })));
    }
    Some(c)
}

fn fresh(p: &Project, k: &Kit) -> El {
    let pk = p.key.clone();
    let new = crate::ui::quiet_button(Button::new("New chat"), k).control_size(ControlSize::Small).icon(&icons::PLUS).on_press(move |s: &mut App, tx: &mut Tx| crate::ui::new_session::open(s, crate::ui::new_session::project_prefill(s, &pk), tx)).build(k).key("fresh-new-chat");
    let pk = p.key.clone();
    let set = Button::new("Set lead…").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App, tx: &mut Tx| crate::over::projects::set_lead(s, &pk, tx)).build(k).key("fresh-set-lead");
    col()
        .key("overview-fresh")
        .w_full()
        .gap(space::S12)
        .items_start()
        .child(parts::words("No chats in this project yet.", BODY, theme::ink2(), k))
        .child(row().gap(space::S8).child(new).child(set))
}

fn is_fresh(s: &App, p: &Project, archived: bool) -> bool {
    !archived && p.sessions.is_empty() && lead(p) == Lead::None && !s.ov.d.has_work(&p.key) && !s.ov.d.rows.contains_key(&p.key)
}

fn gap() -> f32 {
    if agenthail_ui::form::short() { space::S12 } else { space::S32 }
}

fn columns(s: &App, p: &Project, archived: bool, narrow: bool, k: &Kit, main_kit: &Kit) -> El {
    let loading = s.ov.d.rows.get(&p.key) == Some(&Rows::Loading) && !s.ov.d.has_work(&p.key);
    let main = col()
        .key("overview-main")
        .gap(gap())
        .children(decisions(s, &p.key, k, main_kit))
        .child(catchup::section(s, p, loading, k, main_kit))
        .child(lanes::section(s, &p.key, k));
    let side = col()
        .key("overview-side")
        .gap(space::S32)
        .child(side::lead_block(s, p, archived, k))
        .children(side::agents(s, p, k))
        .children(side::worktrees(s, &p.key, k))
        .child(side::earlier(s, &p.key, k));
    if narrow {
        return col().w_full().gap(space::S32).child(main.w_full()).child(side.w_full());
    }
    row().w_full().gap(space::S32).items_start().child(main.grow(1.0).w(1.0).min_w(0.0).max_w(parts::MAIN_MAX)).child(side.w(parts::SIDE))
}

pub fn page(s: &App, cx: &mut Cx<App>, key: &str, main_kit: &Kit) -> El {
    let k = cx.kit();
    let Some((p, archived)) = project(s, key) else { return col() };
    let width = ui::fit_width(s, WIDTH).unwrap_or(crate::over::lanes::PAGE_MAX + 2.0 * space::S32);
    let narrow = width < parts::NARROW;
    let gutter = agenthail_ui::form::gutter(if width < parts::NARROW { space::S24 } else { space::S32 });
    let needs = s.ov.needs_in(&p.key).unwrap_or_default();
    let mut body = col().w_full().max_w(crate::over::lanes::PAGE_MAX).gap(gap()).px(gutter).pt(if agenthail_ui::form::short() { space::S8 } else { space::S24 }).pb(space::S32).child(header(s, &p, archived, needs, &k));
    body = if is_fresh(s, &p, archived) { body.child(fresh(&p, &k)) } else { body.child(columns(s, &p, archived, narrow, &k, main_kit)) };
    let scroll = col()
        .key("board")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .on_layout(|s: &mut App, r: [f32; 4]| ui::keep_width(s, WIDTH, r[2]));
    let scroll = crate::shell::narrow::scrolls_beside_clock(scroll, 0.0).child(body);
    let mut main = crate::shell::swipe::measured(s, col().w_full().h_full().child(scroll), |s, r| {
        s.cover.set_top(r[1]);
        s.cover.set_bottom(r[1] + r[3]);
    });
    if let (Some(lead), false) = (&p.lead, archived) {
        let composer = crate::over::project::composer(s, &format!("Tell {}…", p.lead_name), lead, true, &k, main_kit).max_w(crate::over::lanes::PAGE_MAX).px(gutter).pt(space::S8);
        main = main.child(crate::shell::narrow::foot_of(col()).items_center().children(crate::over::lead::crew_line(s, lead, &k)).child(composer));
    }
    let page = crate::over::project::page(s, key, main, &k);
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, Some(key), None, &k)), page, main_kit)
}
