use rune_kit::Kit;
use rune::{Color, El, Icon, Key, KeyEvent, ScrollSpec, TextStyle, Tx, TxHandler, col, icon, row, text, text_input};
use rune_theme_opencode::icons;

use feed::catalog::Session;
use feed::search::{Command, Selected, commands, commands_lead, one_line};
use feed::worksearch::Found;

use agenthail_ui::icons as ah;
use crate::over::search;
use crate::over::ui::{self, BODY, CAPTION, META};
use agenthail_ui::{form, theme};
use crate::over::{Target, WorkKey, open_target};
use crate::App;

#[derive(Clone, Debug)]
pub enum Pick {
    Target(Target),
    Found(WorkKey),
    Codex(Box<Session>),
    Listed(Box<Session>),
    Command(Command),
}

enum Look {
    Avatar(String),
    Icon(&'static Icon),
}

struct Entry {
    group: &'static str,
    title: String,
    status: String,
    badge: String,
    look: Look,
    pick: Option<Pick>,
}

fn command_icon(c: Command) -> &'static Icon {
    match c {
        Command::NewSession => &icons::PLUS,
        Command::Stop => &ah::STOP,
        Command::Rename => &ah::PENCIL,
        Command::Window => &ah::LAYERS,
        Command::Inspector => &ah::PANEL_RIGHT,
        Command::Refresh => &ah::ROTATE,
        Command::Restart => &ah::ROTATE_CW,
        Command::Activity => &ah::ACTIVITY,
    }
}

fn entries(s: &App) -> Vec<Entry> {
    let q = query(s);
    let hits = s.ov.d.jump(q, &s.ov.needs, &s.ov.hands_on, s.ov.own() == feed::decisions::Own::Heard).into_iter().map(|h| Entry { group: h.group, title: h.title, status: h.status, badge: h.badge, look: Look::Avatar(h.avatar), pick: Some(Pick::Target(h.target)) });
    let selected = search::selected(s);
    let title = selected.as_deref().map(|id| search::selected_title(s, id)).unwrap_or_default();
    let current = selected.as_deref().map(|id| Selected { title: &title, can_stop: search::can_stop(s, id) });
    let panel = crate::over::panel::shown(s).map(|_| crate::over::panel::is_open(s));
    let mut rows = commands(q, current, panel);
    if form::touch() {
        rows.retain(|r| !matches!(r.command, Command::Window | Command::Restart));
    }
    let lead = commands_lead(q, &rows);
    let cmds = rows.into_iter().map(|c| Entry { group: "Commands", title: c.title, status: String::new(), badge: if form::touch() { String::new() } else { c.shortcut.to_string() }, look: Look::Icon(command_icon(c.command)), pick: Some(Pick::Command(c.command)) });
    let mut out: Vec<Entry> = if lead { cmds.chain(hits).collect() } else { hits.chain(cmds).collect() };
    work_found(s, &mut out, lead);
    sessions_found(s, &mut out, lead);
    if let Some(found) = search::codex_for(s) {
        let group = "Codex history";
        let note = |text: String| Entry { group, title: text, status: String::new(), badge: String::new(), look: Look::Icon(&ah::CLOCK), pick: None };
        match found {
            None => out.push(note("Searching older Codex threads…".into())),
            Some(Err(_)) => out.push(note(feed::search::CODEX_UNSEARCHABLE.into())),
            Some(Ok(codex)) => {
                let listed = |id: &str| out.iter().any(|e| shows_session(e, id));
                let fresh: Vec<Entry> = codex
                    .fresh(listed)
                    .map(|h| {
                        let x = &h.session;
                        let place = x.cwd.as_deref().and_then(|c| c.rsplit('/').find(|p| !p.is_empty())).unwrap_or("Codex").to_string();
                        let status = if h.snippet.is_empty() { place } else { format!("{place} · {}", h.snippet) };
                        Entry { group, title: one_line(&x.title()), status, badge: feed::catalog::ago(&x.last_active, s.now), look: Look::Icon(&ah::CLOCK), pick: Some(Pick::Codex(Box::new(x.clone()))) }
                    })
                    .collect();
                let shown = fresh.len();
                out.extend(fresh);
                if let Some(n) = codex.note(shown) {
                    out.push(note(n));
                }
            }
        }
    }
    out
}

pub const CHATS_UNSEARCHABLE: &str = "Chats can't be searched right now.";
pub const WORK_UNSEARCHABLE: &str = "Work can't be searched right now.";

fn shows_session(e: &Entry, id: &str) -> bool {
    match &e.pick {
        Some(Pick::Target(Target::Session(x))) => x == id,
        Some(Pick::Listed(x)) => x.id == id,
        _ => false,
    }
}

fn sessions_found(s: &App, out: &mut Vec<Entry>, lead: bool) {
    let Some(Some(found)) = search::sessions_for(s) else { return };
    let rows: Vec<Entry> = match found {
        Err(_) => vec![Entry { group: "Sessions", title: CHATS_UNSEARCHABLE.into(), status: String::new(), badge: String::new(), look: Look::Icon(&ah::CLOCK), pick: None }],
        Ok(found) => s
            .ov
            .d
            .jump_found(found, &s.ov.needs, |id| out.iter().any(|e| shows_session(e, id)))
            .into_iter()
            .map(|(h, x)| {
                let pick = if s.ov.d.session(&x.id).is_some() { Pick::Target(h.target) } else { Pick::Listed(Box::new(x.clone())) };
                Entry { group: h.group, title: h.title, status: h.status, badge: h.badge, look: Look::Avatar(h.avatar), pick: Some(pick) }
            })
            .collect(),
    };
    let hits = |e: &Entry| matches!(e.group, "Projects" | "Work" | "Sessions");
    let at = match out.iter().rposition(|e| e.group == "Sessions").or_else(|| out.iter().rposition(hits)) {
        Some(i) => i + 1,
        None if lead => out.len(),
        None => 0,
    };
    out.splice(at..at, rows);
}

fn lists(e: &Entry, f: &Found) -> bool {
    match &e.pick {
        Some(Pick::Target(Target::Work(k)) | Pick::Found(k)) => *k == f.key(),
        _ => false,
    }
}

fn work_found(s: &App, out: &mut Vec<Entry>, lead: bool) {
    let Some(Some(found)) = crate::over::worksearch::found_for(s) else { return };
    let note = |text: String| Entry { group: "Work", title: text, status: String::new(), badge: String::new(), look: Look::Icon(&icons::TASK), pick: None };
    let rows: Vec<Entry> = match found {
        Err(_) => vec![note(WORK_UNSEARCHABLE.into())],
        Ok(search) => {
            for f in &search.items {
                let extra = s.ov.d.found_extra(f);
                if let Some(e) = out.iter_mut().find(|e| lists(e, f))
                    && !extra.is_empty()
                {
                    e.status = std::iter::once(e.status.clone()).filter(|t| !t.is_empty()).chain(extra).collect::<Vec<_>>().join(" · ");
                }
            }
            let listed = |f: &Found| out.iter().any(|e| lists(e, f));
            let mut rows: Vec<Entry> = s.ov.d.found_rows(search, listed).into_iter().map(|r| Entry { group: "Work", title: r.title, status: r.status, badge: r.badge, look: Look::Avatar(r.avatar), pick: Some(Pick::Found(r.key)) }).collect();
            rows.extend(search.note().map(note));
            rows
        }
    };
    let at = feed::worksearch::work_slot(out.iter().map(|e| e.group), lead);
    out.splice(at..at, rows);
}

#[cfg(test)]
pub fn shown(s: &App) -> Vec<(String, String)> {
    entries(s).into_iter().filter(|e| e.group == "Work").map(|e| (e.title, e.status)).collect()
}

fn query(s: &App) -> &str {
    s.ov.jump.as_ref().map(|e| e.text.as_str()).unwrap_or_default()
}

fn highlighted(s: &App) -> usize {
    let (at, ix) = &s.ov.jump_ix;
    if at == query(s) { *ix } else { 0 }
}

fn chosen(s: &App) -> bool {
    !form::touch() || !query(s).trim().is_empty() || s.ov.jump_moved
}

fn same(a: &Pick, b: &Pick) -> bool {
    match (a, b) {
        (Pick::Found(x) | Pick::Target(Target::Work(x)), Pick::Found(y) | Pick::Target(Target::Work(y))) => x == y,
        (Pick::Target(x), Pick::Target(y)) => x == y,
        (Pick::Codex(x) | Pick::Listed(x), Pick::Codex(y) | Pick::Listed(y)) => x.id == y.id,
        (Pick::Codex(x) | Pick::Listed(x), Pick::Target(Target::Session(y))) | (Pick::Target(Target::Session(y)), Pick::Codex(x) | Pick::Listed(x)) => x.id == *y,
        (Pick::Command(x), Pick::Command(y)) => x == y,
        _ => false,
    }
}

pub fn highlighted_pick(s: &App) -> Option<Pick> {
    s.ov.jump.as_ref()?;
    let picks: Vec<Pick> = entries(s).into_iter().filter_map(|e| e.pick).collect();
    let ix = highlighted(s).min(picks.len().checked_sub(1)?);
    picks.into_iter().nth(ix)
}

pub fn marked(s: &App) -> Option<Pick> {
    highlighted_pick(s).filter(|_| chosen(s))
}

pub fn keep_highlight(s: &mut App, change: impl FnOnce(&mut App)) {
    let before = marked(s);
    change(s);
    if let Some(p) = before
        && let Some(ix) = entries(s).into_iter().filter_map(|e| e.pick).position(|q| same(&p, &q))
    {
        s.ov.jump_ix = (query(s).to_string(), ix);
    }
}

fn highlight(s: &mut App, ix: usize, tx: &mut Tx) {
    s.ov.jump_moved = true;
    s.ov.jump_ix = (query(s).to_string(), ix);
    if let Some(pick) = entries(s).into_iter().filter_map(|e| e.pick).nth(ix) {
        tx.scroll_into_view_in(if form::touch() { "jump-body" } else { "jump-list" }, hit_key(&pick));
    }
}

pub fn hit_key(p: &Pick) -> String {
    match p {
        Pick::Target(t) => format!("hit-{}", agenthail_ui::rows::target_id(t)),
        Pick::Found(w) => format!("hit-{}", agenthail_ui::rows::target_id(&Target::Work(w.clone()))),
        Pick::Codex(x) => format!("hit-c:{}", x.id),
        Pick::Listed(x) => format!("hit-l:{}", x.id),
        Pick::Command(c) => format!("hit-cmd:{c:?}"),
    }
}

#[cfg(test)]
pub fn hit_keys(s: &App) -> Vec<String> {
    entries(s).into_iter().filter_map(|e| e.pick).map(|p| hit_key(&p)).collect()
}

fn picks(s: &App) -> usize {
    entries(s).iter().filter(|e| e.pick.is_some()).count()
}

fn run(s: &mut App, pick: Pick, tx: &mut Tx) {
    match pick {
        Pick::Target(t) => open_target(s, &t),
        Pick::Found(key) => crate::over::worksearch::open(s, &key),
        Pick::Codex(x) => search::open_pinned(s, *x),
        Pick::Listed(x) => search::open_read(s, *x),
        Pick::Command(c) => search::run(s, c, tx),
    }
}

fn run_at(s: &mut App, ix: usize, tx: &mut Tx) {
    if let Some(pick) = entries(s).into_iter().filter_map(|e| e.pick).nth(ix) {
        run(s, pick, tx);
    }
}

pub fn key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Escape => {
            s.ov.jump = None;
            true
        }
        Key::Down => {
            let ix = if chosen(s) { highlighted(s) + 1 } else { 0 }.min(picks(s).saturating_sub(1));
            highlight(s, ix, tx);
            true
        }
        Key::Up => {
            let ix = highlighted(s).saturating_sub(1);
            highlight(s, ix, tx);
            true
        }
        Key::Enter if !chosen(s) => true,
        Key::Enter => {
            let ix = highlighted(s).min(picks(s).saturating_sub(1));
            run_at(s, ix, tx);
            true
        }
        _ => false,
    }
}

fn group_label(group: &str) -> &str {
    if group == "Sessions" { "Chats" } else { group }
}

pub fn view(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some(edit) = &s.ov.jump else { return };
    let input = text_input(edit, k.text(TextStyle::new(15.0, 450.0).lh(20.0)))
        .single_line()
        .key("jump-input")
        .label("Jump to")
        .grow(1.0)
        .shrink()
        .color(theme::ink())
        .placeholder(if form::touch() { "Search projects, work and chats" } else { "Jump to a project, work item or chat, or run a command" }.to_string(), theme::ink3())
        .on_edit(|s: &mut App| {
            if s.ov.jump_ix.0 != query(s) {
                s.ov.jump_ix = (query(s).to_string(), 0);
                s.ov.jump_moved = false;
            }
            s.ov.jump.as_mut().expect("jump open")
        })
        .on_input_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| key(s, ev, tx));
    let search = row().w_full().min_h(form::target(0.0)).gap(theme::space::S12).items_center().px(theme::space::S16).py(theme::space::S12).border_sides([0.0, 0.0, 1.0, 0.0], theme::line()).child(icon(&icons::MAGNIFYING_GLASS, k.text_size(16.0)).color(theme::ink3())).child(input);
    let mut list = col().w_full().gap(theme::space::S2).padding(theme::space::S8);
    let mut last = "";
    let found = entries(s);
    let chat_of = |pick: &Option<Pick>| match pick {
        Some(Pick::Target(Target::Session(id))) => s.ov.d.session(id).cloned(),
        Some(Pick::Listed(x)) => Some(x.as_ref().clone()),
        _ => None,
    };
    let chats: Vec<Session> = found.iter().filter_map(|e| chat_of(&e.pick)).collect();
    let computers = crate::shell::rows::alike(s, &chats);
    let ix = highlighted(s).min(found.iter().filter(|e| e.pick.is_some()).count().saturating_sub(1));
    let mut i = 0;
    for h in found {
        if h.group != last {
            list = list.child(text(group_label(h.group).to_string()).font(k.text(META)).color(theme::ink3()).px(theme::space::S8).pt(if last.is_empty() { theme::space::S4 } else { theme::space::S12 }).pb(theme::space::S4));
            last = h.group;
        }
        let mark = |look: &Look| match look {
            Look::Avatar(name) => crate::marks::monogram(name, k),
            Look::Icon(glyph) => row().size(k.text_size(18.0), k.text_size(18.0)).center().child(icon(glyph, k.text_size(14.0)).color(theme::ink3())),
        };
        let look = match &h.look {
            Look::Avatar(name) => (name.as_str(), 0),
            Look::Icon(glyph) => ("", *glyph as *const Icon as usize),
        };
        let Some(pick) = &h.pick else {
            list = list.child(row().w_full().gap(theme::space::S8).items_center().px(theme::space::S8).py(theme::space::S8).child(mark(&h.look)).child(text(h.title).font(k.text(META)).color(theme::ink3()).wrap().shrink()));
            continue;
        };
        let active = i == ix && chosen(s);
        i += 1;
        let key = hit_key(pick);
        let chat = match pick {
            Pick::Target(Target::Session(id)) => s.ov.d.session(id),
            Pick::Listed(x) => Some(x.as_ref()),
            _ => None,
        };
        if let Some(x) = chat {
            let mut c = crate::shell::rows::chat_row(s, x, 0, s.ov.d.is_lead(&x.id), active.then_some(x.id.as_str()));
            let line = h.status.strip_prefix("Working · ").unwrap_or(&h.status);
            if c.second.is_none() && !line.is_empty() && line != "Working" {
                c.second = Some(crate::shell::rows::Second::Gist(crate::over::preview(line)));
            }
            c.trailing = Some(crate::over::preview(&h.badge)).filter(|b| !b.is_empty());
            c.menu = false;
            c.computer = computers.get(&x.id).cloned();
            let (a, b, m) = (pick.clone(), pick.clone(), pick.clone());
            list = list.child(agenthail_ui::rows::memo(key.clone(), &c, || {
                crate::shell::sidebar::chat_row(&c, crate::shell::sidebar::LISTED, k)
                    .key(key.clone())
                    .on_press(move |s: &mut App, tx: &mut Tx| run(s, a.clone(), tx))
                    .on_press_with(rune::Mods::CMD, move |s: &mut App, tx: &mut Tx| run(s, b.clone(), tx))
                    .on_middle_press(move |s: &mut App, tx: &mut Tx| run(s, m.clone(), tx))
                    .on_secondary_press(|_: &mut App, _, _: &mut Tx| {})
            }));
            continue;
        }
        let shows = (active, &h.title, &h.status, &h.badge, look, format!("{pick:?}"));
        list = list.child(agenthail_ui::rows::memo(key.clone(), shows, || {
            let mut body = col().grow(1.0).shrink().min_w(0.0).gap(theme::space::S2).child(text(crate::over::preview(&h.title)).font(k.text(BODY)).color(theme::ink()).truncate());
            if !h.status.is_empty() {
                body = body.child(text(crate::over::preview(&h.status)).font(k.text(META)).color(theme::ink2()).truncate());
            }
            let r = row()
                .key(key.clone())
                .w_full()
                .h(form::target(k.text_size(if h.status.is_empty() { 30.0 } else { 44.0 })))
                .gap(theme::space::S8)
                .items_center()
                .px(theme::space::S8)
                .radius(theme::radius::CONTROL)
                .on_press({
                    let pick = pick.clone();
                    move |s: &mut App, tx: &mut Tx| run(s, pick.clone(), tx)
                })
                .child(mark(&h.look))
                .child(body)
                .child(text(crate::over::preview(&h.badge)).font(k.text(CAPTION)).color(theme::ink3()));
            if active { r.fill(theme::selected()).children((!form::touch()).then(|| icon(&icons::ENTER, k.text_size(12.0)).color(theme::ink3()))) } else { r.hover(theme::hover()) }
        }));
    }
    if form::touch() {
        let close = TxHandler::new(|s: &mut App, _: &mut Tx| s.ov.jump = None);
        layer.extend(agenthail_ui::dialog::full("jump", "Jump to", &close, search, list, k));
        return;
    }
    let search = search.child(ui::ghost_keys(&["esc"], k));
    let foot = row()
        .w_full()
        .gap(theme::space::S12)
        .items_center()
        .px(theme::space::S16)
        .py(theme::space::S8)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme::line())
        .child(row().gap(theme::space::S4).items_center().child(ui::ghost_keys(&["↑", "↓"], k)).child(text("move".to_string()).font(k.text(CAPTION)).color(theme::ink3())))
        .child(row().gap(theme::space::S4).items_center().child(ui::ghost_keys(&["⏎"], k)).child(text("open".to_string()).font(k.text(CAPTION)).color(theme::ink3())))
        .child(ui::spacer())
        .child(text("Projects, work, chats and commands, then older Codex threads".to_string()).font(k.text(CAPTION)).color(theme::ink3()).wrap().shrink().min_w(0.0).key("jump-hint"));
    let panel = col()
        .key("jump")
        .w_full()
        .max_w(k.text_size(640.0))
        .radius(theme::radius::CARD)
        .backdrop_blur(theme::paint().blur)
        .fill(theme::paint().float)
        .border(1.0, theme::glass_edge().unwrap_or(rune::Color::TRANSPARENT))
        .box_shadow(theme::float_shadow(theme::paint().dark))
        .child(search)
        .child(col().key("jump-list").w_full().max_h(520.0).scroll(ScrollSpec { stick_bottom: false }).child(list))
        .child(foot);
    layer.push(
        col()
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .items_center()
            .pt(84.0)
            .px(24.0)
            .fill(Color::BLACK.alpha(if theme::paint().dark { 0.45 } else { 0.18 }))
            .on_press(|s: &mut App| s.ov.jump = None)
            .child(panel.on_press(|_: &mut App| {})),
    );
}
