use feed::create::Outcome;

use super::super::redraw::answering as answering_paths;
use super::*;
use crate::ui::new_session;

const TASK: &str = "Move the usage meters into the status menu, and check the sideways layout on the folded cover before the release.";

#[derive(Clone, Copy, PartialEq)]
enum Form {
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
    Keyboard,
    Starting,
    Refused,
    Halted,
    Unknown,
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
    let mut surfaces = vec![json!({"id": "claude", "workspace": true, "connected": true}), json!({"id": "codex", "workspace": true, "connected": true})];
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
    answering_paths(move |path| {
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
    })
    .0
}

fn form_open(dir: &Dir, size: (f32, f32), shape: impl FnOnce(&mut Runtime<App>), dark: bool, form: Form) -> Runtime<App> {
    let mut rt = opened(dir, size, shape, Data::Busy, dark);
    rt.update(|s, _| {
        s.fixtures = None;
        s.hosts.connected(computer(form));
    });
    rt.update(move |s, tx| {
        let folder = if matches!(form, Form::NoProjects | Form::FromHome) { String::new() } else { "/work/agenthail-phone".into() };
        new_session::open(s, new_session::Prefill { host: String::new(), folder }, tx);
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
            Form::Unknown => new_session::outcome_for_test(s, Outcome::Unknown { session: None, message: "Agenthail can't tell whether this chat started. Check the sidebar before trying again.".into() }),
            Form::Submitted => new_session::outcome_for_test(s, Outcome::Submitted("Agenthail is still starting this chat. It appears in the sidebar once it starts.".into())),
            Form::Worktree => new_session::worktree_for_test(s),
            Form::Unreachable => {
                s.snapshots = 3;
                crate::ui::connect::down(s, feed::connect::Problem::NotRunning("http://127.0.0.1:7412".into()));
            }
            _ => {}
        }
    });
    settle(&mut rt);
    rt
}

fn on(dir: &Dir, screen: Screen, dark: bool, form: Form) -> Runtime<App> {
    form_open(dir, screen.size(), |rt| screen.shape(rt), dark, form)
}

fn tap(rt: &mut Runtime<App>, key: &'static str) {
    rt.update(move |_, tx| tx.scroll_into_view(key.to_string()));
    settle(rt);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn keyboard_up(rt: &mut Runtime<App>, screen: Screen) {
    tap(rt, "new-session-message");
    rt.set_keyboard_inset(match screen {
        Screen::Cover => 300.0,
        _ => 335.0,
    });
    settle(rt);
}

fn to_the_end(rt: &mut Runtime<App>) {
    rt.update(|_, tx| tx.scroll_to_y("new-session", 9000.0));
    settle(rt);
}

const STATES: [(&str, Form); 15] = [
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
    ("submitted", Form::Submitted),
    ("worktree", Form::Worktree),
];

#[test]
fn new_chat_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("phone_pages::new_chat::new_chat_shot") {
        return;
    }
    let Some(mut shots) = Shots::new() else { return };
    form::follow_width();
    as_phone();
    for (look, dark) in [("dark", true), ("light", false)] {
        for screen in Screen::ALL {
            let mut shot = |rt: &mut Runtime<App>, tag: &str| shots.take(rt, screen.size(), &format!("new-chat-{tag}-{}-{look}", screen.name()));
            for (tag, form) in STATES {
                let dir = Dir::new("phone-new-chat");
                let mut rt = on(&dir, screen, dark, form);
                shot(&mut rt, tag);
                to_the_end(&mut rt);
                shot(&mut rt, &format!("{tag}-end"));
            }
            let dir = Dir::new("phone-new-chat");
            let mut rt = on(&dir, screen, dark, Form::Written);
            keyboard_up(&mut rt, screen);
            shot(&mut rt, "keyboard");
            let mut rt = on(&dir, screen, dark, Form::ManyChoices);
            tap(&mut rt, "new-session-place-trigger");
            shot(&mut rt, "choosing-project");
            crate::look::hold_text_scale(Some(1.6));
            let mut rt = on(&dir, screen, dark, Form::Written);
            shot(&mut rt, "largest-text");
            keyboard_up(&mut rt, screen);
            shot(&mut rt, "largest-text-keyboard");
            crate::look::hold_text_scale(Some(1.0));
            crate::look::release_text_scale();
        }
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways)] {
            let dir = Dir::new("phone-new-chat");
            let mut rt = on(&dir, from, dark, Form::Written);
            rt.update(|_, tx| tx.scroll_to_y("new-session", 300.0));
            settle(&mut rt);
            let tag = format!("new-chat-fold-{}-to-{}", from.name(), to.name());
            shots.take(&mut rt, from.size(), &format!("{tag}-1-before-{look}"));
            reshape(&mut rt, to);
            shots.take(&mut rt, to.size(), &format!("{tag}-2-after-{look}"));
        }
    }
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
