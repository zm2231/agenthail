use feed::create::Outcome;

use super::super::redraw::answering as answering_paths;
use super::*;
use crate::ui::new_session;

const TASK: &str = "Move the usage meters into the status menu, and check the sideways layout on the folded cover before the release.";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Form {
    Ready,
    FromHome,
    Codex,
    ManyChoices,
    OneComputer,
    NoProjects,
    Loading,
    LoadFailed,
    Unreachable,
    Written,
    Starting,
    Refused,
    Halted,
    Unknown,
    UnknownForGood,
    MessageUnknown,
    Running,
    Submitted,
    Worktree,
}

fn options(form: Form, path: &str) -> serde_json::Value {
    let mut projects = vec![json!({"id": "p1", "displayName": "Agenthail Phone", "rootPath": "/work/agenthail-phone", "kind": "git"})];
    let mut folders = vec!["/work/scratch".to_string()];
    match form {
        Form::NoProjects => {
            projects.clear();
            folders.clear();
        }
        Form::ManyChoices => {
            let names = ["Billing exports and the monthly reconciliation reports", "City builder", "Contract parser", "Customer portal", "Design tokens", "Field notes", "Invoice reminders", "Kitchen inventory", "Lesson planner", "Marketing site", "Northwind storefront checkout", "Onboarding emails", "Payroll import", "Recipe box", "Support inbox triage", "Travel planner", "Uptime dashboard", "Warehouse scanner"];
            projects.extend(names.iter().map(|n| json!({"id": n, "displayName": n, "rootPath": format!("/work/{}", n.to_lowercase().replace(' ', "-")), "kind": "git"})));
            folders.extend((1..7).map(|i| format!("/work/experiments/2026/a-folder-with-a-long-name-{i}")));
        }
        _ => projects.extend(["Customer portal", "Marketing site", "Support inbox triage"].iter().map(|n| json!({"id": n, "displayName": n, "rootPath": format!("/work/{}", n.to_lowercase().replace(' ', "-")), "kind": "git"}))),
    }
    let mut surfaces = vec![json!({"id": "claude", "workspace": true, "connected": true}), json!({"id": "codex", "workspace": true, "connected": true}), json!({"id": "devin", "label": "Devin", "workspace": true, "connected": true, "modes": ["ask", "plan"]})];
    if form == Form::Codex || path.contains("codex-only") {
        surfaces.remove(0);
    }
    json!({
        "surfaces": surfaces,
        "projects": projects,
        "folders": folders,
        "launchers": [{"id": "tmux", "label": "tmux", "agents": ["claude", "codex"], "available": true, "sessionOptions": false}],
        "claudeConfigRoots": [
            {"name": "default", "root": "/c/one", "primary": true, "login": "claude.ai", "signedInAs": {"email": "sam@example.com"}},
            {"name": "second", "root": "/c/two", "login": "claude.ai", "signedInAs": {"email": "sam.work@example.com"}},
        ],
    })
}

fn computer(form: Form) -> feed::catalog::Client {
    if form == Form::Loading {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", held.local_addr().unwrap());
        std::mem::forget(held);
        return feed::catalog::Client::new(&base, "t");
    }
    answering_paths(move |path| read(form, path)).0
}

pub(super) fn read(form: Form, path: &str) -> serde_json::Value {
    if path.starts_with("/api/v1/hosts") {
        let hosts = if form == Form::OneComputer { json!([]) } else { json!([{"id": "h2", "name": "Build server", "state": "connected"}, {"id": "h3", "name": "MacBook Pro", "state": "offline"}]) };
        json!({"host": {"id": "h1", "name": "Mac mini"}, "hosts": hosts})
    } else if path.starts_with("/api/v1/session-options/claude-pick") {
        json!({"pick": {"root": "", "name": "default", "reason": "most left this week, resets Friday"}})
    } else if path.starts_with("/api/v1/session-options/claude-usage") {
        let two = path.contains("two");
        json!({"root": if two { "/c/two" } else { "/c/one" }, "usage": {"limits": [{"kind": "5h", "percent": if two { 71 } else { 12 }}, {"kind": "weekly", "percent": if two { 88 } else { 34 }}]}})
    } else if path.starts_with("/api/v1/session-options") {
        if form == Form::LoadFailed { json!("the computer sent something else") } else { options(form, path) }
    } else if path.starts_with("/api/v1/models") {
        json!({"models": [{"id": "default", "displayName": "Default (recommended)", "default": true, "supportedReasoningEfforts": ["low", "medium", "high"]}, {"id": "opus", "displayName": "Opus"}, {"id": "sonnet", "displayName": "Sonnet"}]})
    } else {
        json!({})
    }
}

fn form_open(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), dark: bool, form: Form) -> Runtime<App> {
    let mut rt = opened(dir, size, shape, Data::Busy, dark);
    rt.update(|s, _| {
        (s.fixtures, s.snapshots) = (None, 3);
        s.hosts.connected(computer(form));
    });
    rt.update(move |s, tx| {
        let folder = if matches!(form, Form::NoProjects | Form::FromHome) { String::new() } else { "/work/agenthail-phone".into() };
        new_session::open(s, new_session::Prefill { folder, ..Default::default() }, tx);
    });
    let settled = if matches!(form, Form::Loading) { 40 } else { 90 };
    for _ in 0..settled {
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let written = !matches!(form, Form::Ready | Form::FromHome | Form::Codex | Form::ManyChoices | Form::OneComputer | Form::NoProjects | Form::Loading | Form::LoadFailed);
    rt.update(move |s, _| {
        if written {
            new_session::write_for_test(s, TASK);
        }
        match form {
            Form::Starting => new_session::starting_for_test(s),
            Form::Refused => new_session::outcome_for_test(s, Outcome::Failed("Claude isn't signed in on Mac mini. Sign in there, then try again.".into())),
            Form::Halted => new_session::outcome_for_test(s, Outcome::Halted { session: "a".into(), message: "Claude is out of usage until 4:30 PM.".into() }),
            Form::Unknown | Form::UnknownForGood => {
                let message = feed::create::unconfirmed("Agenthail can't tell whether this chat started.");
                new_session::outcome_for_test(s, Outcome::Unknown { message, again: form == Form::Unknown });
            }
            Form::MessageUnknown => new_session::outcome_for_test(s, Outcome::MessageUnknown("a".into())),
            Form::Running => new_session::outcome_for_test(s, Outcome::Running("Agenthail is still starting this chat. It appears in Chats once it starts.".into())),
            Form::Submitted => new_session::outcome_for_test(s, Outcome::Submitted("Submitted to tmux. It appears in Chats once it starts.".into())),
            Form::Worktree => new_session::worktree_for_test(s),
            Form::Unreachable => {
                s.snapshots = 3;
                crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
            }
            _ => {}
        }
    });
    settle(&mut rt);
    frames(&mut rt);
    rt
}

impl Screen {
    pub(super) fn keyboard(self) -> f32 {
        if matches!(self, Screen::Cover) { 300.0 } else { 335.0 }
    }
}

pub(super) fn on(dir: &Dir, screen: Screen, dark: bool, form: Form) -> Runtime<App> {
    form_open(dir, screen.size(), |rt| screen.shape(rt), dark, form)
}

pub(super) fn tap(rt: &mut Runtime<App>, key: &'static str) {
    rt.update(move |_, tx| tx.scroll_into_view(key.to_string()));
    settle(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    settle(rt);
    frames(rt);
}

pub(super) fn keyboard_up(rt: &mut Runtime<App>, screen: Screen) {
    tap(rt, "new-session-message");
    rt.set_keyboard_inset(screen.keyboard());
    settle(rt);
    frames(rt);
}

const STATES: [(&str, Form); 17] = [
    ("ready", Form::Ready),
    ("from-home", Form::FromHome),
    ("codex", Form::Codex),
    ("many", Form::ManyChoices),
    ("one-computer", Form::OneComputer),
    ("no-projects", Form::NoProjects),
    ("loading", Form::Loading),
    ("load-failed", Form::LoadFailed),
    ("unreachable", Form::Unreachable),
    ("starting", Form::Starting),
    ("refused", Form::Refused),
    ("halted", Form::Halted),
    ("unknown", Form::Unknown),
    ("unknown-for-good", Form::UnknownForGood),
    ("running", Form::Running),
    ("submitted", Form::Submitted),
    ("worktree", Form::Worktree),
];

fn scroll_sheet(rt: &mut Runtime<App>, list: &'static str) {
    rt.update(move |_, tx| tx.scroll_to_y(list, 9000.0));
    settle(rt);
}

fn new_chat_shots(test: &str, screen: Screen, dark: bool) {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated(&format!("phone_pages::new_chat::{test}")) {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    let look = if dark { "dark" } else { "light" };
    let mut shot = |rt: &mut Runtime<App>, tag: &str| shots.take(rt, screen.size(), &format!("new-chat-{tag}-{}-{look}", screen.name()));
    let dir = Dir::new("phone-new-chat");
    for (tag, form) in STATES {
        let mut rt = on(&dir, screen, dark, form);
        shot(&mut rt, tag);
    }
    let mut rt = on(&dir, screen, dark, Form::Written);
    shot(&mut rt, "written");
    keyboard_up(&mut rt, screen);
    shot(&mut rt, "keyboard");
    let mut rt = on(&dir, screen, dark, Form::Unreachable);
    keyboard_up(&mut rt, screen);
    shot(&mut rt, "unreachable-keyboard");
    let mut rt = on(&dir, screen, dark, Form::Unknown);
    keyboard_up(&mut rt, screen);
    shot(&mut rt, "unknown-keyboard");
    for (tag, form) in [("options", Form::Written), ("options-codex", Form::Codex), ("options-copy", Form::Worktree)] {
        let mut rt = on(&dir, screen, dark, form);
        tap(&mut rt, "new-session-options");
        shot(&mut rt, tag);
        scroll_sheet(&mut rt, "new-session-options-sheet-body");
        shot(&mut rt, &format!("{tag}-end"));
    }
    let mut rt = on(&dir, screen, dark, Form::Written);
    tap(&mut rt, "new-session-options");
    tap(&mut rt, "new-session-launcher");
    tap(&mut rt, "new-session-launcher-1");
    shot(&mut rt, "options-in-terminal");
    let mut rt = on(&dir, screen, dark, Form::Written);
    tap(&mut rt, "new-session-options");
    tap(&mut rt, "new-session-alias");
    rt.set_keyboard_inset(screen.keyboard());
    settle(&mut rt);
    shot(&mut rt, "options-keyboard");
    let mut rt = on(&dir, screen, dark, Form::ManyChoices);
    tap(&mut rt, "new-session-place");
    shot(&mut rt, "choosing-project");
    scroll_sheet(&mut rt, "new-session-place-sheet-body");
    shot(&mut rt, "choosing-project-end");
    tap(&mut rt, "new-session-another-folder");
    shot(&mut rt, "another-folder");
    let mut rt = on(&dir, screen, dark, Form::Written);
    tap(&mut rt, "new-session-more");
    shot(&mut rt, "more");
    tap(&mut rt, "new-session-discard");
    shot(&mut rt, "discard");
    let mut rt = on(&dir, screen, dark, Form::UnknownForGood);
    tap(&mut rt, "new-session-again");
    shot(&mut rt, "start-again");
    if matches!(screen, Screen::Cover) {
        let mut rt = on(&dir, screen, dark, Form::MessageUnknown);
        shot(&mut rt, "message-unknown");
    }
    crate::look::hold_text_scale(Some(1.6));
    let mut rt = on(&dir, screen, dark, Form::Written);
    shot(&mut rt, "largest-text");
    keyboard_up(&mut rt, screen);
    shot(&mut rt, "largest-text-keyboard");
    let mut rt = on(&dir, screen, dark, Form::Halted);
    shot(&mut rt, "largest-text-halted");
    let mut rt = on(&dir, screen, dark, Form::Written);
    tap(&mut rt, "new-session-options");
    shot(&mut rt, "largest-text-options");
}

#[test]
fn new_chat_cover_dark_shot() {
    new_chat_shots("new_chat_cover_dark_shot", Screen::Cover, true);
}

#[test]
fn new_chat_cover_light_shot() {
    new_chat_shots("new_chat_cover_light_shot", Screen::Cover, false);
}

#[test]
fn new_chat_phone_dark_shot() {
    new_chat_shots("new_chat_phone_dark_shot", Screen::Phone, true);
}

#[test]
fn new_chat_phone_light_shot() {
    new_chat_shots("new_chat_phone_light_shot", Screen::Phone, false);
}

#[test]
fn new_chat_upright_dark_shot() {
    new_chat_shots("new_chat_upright_dark_shot", Screen::Upright, true);
}

#[test]
fn new_chat_upright_light_shot() {
    new_chat_shots("new_chat_upright_light_shot", Screen::Upright, false);
}

#[test]
fn new_chat_sideways_dark_shot() {
    new_chat_shots("new_chat_sideways_dark_shot", Screen::Sideways, true);
}

#[test]
fn new_chat_sideways_light_shot() {
    new_chat_shots("new_chat_sideways_light_shot", Screen::Sideways, false);
}

#[test]
fn mac_new_chat_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::new_chat::mac_new_chat_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    for (look, dark) in [("dark", true), ("light", false)] {
        for (size, name) in [((1440.0, 900.0), "wide"), (crate::shell::onscreen::MIN_SIZE, "narrowest")] {
            for (tag, form) in STATES {
                let dir = Dir::new("mac-new-chat");
                let mut rt = form_open(&dir, size, |_| {}, dark, form);
                shots.take(&mut rt, size, &format!("mac-new-chat-{tag}-{name}-{look}"));
            }
        }
    }
}
