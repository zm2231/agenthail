mod data;
mod jump;
mod layout;
mod now;
mod project;
mod session;
mod sessions;
mod ui;
mod work;

use std::collections::{HashMap, HashSet};

use rune::{AppSpec, Chrome, Cx, El, Key, KeyEvent, TextEdit, Tx, WindowOptions};
use rune_kit::shell::{self, PaneState};
use rune_kit::{KitCx, KitTheme};

use crate::data::{Need, Target, World};

#[derive(Clone, PartialEq, Debug)]
pub enum Screen {
    Now,
    Session(String),
    Project(String),
    Work(feed::derive::WorkKey),
    Sessions,
}

pub struct App {
    pub theme: KitTheme,
    pub d: World,
    pub needs: Vec<Need>,
    pub hands_on: Vec<String>,
    pub screen: Screen,
    pub back: Vec<Screen>,
    pub now_brief: bool,
    pub now_side: PaneState,
    pub now_rail: PaneState,
    pub now_centre_hidden: bool,
    pub now_focus: Option<(usize, [bool; 3])>,
    pub boards: HashMap<String, bool>,
    pub persist: bool,
    pub sidebar: PaneState,
    pub inspector: PaneState,
    pub jump: Option<TextEdit>,
    pub jump_ix: usize,
    pub composer: TextEdit,
    pub need_ix: usize,
    pub open_folds: HashSet<String>,
    pub open_lanes: HashSet<String>,
    pub widths: HashMap<String, f32>,
    pub to_lead: bool,
    pub to_open: bool,
    pub notice: Option<String>,
    pub ask: Option<data::Ask>,
    pub ask_pick: Option<usize>,
    pub replayed: bool,
    pub sessions_filter: usize,
    pub sessions_project: Option<String>,
    pub sessions_project_open: bool,
    pub sessions_query: TextEdit,
}

fn arg(name: &str) -> Option<String> {
    let args = rune::extra_args();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn init() -> App {
    let json = arg("--fixture").and_then(|p| std::fs::read_to_string(p).ok()).or_else(data::recorded);
    let d = json.and_then(|j| World::from_json(&j).ok()).unwrap_or_else(|| World::new(Default::default()));
    let mut needs = d.needs();
    let replay = !rune::extra_args().iter().any(|a| a == "--no-replay");
    let ask = if replay { d.last_ask() } else { None };
    needs.extend(ask.as_ref().and_then(|a| d.ask_need(a)));
    feed::derive::needs::arrange(&mut needs, None);
    let hands_on = d.hands_on(&[]).iter().map(|s| s.id.clone()).collect();
    let mut app = App {
        theme: ui::theme(),
        d,
        needs,
        hands_on,
        screen: Screen::Now,
        back: Vec::new(),
        now_brief: false,
        now_side: PaneState::new(300.0).range(200.0, 480.0),
        now_rail: PaneState::new(340.0).range(260.0, 520.0),
        now_centre_hidden: false,
        now_focus: None,
        boards: HashMap::new(),
        persist: false,
        sidebar: PaneState::new(300.0).range(200.0, 480.0),
        inspector: PaneState::new(340.0).range(260.0, 520.0),
        jump: None,
        jump_ix: 0,
        composer: TextEdit::new(""),
        need_ix: 0,
        open_folds: HashSet::new(),
        open_lanes: HashSet::new(),
        widths: HashMap::new(),
        to_lead: true,
        to_open: false,
        notice: None,
        replayed: ask.is_some(),
        ask,
        ask_pick: None,
        sessions_filter: 0,
        sessions_project: None,
        sessions_project_open: false,
        sessions_query: TextEdit::new(""),
    };
    let Some(view) = arg("--view") else {
        app.persist = !std::env::args().any(|a| a == "--snap" || a == "--tree");
        if app.persist {
            layout::load(&mut app);
        }
        return app;
    };
    match view.as_str() {
        "now" | "now-a" => {}
        "now-collapsed" => layout::toggle_pane(&mut app, 2),
        "now-focused" => layout::focus_pane(&mut app, 1),
        "now-brief" | "now-b" => app.now_brief = true,
        "session" => {
            let id = arg("--session").or_else(|| app.hands_on.first().cloned()).unwrap_or_default();
            app.screen = Screen::Session(id);
        }
        "project-a" | "project-b" | "project-chat" | "project-board" => {
            let key = arg("--project").or_else(|| app.d.projects.first().map(|p| p.key.clone())).unwrap_or_default();
            app.boards.insert(key.clone(), matches!(view.as_str(), "project-b" | "project-board"));
            app.screen = Screen::Project(key);
        }
        "sessions" => app.screen = Screen::Sessions,
        "sessions-working" => {
            app.screen = Screen::Sessions;
            app.sessions_filter = 1;
        }
        "work" => {
            let id = arg("--item").unwrap_or_else(|| "agenthail-W595".into());
            let key = app.d.work.keys().filter(|k| k.id == id && arg("--ledger").is_none_or(|l| k.ledger == l)).min().cloned();
            app.screen = Screen::Work(key.unwrap_or_else(|| feed::derive::WorkKey::new(arg("--ledger").unwrap_or_default(), id)));
        }
        "jump" => {
            app.now_brief = true;
            open_jump(&mut app, arg("--query").as_deref().unwrap_or(""));
        }
        _ => {}
    }
    app
}

pub fn go(s: &mut App, to: Screen) {
    if s.screen != to {
        let from = std::mem::replace(&mut s.screen, to);
        s.back.push(from);
    }
    s.jump = None;
    s.composer = TextEdit::new("");
    s.to_lead = true;
    s.notice = None;
}

pub fn open_target(s: &mut App, t: &Target) {
    match t {
        Target::Session(id) => go(s, Screen::Session(id.clone())),
        Target::Work(key) => go(s, Screen::Work(key.clone())),
        Target::Project(key) => go(s, Screen::Project(key.clone())),
    }
}

pub fn next_need(s: &mut App) {
    if s.needs.is_empty() {
        return;
    }
    let current = match &s.screen {
        Screen::Session(id) => s.needs.iter().position(|n| n.target == Target::Session(id.clone())),
        Screen::Work(key) => s.needs.iter().position(|n| matches!(&n.target, Target::Work(k) if k == key)),
        _ => None,
    };
    let ix = current.map(|i| (i + 1) % s.needs.len()).unwrap_or(0);
    s.need_ix = ix;
    let t = s.needs[ix].target.clone();
    open_target(s, &t);
}

pub fn open_jump(s: &mut App, query: &str) {
    let mut edit = TextEdit::new(query);
    edit.focused = true;
    s.jump = Some(edit);
    s.jump_ix = 0;
}

pub fn act(s: &mut App, what: &str) {
    s.notice = Some(format!("{what}: preview only, nothing was sent"));
}

fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('k') {
        if s.jump.is_some() {
            s.jump = None;
        } else {
            open_jump(s, "");
            tx.focus("jump-input", false);
        }
        return true;
    }
    if s.jump.is_some() {
        if !ev.mods.cmd {
            return jump::key(s, ev, tx);
        }
        s.jump = None;
    }
    if ev.mods.cmd && ev.mods.alt {
        let base = tx.key_base().map(|c| c.to_ascii_lowercase());
        match (&s.screen, base) {
            (Screen::Now, Some(c @ ('1' | '2' | '3'))) => {
                let i = c as usize - '1' as usize;
                if ev.mods.shift { layout::focus_pane(s, i) } else { layout::toggle_pane(s, i) }
                return true;
            }
            (Screen::Now, Some('b')) => {
                s.now_brief = !s.now_brief;
                return true;
            }
            (Screen::Project(key), Some('b')) => {
                let key = key.clone();
                layout::toggle_board(s, &key);
                return true;
            }
            _ => {}
        }
    }
    if ev.is_command('s') && ev.mods.shift {
        go(s, Screen::Sessions);
        return true;
    }
    if ev.is_command('j') {
        next_need(s);
        return true;
    }
    if ev.is_command('n') && ev.mods.shift && !ev.mods.alt && !ev.mods.ctrl {
        go(s, Screen::Now);
        return true;
    }
    for (i, c) in ['1', '2', '3', '4', '5'].iter().enumerate() {
        if ev.is_command(*c) && !ev.mods.alt {
            if let Some(id) = s.hands_on.get(i).cloned() {
                go(s, Screen::Session(id));
            }
            return true;
        }
    }
    if ev.mods.ctrl && matches!(ev.key, Key::Tab) {
        if !s.hands_on.is_empty() {
            let at = match &s.screen {
                Screen::Session(id) => s.hands_on.iter().position(|x| x == id),
                _ => None,
            };
            let n = s.hands_on.len();
            let ix = match at {
                Some(i) if ev.mods.shift => (i + n - 1) % n,
                Some(i) => (i + 1) % n,
                None => 0,
            };
            let id = s.hands_on[ix].clone();
            go(s, Screen::Session(id));
        }
        return true;
    }
    if shell::is_sidebar_toggle(ev) {
        if matches!(s.screen, Screen::Now) && !s.now_brief {
            layout::toggle_pane(s, 0);
        } else {
            s.sidebar.toggle();
        }
        return true;
    }
    if s.composer.focused {
        return false;
    }
    match &ev.key {
        Key::Escape => {
            if matches!(s.screen, Screen::Now) && !s.now_brief && layout::restore(s) {
                return true;
            }
            if let Some(prev) = s.back.pop() {
                s.screen = prev;
            }
            true
        }
        Key::Text(t) if !ev.mods.cmd && !ev.mods.ctrl => match t.to_lowercase().as_str() {
            "l" => {
                if let Screen::Project(key) = &s.screen {
                    if let Some(lead) = s.d.project(key).and_then(|p| p.lead.clone()) {
                        go(s, Screen::Session(lead));
                    }
                }
                true
            }
            "v" => {
                match &s.screen {
                    Screen::Now => s.now_brief = !s.now_brief,
                    Screen::Project(key) => {
                        let key = key.clone();
                        layout::toggle_board(s, &key);
                    }
                    _ => {}
                }
                true
            }
            "a" if matches!(s.screen, Screen::Work(_)) => {
                act(s, "Approved outcome");
                true
            }
            "c" if matches!(s.screen, Screen::Work(_)) => {
                act(s, "Ask for changes");
                true
            }
            _ => false,
        },
        Key::Enter => {
            if matches!(s.screen, Screen::Now) {
                if let Some(t) = s.needs.get(s.need_ix).map(|n| n.target.clone()) {
                    open_target(s, &t);
                }
                return true;
            }
            false
        }
        Key::Down if matches!(s.screen, Screen::Now) => {
            s.need_ix = (s.need_ix + 1).min(s.needs.len().saturating_sub(1));
            true
        }
        Key::Up if matches!(s.screen, Screen::Now) => {
            s.need_ix = s.need_ix.saturating_sub(1);
            true
        }
        _ => false,
    }
}

fn view(s: &App, cx: &mut Cx<App>) -> El {
    ui::set_dark(cx.system_dark());
    cx.with_kit(&s.theme, |cx| window(s, cx))
}

fn window(s: &App, cx: &mut Cx<App>) -> El {
    let k = cx.kit();
    let mut layer = Vec::new();
    let body = match &s.screen {
        Screen::Now => {
            if s.now_brief {
                now::brief(s, cx, &mut layer)
            } else {
                now::panes(s, cx, &mut layer)
            }
        }
        Screen::Session(id) => session::view(s, cx, id, &mut layer),
        Screen::Project(key) => {
            if layout::board_for(s, key) {
                project::board(s, cx, key, &mut layer)
            } else {
                project::lead(s, cx, key, &mut layer)
            }
        }
        Screen::Work(key) => work::view(s, cx, key, &mut layer),
        Screen::Sessions => sessions::view(s, cx, &mut layer),
    };
    if s.jump.is_some() {
        jump::view(s, &mut layer, &k);
    }
    if let Some(n) = &s.notice {
        layer.push(ui::notice(n, &k));
    }
    layout::save(s);
    rune_kit::root(ui::backdrop(body, &k), layer)
}

fn main() {
    let chrome = Chrome { full_size_content: true, traffic_lights: Some((16.0, 25.0)), drag_regions: true };
    rune::App::new(AppSpec {
        on_key: Some(on_key),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        min_size: Some((1100.0, 700.0)),
        ..AppSpec::new("Agenthail", (1280.0, 800.0), init, view)
    })
    .chrome(chrome)
    .window_options(WindowOptions { transparent: true, resizable: true, visible: true, ..Default::default() })
    .run();
}
