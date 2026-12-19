use rune::{Cx, El, ScrollSpec, TextEdit, Tx, col, row, text, text_input};
use rune_kit::shell::Toolbar;
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, KitCx, SegmentedControl};
use rune_theme_opencode::icons;

use feed::derive::board::{LANES, fold};
use feed::derive::digest::{HAPPENED, count, cut, pick};
use feed::derive::phase::phase;
use feed::derive::sessions::live;
use feed::derive::turn_end::turn_end;

use crate::over::{Line, Work, plain, short_id};
use crate::over::ui::{self, BODY, BODY_STRONG, TITLE, META, Room, base, strong, weak};
use crate::over::go;
use crate::{App, Screen};

const LEADING_START: &str = "project-leading-start";
const TRAILING_END: &str = "project-trailing-end";
const AVATAR: f32 = 18.0;
const AVATAR_GAP: f32 = 14.0;

fn variant(s: &App, key: &str, room: Room, k: &Kit) -> El {
    let id = key.to_string();
    let seg = SegmentedControl::new(&["Lead chat", "Board"], Some(if crate::over::layout::board_for(s, key) { 1 } else { 0 }))
        .label("Project view")
        .fit()
        .on_pick(move |s: &mut App, i, _| {
            crate::over::nav::set_board(s, &id, i == 1);
        })
        .build(k);
    let r = row().gap(6.0).items_center().child(seg);
    if room == Room::Labels { r.child(ui::ghost_keys(&["⌥⌘B"], k)) } else { r }
}

fn trailing_key(s: &App, key: &str, room: Room, k: &Kit) -> String {
    let brief = crate::over::decisions::brief_label(s, key);
    let panel = crate::over::panel::shown(s).is_some();
    format!("project-trailing-{room:?}-{:?}-{brief}-{panel}-{}", s.ov.needs_count(), k.text_size(1.0).to_bits())
}

fn room(s: &App, key: &str, name: &str, k: &Kit) -> Room {
    let (Some(start), Some(end)) = (ui::fit_width(s, LEADING_START), ui::fit_width(s, TRAILING_END)) else { return Room::Labels };
    let sep = rune::text::advance("/", k.text(BODY));
    let arrows = crate::over::nav::width(s);
    let shown = rune::text::advance(name, k.text(BODY_STRONG)).min(name_most(s));
    let crumb = rune::text::advance("Projects", k.text(BODY)) + sep + shown + 16.0;
    let title = arrows + AVATAR + AVATAR_GAP + crumb;
    let free = end - start - title.max(k.text_size(ui::TOOLBAR_TITLE_MIN)) - ui::toolbar_fade(k);
    ui::room(s, free, |room| trailing_key(s, key, room, k))
}

fn name_most(s: &App) -> f32 {
    (ui::CRUMB_MAX - crate::over::nav::width(s)).max(0.0)
}

fn toolbar(s: &App, key: &str, k: &Kit) -> Toolbar {
    let name = s.ov.d.project(key).map(|p| p.name.clone()).unwrap_or_default();
    let room = room(s, key, &name, k);
    let measure = trailing_key(s, key, room, k);
    let leading = row()
        .key("project-leading")
        .gap(crate::over::nav::GAP)
        .items_center()
        .shrink()
        .min_w(0.0)
        .children(crate::over::nav::arrows(s, k))
        .child(row().gap(AVATAR_GAP).items_center().shrink().min_w(0.0).child(ui::avatar(&name, &k)).child(ui::crumb_within(&[("Projects", false), (&name, true)], name_most(s), k)))
        .on_layout(|s: &mut App, r: [f32; 4]| ui::keep_width(s, LEADING_START, r[0]));
    let brief = if room == Room::Icons { crate::over::decisions::brief_icon(s, key, k) } else { crate::over::decisions::brief_button(s, key, k) };
    let start = if room == Room::Labels { ui::new_session_button(Some(key), k) } else { ui::new_session_icon(Some(key), k) };
    let needs = if room == Room::Icons { ui::needs_count_button(s, k) } else { ui::needs_button(s, k) };
    let trailing = row()
        .key("project-trailing")
        .gap(10.0)
        .items_center()
        .child(brief)
        .child(start)
        .child(variant(s, key, room, k))
        .child(crate::over::projects::menu_button(key, k))
        .child(needs)
        .children(crate::over::panel::shown(s).map(|_| crate::over::panel::button(s, k)))
        .on_layout(move |s: &mut App, b: [f32; 4]| {
            ui::keep_width(s, &measure, b[2]);
            ui::keep_width(s, TRAILING_END, b[0] + b[2]);
        });
    Toolbar::new().leading(leading).trailing(trailing)
}

pub fn work_card(s: &App, w: &Work, k: &Kit) -> El {
    let key = w.key();
    let phase = phase(w);
    let who = feed::derive::phase::card_word(w, &ui::short_title(&s.ov.d.whose_move(w), 22));
    let fit = format!("card-{}", w.id);
    let width = ui::fit_width(s, &fit);
    let title = plain(&w.text);
    let mini = ui::mini_shown(w);
    let last = w.timeline.last().map(|t| s.ov.d.ago(&t.at)).unwrap_or_default();
    let id = short_id(&w.id);
    let card = format!("w-{}-{}", w.ledger_key(), w.id);
    let yours = who == feed::derive::phase::move_of("You");
    let shows = (&key, phase, &who, width.map(f32::to_bits), &title, &mini, &last, &id);
    crate::over::rows::memo(card.clone(), shows, || {
        let open = key.clone();
        col()
            .key(card)
            .w_full()
            .gap(8.0)
            .padding(12.0)
            .radius(10.0)
            .fill(k.c.surface_base)
            .border(1.0, if yours { k.c.warning.icon.alpha(0.35) } else { ui::edge() })
            .hover(k.c.surface_raised_hover)
            .on_press(move |s: &mut App| go(s, Screen::Work(open.clone())))
            .child(ui::fitted(&fit, &title, width, BODY_STRONG.lh(19.0), strong(k), 2, k))
            .child(ui::mini_phase(mini.0, &mini.1, k))
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .items_center()
                    .child(text(who.clone()).font(k.text(if yours { META } else { META })).color(if yours { ui::needs_color(k) } else { weak(k) }).truncate().shrink())
                    .child(ui::spacer())
                    .child(text(last.clone()).font(k.text(META)).color(weak(k)))
                    .child(ui::id_label(&id, k)),
            )
    })
}

fn lane(s: &App, key: &str, title: &str, items: &[&Work], k: &Kit) -> (Vec<El>, Option<El>) {
    let lane = format!("{key}/{title}");
    let open = s.ov.open_lanes.contains(&lane);
    let f = fold(items, open);
    let cards = f.shown.iter().map(|w| work_card(s, w, k)).collect();
    (cards, f.foldable.then(|| lane_more(lane, open, f.hidden, k)))
}

fn lane_more(lane: String, open: bool, hidden: usize, k: &Kit) -> El {
    let label = if open { "Show fewer".to_string() } else { format!("{hidden} more") };
    row()
            .key(format!("more-{lane}"))
            .w_full()
            .gap(6.0)
            .items_center()
            .px(10.0)
            .py(8.0)
            .radius(8.0)
            .hover(k.c.surface_raised_hover)
            .on_press(move |s: &mut App| {
                if !s.ov.open_lanes.remove(&lane) {
                    s.ov.open_lanes.insert(lane.clone());
                }
            })
            .child(rune::icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(weak(k)))
            .child(text(label).font(k.text(META)).color(weak(k)))
}

fn rows_note(s: &App, key: &str, k: &Kit) -> Option<El> {
    let rows = *s.ov.d.rows.get(key)?;
    let color = if rows == feed::derive::Rows::Loading { weak(k) } else { ui::needs_color(k) };
    Some(row().w_full().gap(6.0).items_center().child(rune::icon(&icons::INFO, k.text_size(13.0)).color(color)).child(text(rows.note().to_string()).font(k.text(META)).color(color).wrap()))
}

fn project_needs<'a>(s: &'a App, key: &str) -> Vec<&'a crate::over::Need> {
    s.ov.needs.iter().filter(|n| n.project_key == key && matches!(n.target, crate::over::Target::Session(_))).collect()
}

fn need_card(n: &crate::over::Need, k: &Kit) -> El {
    let t = n.target.clone();
    col()
        .key(format!("project-need-{}", crate::over::rows::target_id(&n.target)))
        .w_full()
        .gap(3.0)
        .padding(12.0)
        .radius(10.0)
        .fill(k.c.surface_base)
        .border(1.0, k.c.warning.icon.alpha(0.35))
        .hover(k.c.surface_raised_hover)
        .on_press(move |s: &mut App, tx: &mut Tx| crate::over::open_need(s, &t, tx))
        .child(text(ui::short_title(&crate::over::preview(&n.title), 90)).font(k.text(BODY_STRONG)).color(strong(k)).max_lines(2).wrap())
        .child(row().w_full().gap(6.0).items_center().child(text(n.wanted()).font(k.text(META)).color(ui::needs_color(k))).child(ui::spacer()).child(text(n.who.clone()).font(k.text(META)).color(weak(k)).truncate().shrink()))
}

fn line_row(key: String, title: &str, meta: El, color: rune::Color, k: &Kit) -> El {
    row()
        .key(key)
        .w_full()
        .gap(8.0)
        .items_center()
        .px(8.0)
        .py(6.0)
        .radius(8.0)
        .hover(k.c.surface_raised_hover)
        .child(text(title.to_string()).font(k.text(META)).color(color).truncate().grow(1.0).min_w(0.0))
        .child(meta)
}

fn work_line(w: &Work, word: String, warn: bool, k: &Kit) -> El {
    let open = w.key();
    let meta = row().gap(6.0).items_center().child(text(word).font(k.text(if warn { META } else { META })).color(if warn { ui::needs_color(k) } else { weak(k) })).child(ui::id_label(&short_id(&w.id), k));
    line_row(format!("line-{}-{}", w.ledger_key(), w.id), &plain(&w.text), meta, strong(k), k).on_press(move |s: &mut App| go(s, Screen::Work(open.clone())))
}

fn more_line(key: &str, label: String, k: &Kit) -> El {
    let id = key.to_string();
    row()
        .key(format!("panel-board-{label}"))
        .w_full()
        .gap(6.0)
        .items_center()
        .px(8.0)
        .py(5.0)
        .radius(8.0)
        .hover(k.c.surface_raised_hover)
        .on_press(move |s: &mut App| crate::over::nav::set_board(s, &id, true))
        .child(text(label).font(k.text(META)).color(weak(k)))
        .child(rune::icon(&icons::CHEVRON_RIGHT, k.text_size(12.0)).color(weak(k)))
}

const PANEL_ROWS: usize = 5;

fn needs_you(s: &App, key: &str, items: &[&Work], k: &Kit) -> El {
    let needs = project_needs(s, key);
    let mut c = col().w_full().gap(2.0).child(ui::section_head("Needs you", Some(needs.len() + items.len()), None, k).pb(4.0));
    if needs.is_empty() && items.is_empty() {
        return c.child(text("Nothing waits on you here.".to_string()).font(k.text(META)).color(weak(k)).px(8.0));
    }
    for n in &needs {
        let t = n.target.clone();
        let meta = text(n.wanted()).font(k.text(META)).color(ui::needs_color(k));
        c = c.child(line_row(format!("project-need-{}", crate::over::rows::target_id(&n.target)), &ui::short_title(&crate::over::preview(&n.title), 90), meta, strong(k), k).on_press(move |s: &mut App, tx: &mut Tx| crate::over::open_need(s, &t, tx)));
    }
    let room = PANEL_ROWS.saturating_sub(needs.len()).max(1);
    for w in items.iter().take(room) {
        c = c.child(work_line(w, "Check".into(), true, k));
    }
    if items.len() > room {
        c = c.child(more_line(key, format!("{} more to check", items.len() - room), k));
    }
    c
}

fn held_list(s: &App, key: &str, lead: Option<&str>, name: &str, k: &Kit) -> Option<El> {
    let held = s.ov.d.held_by(lead?);
    if held.is_empty() {
        return None;
    }
    let mut c = col().w_full().gap(2.0).child(ui::section_head(&format!("{name} holds"), Some(held.len()), None, k).pb(4.0));
    let fold = format!("{key}/held");
    let open = s.ov.open_lanes.contains(&fold);
    for w in held.iter().take(if open { held.len() } else { PANEL_ROWS }) {
        c = c.child(work_line(w, ui::mini_shown(w).1, false, k));
    }
    if held.len() > PANEL_ROWS {
        c = c.child(fold_line("held-more", fold, open, if open { "Show fewer".into() } else { format!("{} more", held.len() - PANEL_ROWS) }, k));
    }
    Some(c)
}

fn fold_line(id: &str, fold: String, open: bool, label: String, k: &Kit) -> El {
    row()
        .key(id.to_string())
        .w_full()
        .gap(6.0)
        .items_center()
        .px(8.0)
        .py(5.0)
        .radius(8.0)
        .hover(k.c.surface_raised_hover)
        .on_press(move |s: &mut App| {
            if !s.ov.open_lanes.remove(&fold) {
                s.ov.open_lanes.insert(fold.clone());
            }
        })
        .child(rune::icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(weak(k)))
        .child(text(label).font(k.text(META)).color(weak(k)))
}

fn crew_line(s: &App, x: &feed::catalog::Session, k: &Kit) -> El {
    let id = x.id.clone();
    let end = turn_end(x, !s.ov.d.asks(&x.id).iter().all(|a| a.answer.is_some()) || feed::derive::sessions::listed_need(x, &s.ov.needs));
    let status = if live(x, &s.ov.needs) { rune_kit::Spinner::new().size(k.text_size(11.0)).build(k) } else { rune::icon(&icons::CIRCLE_CHECK, k.text_size(12.0)).color(weak(k)) };
    row()
        .key(format!("crew-{}", x.id))
        .w_full()
        .gap(8.0)
        .items_center()
        .px(8.0)
        .py(6.0)
        .radius(8.0)
        .hover(k.c.surface_raised_hover)
        .on_press(move |s: &mut App| crate::over::open_session(s, &id))
        .child(status)
        .child(text(ui::short_title(&s.ov.d.title(x), 30)).font(k.text(META)).color(strong(k)).truncate().shrink().min_w(0.0))
        .child(text(end.label.clone()).font(k.text(META)).color(if end.needs_you { ui::needs_color(k) } else { weak(k) }).truncate().grow(1.0).min_w(0.0))
        .child(text(s.ov.d.ago(&x.last_active)).font(k.text(META)).color(weak(k)))
}

fn crew_panel(s: &App, key: &str, lead: Option<&str>, k: &Kit) -> El {
    let (active, done) = lead.map(|l| s.ov.d.crew_fold(l, &s.ov.needs)).unwrap_or_default();
    let mut c = col().w_full().gap(2.0).child(ui::section_head("Crew", Some(active.len() + done.len()), None, k).pb(4.0));
    if active.is_empty() && done.is_empty() {
        return c.child(text("The lead has no workers running today.".to_string()).font(k.text(META)).color(weak(k)).px(8.0));
    }
    for x in &active {
        c = c.child(crew_line(s, x, k));
    }
    if done.is_empty() {
        return c;
    }
    let fold = format!("{key}/crew-done");
    let open = s.ov.open_lanes.contains(&fold);
    c = c.child(fold_line("crew-done", fold, open, format!("{} done", done.len()), k));
    if open {
        for x in &done {
            c = c.child(crew_line(s, x, k));
        }
    }
    c
}

fn counts_line(s: &App, key: &str, k: &Kit) -> El {
    let n = s.ov.d.counts(key);
    let left = projects_left(s, key);
    let parts = [(n.in_review, "in review"), (n.in_build, "in build"), (left, "worktrees left behind")];
    let words: Vec<String> = parts.iter().filter(|(c, _)| *c > 0).map(|(c, w)| format!("{c} {w}")).collect();
    let label = if words.is_empty() { "Open the Board".to_string() } else { words.join(" · ") };
    let id = key.to_string();
    row()
        .key("panel-counts")
        .w_full()
        .gap(6.0)
        .items_center()
        .px(8.0)
        .py(7.0)
        .radius(8.0)
        .fill(k.c.surface_base)
        .border(1.0, ui::edge())
        .hover(k.c.surface_raised_hover)
        .on_press(move |s: &mut App| crate::over::nav::set_board(s, &id, true))
        .child(text(label).font(k.text(META)).color(base(k)).wrap().grow(1.0).min_w(0.0))
        .child(rune::icon(&icons::CHEVRON_RIGHT, k.text_size(12.0)).color(weak(k)))
}

fn projects_left(s: &App, key: &str) -> usize {
    feed::projects::settled_rows(&s.ov.d.sessions, crate::over::worktrees::archived(s, key), key).len()
}

fn waiting_line(s: &App, lead: &str, k: &Kit) -> El {
    let Some(x) = s.ov.d.session(lead) else { return col() };
    let crew = s.ov.d.crew(lead);
    let busy: Vec<String> = crew.iter().filter(|c| live(c, &s.ov.needs)).map(|c| s.ov.d.title(c)).collect();
    let crew_at_work = !x.display.label.starts_with("Waiting on");
    let (label, who) = if !crew_at_work {
        ("Waiting on".to_string(), x.display.label.trim_start_matches("Waiting on").trim().to_string())
    } else if !busy.is_empty() {
        ("Crew at work:".to_string(), busy.join(", "))
    } else {
        return col();
    };
    let mut line = row()
        .w_full()
        .max_w(780.0)
        .px(28.0)
        .pb(8.0)
        .gap(6.0)
        .justify_center()
        .items_center();
    if crew_at_work {
        line = line.child(rune_kit::Spinner::new().size(k.text_size(11.0)).build(k));
    }
    line.child(text(label).font(k.text(META)).color(weak(k)))
        .child(text(who).font(k.text(META)).color(k.c.text_accent).truncate().shrink())
}

pub fn lead(s: &App, cx: &mut Cx<App>, key: &str, _layer: &mut Vec<El>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let Some(p) = s.ov.d.project(key) else { return col() };
    let cols = s.ov.d.board(key).lanes;
    let panel = col()
        .key("work-panel")
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(
            col()
                .w_full()
                .gap(18.0)
                .px(10.0)
                .pt(14.0)
                .pb(24.0)
                .children(rows_note(s, key, &k))
                .child(needs_you(s, key, &cols[0], &k))
                .children(held_list(s, key, p.lead.as_deref(), &p.lead_name, &k))
                .child(crew_panel(s, key, p.lead.as_deref(), &k))
                .child(counts_line(s, key, &k)),
        );
    let main = match &p.lead {
        Some(lead) => {
            let head = row()
                .w_full()
                .px(28.0)
                .py(10.0)
                .gap(10.0)
                .items_center()
                .border_sides([0.0, 0.0, 1.0, 0.0], ui::rule(&k))
                .child(crate::marks::kind(&s.ov.d.session(lead).map(|x| x.surface.clone()).unwrap_or_default(), &k))
                .child(col().gap(1.0).child(text(format!("{}, the lead", p.lead_name)).font(k.text(BODY_STRONG)).color(strong(&k))).child(text(s.ov.d.session(lead).map(|x| s.ov.d.gist(x)).unwrap_or_default()).font(k.text(META)).color(weak(&k)).truncate().max_w(620.0)))
                .child(ui::spacer())
                .children(crate::ui::ready::link(s, key, &k))
                .child(Button::new("Workers").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).icon(&icons::BULLET_LIST).on_press(|s: &mut App, tx: &mut Tx| crate::over::open_jump(s, tx)).build(&k));
            crate::ui::attach::drop_target(col()
                .w_full()
                .h_full()
                .items_center()
                .child(head)
                .children(crate::over::decisions::brief_note(s, key, &k).map(|n| row().w_full().px(28.0).py(8.0).border_sides([0.0, 0.0, 1.0, 0.0], ui::rule(&k)).child(n)))
                .child(lead_chat(s, lead, main_kit))
                .children(crew_asks(s, key, main_kit))
                .children(crate::session(s, feed::composer::current(&s.rekeyed, lead)).filter(|x| !x.archived).and_then(|x| crate::ui::session::waiting_part(s, x, main_kit)))
                .child(waiting_line(s, lead, &k))
                .child(composer(s, &format!("Tell {}…", p.lead_name), lead, &k, main_kit)))
        }
        None => {
            let pk = key.to_string();
            let label = if p.lead_pending.is_some() { "Change Lead…" } else { "Set Lead…" };
            let start = Button::new(label).variant(if p.lead_pending.is_some() { ButtonVariant::Ghost } else { ButtonVariant::Contrast }).control_size(ControlSize::Small).on_press(move |s: &mut App, tx: &mut Tx| crate::over::projects::set_lead(s, &pk, tx)).build(&k).key("set-lead");
            match &p.lead_pending {
                Some((surface, note)) => col()
                    .w_full()
                    .h_full()
                    .center()
                    .gap(10.0)
                    .child(crate::marks::kind(surface, &k))
                    .child(text(format!("{}, the lead", p.lead_name)).font(k.text(BODY_STRONG)).color(strong(&k)))
                    .child(text(format!("{surface} · {note}")).font(k.text(META)).color(weak(&k)))
                    .children(crate::over::decisions::brief_note(s, key, &k))
                    .child(pending_composer(s, key, &p.lead_name, &k))
                    .child(start),
                None => col().w_full().h_full().center().gap(8.0).child(text("This project has no lead yet.".to_string()).font(k.text(BODY_STRONG)).color(weak(&k))).child(start).children(crate::over::decisions::brief_note(s, key, &k)),
            }
        }
    };
    ui::frame(cx, s, Some(ui::sidebar(s, Some(key), p.lead.as_deref(), &k)), main, Some(panel), toolbar(s, key, &k), main_kit)
}

pub fn board(s: &App, cx: &mut Cx<App>, key: &str, _layer: &mut Vec<El>, main_kit: &Kit) -> El {
    let k = cx.kit();
    let Some(p) = s.ov.d.project(key) else { return col() };
    let cols = s.ov.d.board(key).lanes;
    let looked = s.ov.looked.get(key).map(String::as_str);
    let lines = s.ov.d.digest(p, s.ov.d.window(looked));
    let card = |l: &Line| {
        let fit = format!("since-{:?}-{}", l.kind, crate::over::rows::target_id(&l.target));
        let width = ui::fit_width(s, &fit);
        let ago = s.ov.d.ago(&l.at);
        let shows = (l.kind, &l.target, &l.text, &ago, width.map(f32::to_bits));
        crate::over::rows::memo(fit.clone(), shows, || {
            let (glyph, color) = ui::happened_style(l.kind, &k);
            let t = l.target.clone();
            col()
                .key(fit.clone())
                .grow(1.0)
                .w(1.0)
                .gap(5.0)
                .padding(10.0)
                .radius(10.0)
                .fill(k.c.surface_base)
                .border(1.0, ui::edge())
                .hover(k.c.surface_raised_hover)
                .on_press(move |s: &mut App| crate::over::open_target(s, &t))
                .child(row().gap(6.0).items_center().child(rune::icon(glyph, k.text_size(13.0)).color(color)).child(text(l.kind.label().to_string()).font(k.text(META)).color(color)).child(ui::spacer()).child(text(ago.clone()).font(k.text(META)).color(weak(&k))))
                .child(ui::fitted(&fit, &l.text, width, META, strong(&k), 2, &k))
        })
    };
    let (new, old) = cut(pick(&lines, 1), looked);
    let mut since = col().w_full().gap(8.0);
    for (half, start) in [(&new, 0), (&old, new.len())] {
        if half.is_empty() {
            continue;
        }
        if start > 0 {
            since = since.child(ui::new_divider("since-new".into(), &k));
        }
        since = since.child(row().w_full().gap(8.0).items_stretch().children(half.iter().map(|l| card(l))));
    }
    let counts: Vec<String> = HAPPENED.iter().map(|h| format!("{} {}", count(&lines, *h), h.word())).collect();
    let summary = format!("{}, {}", counts.join(" · "), crate::over::now::since_note(s, looked).to_lowercase());
    let mut board = row().w_full().gap(12.0).items_start();
    let needs = project_needs(s, key);
    for (i, title) in LANES.iter().enumerate() {
        let items = &cols[i];
        let asked: &[&crate::over::Need] = if i == 0 { &needs } else { &[] };
        let open = key.to_string();
        let mut c = col().grow(1.0).w(1.0).min_w(0.0).gap(8.0).child(
            row()
                .key(format!("board-lane-{i}"))
                .w_full()
                .gap(8.0)
                .items_center()
                .pb(2.0)
                .radius(6.0)
                .hover(k.c.surface_raised_hover)
                .on_press(move |s: &mut App| crate::over::lanes::open(s, &open, Some(i)))
                .child(text(title.to_string()).font(k.text(META)).color(if i == 0 { k.c.warning.icon } else { base(&k) }))
                .child(Badge::new((asked.len() + items.len()).to_string()).variant(BadgeVariant::Subtle).build(&k)),
        );
        let (cards, more) = lane(s, key, title, items, &k);
        c = c.children(asked.iter().map(|n| need_card(n, &k))).children(cards).children(more);
        if items.is_empty() && asked.is_empty() {
            c = c.child(text("Empty".to_string()).font(k.text(META)).color(weak(&k)).pl(4.0));
        }
        board = board.child(c);
    }
    let body = col()
        .w_full()
        .gap(14.0)
        .px(22.0)
        .pt(16.0)
        .pb(24.0)
        .child(row().w_full().items_center().gap(10.0).child(text("Since you left".to_string()).font(k.text(TITLE)).color(strong(&k))).child(text(summary).font(k.text(META)).color(weak(&k)).truncate().shrink()))
        .children(crate::over::decisions::brief_note(s, key, &k))
        .child(since)
        .children(rows_note(s, key, &k))
        .child(all_work(key, &k).mt(8.0))
        .child(board)
        .children(crate::over::projects::worktrees(s, key, &k).map(|m| m.mt(8.0)))
        .child(crate::over::earlier::section(s, key, &k).mt(8.0))
        .children(crate::over::earlier::folders(s, key, &k).map(|f| f.mt(8.0)));
    let hint = row()
        .gap(6.0)
        .items_center()
        .child(ui::ghost_keys(&["L"], &k))
        .child(text(format!("opens the chat with {}", p.lead_name)).font(k.text(META)).color(weak(&k)));
    let mut main = col().w_full().h_full().child(col().key("board").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body));
    if let Some(lead) = &p.lead {
        main = main.child(
            col()
                .w_full()
                .items_center()
                .border_sides([1.0, 0.0, 0.0, 0.0], ui::rule(&k))
                .pt(12.0)
                .child(composer(s, &format!("Tell the lead, {}…", p.lead_name), lead, &k, main_kit))
                .child(row().w_full().max_w(780.0).px(28.0).pb(10.0).child(hint)),
        );
    }
    ui::frame(cx, s, Some(ui::sidebar(s, Some(key), None, &k)), main, None, toolbar(s, key, &k), main_kit)
}

fn all_work(key: &str, k: &Kit) -> El {
    let open = key.to_string();
    row()
        .w_full()
        .items_center()
        .child(ui::spacer())
        .child(
            row()
                .key("board-all-work")
                .gap(4.0)
                .items_center()
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .hover(k.c.surface_raised_hover)
                .on_press(move |s: &mut App| crate::over::lanes::open(s, &open, None))
                .child(text("All work".to_string()).font(k.text(META)).color(base(k)))
                .child(rune::icon(&icons::CHEVRON_RIGHT, k.text_size(12.0)).color(weak(k))),
        )
}

fn pending_composer(s: &App, key: &str, lead: &str, k: &Kit) -> El {
    let (to, to2) = (key.to_string(), key.to_string());
    let sending = crate::over::projects::messaging(s, key);
    let empty = TextEdit::new("");
    let draft = s.ov.projects.lead_drafts.get(key).unwrap_or(&empty);
    let edit_key = key.to_string();
    let input = text_input(draft, k.text(BODY.lh(21.0)))
        .key("lead-first-message")
        .label("Message")
        .w_full()
        .min_h(44.0)
        .color(strong(k))
        .placeholder(format!("Tell {lead}…"), weak(k))
        .on_edit(move |s: &mut App| crate::over::projects::lead_draft(s, &edit_key))
        .on_submit(move |s: &mut App, _: &mut Tx| crate::over::projects::message_lead(s, &to));
    let send = IconButton::new(&icons::ARROW_UP).variant(IconButtonVariant::Contrast).label("Send").on_press(move |s: &mut App| crate::over::projects::message_lead(s, &to2)).build(k);
    col()
        .w_full()
        .max_w(620.0)
        .px(28.0)
        .child(
            col()
                .w_full()
                .gap(8.0)
                .padding(12.0)
                .radius(14.0)
                .fill(k.c.surface_raised)
                .border(1.0, ui::edge())
                .child(input)
                .child(row().w_full().items_center().child(text(if sending { "Sending…" } else { "The first message starts its conversation" }.to_string()).font(k.text(META)).color(weak(k))).child(ui::spacer()).child(send)),
        )
}

fn crew_asks(s: &App, key: &str, k: &Kit) -> Option<El> {
    let cards: Vec<El> = crate::over::crew_asks(s, key).into_iter().map(|d| crate::over::decisions::ask_card(s, d, k)).collect();
    (!cards.is_empty()).then(|| col().key("crew-asks").w_full().max_h(CREW_ASKS_MAX).shrink().scroll(ScrollSpec { stick_bottom: false }).children(cards))
}

const CREW_ASKS_MAX: f32 = 420.0;

fn lead_chat(s: &App, lead: &str, main_kit: &Kit) -> El {
    let lead = feed::composer::current(&s.rekeyed, lead);
    if s.panes.get(lead).is_some_and(|p| !p.blocks.is_empty()) {
        return crate::transcript::view(s, lead, main_kit);
    }
    let status = s.panes.get(lead).map(|p| p.status.clone()).unwrap_or_default();
    let note = if matches!(status.as_str(), "" | "loading" | "live") { "Loading the conversation…".to_string() } else { status };
    crate::transcript::loading(note, main_kit)
}

fn composer(s: &App, placeholder: &str, lead: &str, k: &Kit, main_kit: &Kit) -> El {
    let lead = feed::composer::current(&s.rekeyed, lead);
    if let Some(why) = crate::session(s, lead).and_then(feed::notice::read_only) {
        return col().w_full().max_w(780.0).px(28.0).pb(16.0).child(col().w_full().radius(14.0).fill(k.c.surface_raised).border(1.0, ui::edge()).child(crate::ui::session::closed_note(why, k))).on_layout(|s: &mut App, r: [f32; 4]| s.cover.set_composer(r));
    }
    let (to, to2) = (lead.to_string(), lead.to_string());
    let input = crate::ui::paste::field(text_input(&s.composer, k.text(BODY.lh(21.0)))
        .key("composer")
        .label("Message")
        .w_full()
        .min_h(44.0)
        .color(strong(k))
        .placeholder(placeholder.to_string(), weak(k))
        .on_edit(|s: &mut App| &mut s.composer))
        .on_input_key(crate::ui::complete::key)
        .on_submit(move |s: &mut App, tx: &mut Tx| crate::send_to(s, &to, tx));
    let as_note = crate::session(s, lead).is_some_and(|x| x.capabilities.reaches_as_note).then(|| feed::notice::SENDS_AS_NOTE.to_string());
    let moving = crate::session(s, lead).is_some_and(|x| x.moving.is_some());
    let status = moving.then(|| feed::moves::COMPOSER_NOTE.to_string()).or_else(|| crate::composer_note(s, lead)).or(as_note).or_else(|| crate::send_busy(s, lead).map(|b| b.hint().to_string())).unwrap_or_else(|| "Sends as you".into());
    let controls = row()
        .w_full()
        .items_center()
        .gap(6.0)
        .children(crate::ui::attach::button(s, lead, k))
        .children(crate::session(s, lead).and_then(|x| crate::ui::holders::picker(s, x, k)))
        .child(ui::spacer());
    let unsent = s.unsent.has(lead);
    let status_text = match crate::composer_note(s, lead).filter(|_| moving) {
        Some(note) => text(status).font(k.text(META)).color(weak(k)).help(note),
        None => text(status).font(k.text(META)).color(weak(k)),
    };
    let (controls, stuck) = if unsent {
        (controls, Some(crate::ui::session::stuck(s, lead, status_text, k).px(0.0).pb(0.0)))
    } else {
        (controls.child(status_text), None)
    };
    let controls = match crate::busy_delivery(s, lead) {
        Some(choice) => {
            let to = lead.to_string();
            controls.child(Button::new(choice.label()).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).build(k).key("busy-delivery").on_press(move |s: &mut App| crate::pick_busy(s, &to, choice.other())))
        }
        None => controls,
    };
    let controls = if crate::can_stop(s, lead) {
        let to = lead.to_string();
        controls.child(Button::new("Stop").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).build(k).key("stop").on_press(move |s: &mut App| crate::stop(s, &to)))
    } else {
        controls
    };
    let lead_session = crate::session(s, lead);
    let controls = controls
        .child(IconButton::new(&icons::ARROW_UP).variant(IconButtonVariant::Contrast).label("Send").on_press(move |s: &mut App, tx: &mut Tx| crate::ui::complete::submit(s, &to2, tx)).build(k));
    col()
        .w_full()
        .max_w(780.0)
        .px(28.0)
        .pb(16.0)
        .on_layout(|s: &mut App, r: [f32; 4]| {
            s.cover.set_composer(r);
            crate::trace::composer(r);
        })
        .children(lead_session.and_then(|x| crate::ui::notice::above(s, x, main_kit)))
        .child(
            col()
                .key("composer-box")
                .w_full()
                .gap(8.0)
                .padding(12.0)
                .radius(14.0)
                .fill(k.c.surface_raised)
                .border(1.0, if s.attach.dropping { crate::theme::ink() } else { ui::edge() })
                .children(lead_session.and_then(|x| crate::ui::complete::search(s, x, k)))
                .children(lead_session.and_then(|x| crate::ui::complete::menu(s, x, k)))
                .children(crate::ui::attach::chips(s, lead, main_kit))
                .children(crate::ui::paste::editor(s, main_kit))
                .child(input)
                .children(stuck)
                .child(controls),
        )
}
