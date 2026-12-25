pub mod catchup;
pub(crate) mod lanes;
pub(crate) use lanes::in_your_move;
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
const HEADER: &str = "overview-header";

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

pub(crate) fn lead_name(s: &App, p: &Project) -> String {
    p.lead.as_deref().and_then(|id| s.ov.d.session(id)).map(|x| s.ov.d.title(x)).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| p.lead_name.clone())
}

fn lead_working(s: &App, p: &Project) -> bool {
    let Lead::Live(id) = lead(p) else { return false };
    s.ov.d.session(id).is_some_and(|x| feed::derive::overview::standing(x, &s.ov.needs, s.ov.d.now) == Standing::Working)
}

fn doing(s: &App, p: &Project) -> Option<String> {
    let Lead::Live(id) = lead(p) else { return None };
    let gist = crate::over::lead::waiting_words(&s.ov.d.gist(s.ov.d.session(id)?));
    Some(gist).filter(|g| !g.trim().is_empty())
}

fn touch_sentence(s: &App, p: &Project, k: &Kit) -> Option<El> {
    let name = lead_name(s, p);
    let busy = lead_working(s, p);
    let mut said: Vec<String> = Vec::new();
    match lead(p) {
        Lead::Live(_) if busy => said.extend(doing(s, p).map(|d| format!("{name}: {d}"))),
        Lead::Pending { .. } => said.push(format!("{name} is starting")),
        _ => {}
    }
    let others = working(s, p) - usize::from(busy);
    if others > 0 && said.is_empty() {
        said.push(format!("{others} agent{} working", if others == 1 { "" } else { "s" }));
    }
    let line = (!said.is_empty()).then(|| parts::words(said.join(" · "), META, theme::ink2(), k).wrap().max_lines(2).key("overview-sentence"));
    let saved = as_of(s).filter(|_| !crate::ui::connect::bar_shown(s)).map(|at| row().child(parts::words(at, META, theme::ink3(), k).key("overview-saved-at")));
    match (line, saved) {
        (None, None) => None,
        (Some(line), None) => Some(line),
        (line, saved) => Some(col().w_full().gap(space::S2).children(line).children(saved)),
    }
}

fn sentence(s: &App, p: &Project, k: &Kit) -> Option<El> {
    if agenthail_ui::form::touch() {
        return touch_sentence(s, p, k);
    }
    let name = lead_name(s, p);
    let said = match lead(p) {
        Lead::Live(_) => format!("Led by {name}"),
        Lead::Pending { .. } => format!("{name} is starting"),
        Lead::None => "No lead".into(),
    };
    let mut parts: Vec<El> = vec![clause(said, theme::ink2(), None, k)];
    let n = working(s, p);
    if n > 0 {
        parts.push(clause(format!("{n} working"), theme::ink2(), Some(side::AGENTS), k));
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
    Some(r)
}

fn catch_me_up(s: &App, p: &Project, archived: bool, k: &Kit) -> El {
    let key = p.key.clone();
    let live = p.lead.is_some() && !archived;
    let mut b = crate::ui::quiet_button(Button::new(crate::over::decisions::brief_label(s, &p.key)), k)
        .control_size(action_size())
        .disabled(!live || s.ov.inbox.briefs.get(&p.key).is_some_and(|b| b.asking))
        .on_press(move |s: &mut App| catchup::ask(s, &key));
    b = b.help(if live { crate::over::decisions::brief_help(s, &p.key) } else { "Set a lead first".into() });
    action(b.build(k)).key("overview-catch-me-up")
}

fn action_size() -> ControlSize {
    if agenthail_ui::form::touch() { ControlSize::Regular } else { ControlSize::Small }
}

fn action(e: El) -> El {
    if agenthail_ui::form::touch() { e.radius(radius::CARD) } else { e }
}

fn touch_header(s: &App, p: &Project, archived: bool, k: &Kit) -> El {
    let pk = p.key.clone();
    let new = crate::ui::quiet_button(Button::new("New chat"), k).control_size(action_size()).icon(&icons::PLUS).help("New chat ⌘N").disabled(archived).on_press(move |s: &mut App, tx: &mut Tx| crate::ui::new_session::open(s, crate::ui::new_session::project_prefill(s, &pk), tx));
    let menu = (!agenthail_ui::form::one_page()).then(|| crate::over::projects::menu_button(&p.key, k));
    let first = if lead(p) == Lead::None && !archived {
        let pk = p.key.clone();
        action(crate::ui::quiet_button(Button::new("Set lead…"), k).control_size(action_size()).on_press(move |s: &mut App, tx: &mut Tx| crate::over::projects::set_lead(s, &pk, tx)).build(k)).key("lead-set")
    } else {
        catch_me_up(s, p, archived, k)
    };
    let actions = row().key("overview-actions").gap(space::S8).items_center().child(first).child(action(new.build(k)).key("overview-new-chat")).children(menu).children(archived.then(|| parts::pill("Archived", k)));
    col()
        .key(HEADER)
        .w_full()
        .gap(space::S12)
        .pr(agenthail_ui::form::beside_clock())
        .children(sentence(s, p, k))
        .child(actions)
        .on_layout({
            let pane = s.chat().id;
            move |s: &mut App, r: [f32; 4]| {
                ui::keep_width(s, pane, HEADER, r[3]);
            }
        })
}

fn band(s: &App) -> Option<f32> {
    (agenthail_ui::form::beside_clock() > 0.0).then(|| top_pad() + ui::fit_width(s, HEADER).unwrap_or(0.0) + gap())
}

pub(crate) fn beside_clock(band: Option<f32>, e: El) -> El {
    match band {
        Some(above) => crate::shell::beside::head("board", above, e),
        None => e,
    }
}

fn top_pad() -> f32 {
    if agenthail_ui::form::touch() { space::S8 } else { space::S24 }
}

fn header(s: &App, p: &Project, archived: bool, k: &Kit) -> El {
    if agenthail_ui::form::touch() {
        return touch_header(s, p, archived, k);
    }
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
        return col().key("overview-header").w_full().gap(space::S12).children(sentence(s, p, k)).child(actions.children(archived));
    }
    let actions = actions.child(crate::over::projects::menu_button(&p.key, k));
    if agenthail_ui::form::short() {
        let archived = archived.then(|| parts::pill("Archived", k));
        return row().key("overview-header").w_full().gap(space::S16).items_center().children(sentence(s, p, k).map(|e| e.grow(1.0).w(1.0).min_w(0.0))).children(archived).child(actions);
    }
    col()
        .key("overview-header")
        .w_full()
        .gap(space::S4)
        .child(row().w_full().gap(space::S16).items_center().child(title).child(ui::spacer()).child(actions))
        .children(sentence(s, p, k).map(|e| e.pl(crate::marks::tile(k) + space::S12)))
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
                let title = parts::words(ui::short_title(&said, 140), BODY_STRONG, theme::ink(), k).wrap().max_lines(parts::title_lines(k));
                if n.full.is_empty() { title } else { title.help(n.full.clone()) }
            })
        })
        .child(wanted(n, k));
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
}

fn wanted(n: &Need, k: &Kit) -> El {
    let who = n.who.trim();
    let action = parts::words(n.wanted(), META, theme::you(), k);
    if who.is_empty() {
        return action;
    }
    if parts::title_lines(k) > 2 {
        return col().w_full().gap(space::S2).child(action).child(parts::words(who.to_string(), META, theme::ink3(), k).wrap().max_lines(2));
    }
    row().w_full().gap(space::S4).items_start().child(action).child(parts::words(format!("· {who}"), META, theme::ink3(), k).wrap().max_lines(2).shrink().min_w(0.0))
}

pub fn shows_card(s: &App, key: &str, id: &str) -> bool {
    your_move(&s.ov.needs, key).shown.into_iter().filter_map(|n| crate::over::need_acts::answering(s, n)).any(|d| d.id() == id)
}

fn decisions(s: &App, key: &str, band: Option<f32>, k: &Kit, main_kit: &Kit) -> Option<El> {
    let capped = your_move(&s.ov.needs, key);
    let total = capped.shown.len() + capped.hidden;
    if total == 0 {
        return None;
    }
    let count = s.ov.needs_in(key).filter(|n| *n > 0);
    let head = row().w_full().gap(space::S8).items_center().child(parts::words("Your move", TITLE, theme::ink(), k)).children(count.map(|n| parts::words(n.to_string(), META, theme::you(), k).key("your-move-count")));
    let mut c = col().key(YOUR_MOVE).w_full().gap(space::S12).child(beside_clock(band, head));
    for n in capped.shown {
        c = c.child(match crate::over::need_acts::answering(s, n) {
            Some(d) => crate::over::decisions::ask_card(s, d, main_kit),
            None => need_card(n, k),
        });
    }
    if capped.hidden > 0 {
        let label = if s.ov.needs_in(key).is_some() { format!("All {total} decisions →") } else { "All decisions →".to_string() };
        let key = key.to_string();
        c = c.child(parts::text_button(&label, "decisions-all".into(), k).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::project_view(key.clone(), agenthail_ui::nav::ProjectView::Decisions))));
    }
    Some(c)
}

fn fresh(s: &App, p: &Project, k: &Kit) -> El {
    let words = parts::words("No chats in this project yet.", BODY, theme::ink2(), k);
    if agenthail_ui::form::touch() {
        return col().key("overview-fresh").w_full().child(beside_clock(band(s), words));
    }
    let pk = p.key.clone();
    let new = crate::ui::quiet_button(Button::new("New chat"), k).control_size(ControlSize::Small).icon(&icons::PLUS).on_press(move |s: &mut App, tx: &mut Tx| crate::ui::new_session::open(s, crate::ui::new_session::project_prefill(s, &pk), tx)).build(k).key("fresh-new-chat");
    let pk = p.key.clone();
    let set = Button::new("Set lead…").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut App, tx: &mut Tx| crate::over::projects::set_lead(s, &pk, tx)).build(k).key("fresh-set-lead");
    col()
        .key("overview-fresh")
        .w_full()
        .gap(space::S12)
        .items_start()
        .child(words)
        .child(row().gap(space::S8).child(new).child(set))
}

fn is_fresh(s: &App, p: &Project, archived: bool) -> bool {
    !archived && p.sessions.is_empty() && lead(p) == Lead::None && !s.ov.d.has_work(&p.key) && !s.ov.d.rows.contains_key(&p.key)
}

fn gap() -> f32 {
    if agenthail_ui::form::touch() { space::S24 } else { space::S32 }
}

fn columns(s: &App, p: &Project, archived: bool, narrow: bool, k: &Kit, main_kit: &Kit) -> El {
    let loading = s.ov.d.rows.get(&p.key) == Some(&Rows::Loading) && !s.ov.d.has_work(&p.key);
    let touch = agenthail_ui::form::touch();
    let mut band = if touch { band(s) } else { None };
    let brief = if touch { catchup::brief(s, p, band, k, main_kit) } else { None };
    if brief.is_some() {
        band = None;
    }
    let your_move = decisions(s, &p.key, band, k, main_kit);
    if your_move.is_some() {
        band = None;
    }
    let main = col().key("overview-main").gap(gap()).children(brief).children(your_move);
    let main = if touch {
        main.children(lanes::touch_sections(s, p, band, k)).children(catchup::changed(s, p, k))
    } else {
        main.children(catchup::section(s, p, loading, k, main_kit)).child(lanes::section(s, p, k))
    };
    let live_lead = matches!(lead(p), Lead::Live(_) | Lead::None) && !archived;
    let side = col()
        .key("overview-side")
        .gap(gap())
        .children((!(touch && live_lead)).then(|| side::lead_block(s, p, archived, k)))
        .children(side::agents(s, p, k))
        .children(side::worktrees(s, &p.key, k))
        .children(side::earlier(s, &p.key, k));
    if narrow {
        return col().w_full().gap(gap()).child(main.w_full()).child(side.w_full());
    }
    row().w_full().gap(space::S32).items_start().child(main.grow(1.0).w(1.0).min_w(0.0).max_w(parts::MAIN_MAX)).child(side.w(parts::SIDE))
}

pub fn page(s: &App, cx: &mut Cx<App>, key: &str, main_kit: &Kit) -> El {
    let k = cx.kit();
    let Some((p, archived)) = project(s, key) else { return col() };
    let width = ui::fit_width(s, WIDTH).unwrap_or(crate::over::lanes::PAGE_MAX + 2.0 * space::S32);
    let narrow = width < parts::NARROW;
    let gutter = agenthail_ui::form::gutter(if width < parts::NARROW { space::S24 } else { space::S32 });
    let mut body = col().w_full().max_w(crate::over::lanes::PAGE_MAX).gap(gap()).px(gutter).pt(top_pad()).pb(space::S32).child(header(s, &p, archived, &k));
    body = if is_fresh(s, &p, archived) { body.child(fresh(s, &p, &k)) } else { body.child(columns(s, &p, archived, narrow, &k, main_kit)) };
    let scroll = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .on_layout({
            let pane = s.chat().id;
            move |s: &mut App, r: [f32; 4]| {
                ui::keep_width(s, pane, WIDTH, r[2]);
            }
        });
    let scroll = crate::shell::beside::scrolls_headed("board", scroll, 0.0);
    let scroll = if agenthail_ui::form::touch() { scroll.pr(0.0).scroll_edge_fade(space::S24) } else { scroll }.child(body);
    let mut main = crate::shell::swipe::measured(s, col().w_full().h_full().child(scroll), |s, r| {
        s.chat_mut().cover.set_top(r[1]);
        s.chat_mut().cover.set_bottom(r[1] + r[3]);
    });
    if let (Some(lead), false) = (&p.lead, archived) {
        let composer = crate::over::project::composer(s, &format!("Tell {}…", lead_name(s, &p)), lead, true, &k, main_kit).max_w(crate::over::lanes::PAGE_MAX).px(gutter).pt(space::S8);
        let crew = (!agenthail_ui::form::touch()).then(|| crate::over::lead::crew_line(s, lead, &k)).flatten();
        main = main.child(crate::shell::narrow::foot_of(col()).items_center().children(crew).child(composer));
    }
    let page = crate::over::project::page(s, key, main, &k);
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, Some(key), None, &k)), page, main_kit)
}
