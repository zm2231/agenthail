use agenthail_ui::nav::Route;
use rune::{Key, KeyEvent, Mods};

use super::rows_memo_lines::settle;
use super::*;
use crate::ui::chat_pane;

const CMD: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: false, logo: false };

const UI: &str = r#"
import * as ui from "@rune/ui";
import { app, open, run } from "@agenthail/api";

let pressed = 0;

export function render(view) {
    const waiting = app.chats.filter((c) => c.state === "waiting");
    return (
        <col pad={24} gap={8} scrollY>
            <text size={20} color="ink">{`${app.chats.length} chats, ${waiting.length} waiting`}</text>
            <row key="count" px={12} py={8} radius={6} fill="raised" onPress={() => { pressed += 1; }}>{`Pressed ${pressed}`}</row>
            {app.chats.map((c) => (
                <row key={`open-${c.id}`} px={12} py={8} radius={6} hover="hover" onPress={() => open(`session/${c.id}`)}>{c.title}</row>
            ))}
        </col>
    );
}

export function first() { open(`session/${app.chats[0].id}`); }
"#;

fn write(dir: &std::path::Path, name: &str, manifest: serde_json::Value, ui: &str) {
    let folder = dir.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("ui.tsx"), ui).unwrap();
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
}

fn own_page() -> serde_json::Value {
    json!({ "title": "Working now", "page": true, "commands": [{ "name": "first", "title": "Open the first chat", "keys": "alt+mod+n" }] })
}

/// The app with one plugin folder, and that folder.
fn with(dir: &Dir, name: &str, manifest: serde_json::Value, ui: &str) -> (Runtime<App>, std::path::PathBuf) {
    let plugins = std::path::PathBuf::from(dir.path()).join("plugins");
    write(&plugins, name, manifest, ui);
    let mut rt = runtime(app(sessions(&["a", "b", "c"]), dir), (1440.0, 900.0));
    let at = plugins.clone();
    rt.update(move |s, _| crate::plugins::start(s, at));
    settle(&mut rt);
    (rt, plugins)
}

fn says(rt: &Runtime<App>, words: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(words)))
}

fn until(rt: &mut Runtime<App>, what: &str, done: impl Fn(&Runtime<App>) -> bool) {
    let start = std::time::Instant::now();
    while !done(rt) {
        assert!(start.elapsed().as_secs() < 8, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
        rt.frame(DT);
    }
}

fn press(rt: &mut Runtime<App>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is drawn"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

fn page(name: &str) -> Route {
    Route::at("plugin", vec![name.into()])
}

#[test]
fn a_typescript_page_shows_live_chats_and_opens_them() {
    if !isolated("plugins::a_typescript_page_shows_live_chats_and_opens_them") {
        return;
    }
    let dir = Dir::new("plugin-page");
    let (mut rt, _) = with(&dir, "working-now", own_page(), UI);
    assert!(says(&rt, "Working now"), "it has a row in the sidebar");
    rt.update(|s, _| crate::over::nav::go(s, page("working-now")));
    settle(&mut rt);
    assert!(says(&rt, "3 chats, 0 waiting"));
    press(&mut rt, "count");
    assert!(says(&rt, "Pressed 1"), "it keeps its own state");
    rt.update(|s, _| {
        let raw = feed::derive::Recorded { sessions: sessions(&["a", "b"]), ..serde_json::from_value(json!({"updatedAt": at(1), "hostEpoch": super::EPOCH, "catalogSeq": 1, "projects": []})).unwrap() };
        s.ov.live = feed::derive::live::Overview::recorded(raw);
        s.panes_moved = true;
        s.built_at = f64::NEG_INFINITY;
    });
    settle(&mut rt);
    assert!(says(&rt, "2 chats, 0 waiting") && says(&rt, "Pressed 1"), "new data draws it again and its state stays");
    press(&mut rt, "open-b");
    assert_eq!(rt.state.selected(), Some("b"));
}

#[test]
fn a_plugins_command_is_like_any_other() {
    if !isolated("plugins::a_plugins_command_is_like_any_other") {
        return;
    }
    let dir = Dir::new("plugin-command");
    let (mut rt, folder) = with(&dir, "working-now", own_page(), UI);
    let id = "plugin.working-now.first";
    assert_eq!(crate::commands::shown_keys(id).as_deref(), Some("⌥⌘N"));
    let mut sc = crate::commands::Shortcuts::default();
    assert_eq!(sc.set("refresh", feed::shortcuts::Stored::parse("alt+mod+n")), Err("Open the first chat"), "Settings knows who has its keys");
    rt.key(KeyEvent { key: Key::Command('n'), mods: Mods { alt: true, ..CMD } });
    settle(&mut rt);
    assert!(rt.state.selected().is_some(), "its keys run it");
    rt.update(crate::shell::go::jump);
    settle(&mut rt);
    assert!(crate::over::jump::hit_keys(&rt.state).contains(&format!("hit-cmd:{id}")));
    std::fs::remove_dir_all(folder.join("working-now")).unwrap();
    until(&mut rt, "it goes with the plugin", |_| crate::commands::command(id).is_none());
    assert_eq!(crate::commands::shown_keys(id), None);
}

#[test]
fn saving_a_file_changes_the_page_and_a_mistake_changes_nothing() {
    if !isolated("plugins::saving_a_file_changes_the_page_and_a_mistake_changes_nothing") {
        return;
    }
    let dir = Dir::new("plugin-reload");
    let (mut rt, folder) = with(&dir, "working-now", own_page(), UI);
    rt.update(|s, _| crate::over::nav::go(s, page("working-now")));
    settle(&mut rt);
    std::fs::write(folder.join("working-now/ui.tsx"), UI.replace(" waiting`", " need you`")).unwrap();
    until(&mut rt, "the page changes as it's saved", |rt| says(rt, "3 chats, 0 need you"));
    std::fs::write(folder.join("working-now/ui.tsx"), "export function render( {").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1200));
    settle(&mut rt);
    assert!(says(&rt, "3 chats, 0 need you"), "a file that doesn't build leaves the page");
    std::fs::write(folder.join("working-now/ui.tsx"), UI).unwrap();
    until(&mut rt, "and it takes the next one that does", |rt| says(rt, "3 chats, 0 waiting"));
}

#[test]
fn a_plugin_that_breaks_or_never_ends_stops_alone() {
    let bad = [("throws", "throw new Error('no such thing');"), ("never-ends", "for (;;) {}")];
    if !isolated("plugins::a_plugin_that_breaks_or_never_ends_stops_alone") {
        return;
    }
    for (name, body) in bad {
        let dir = Dir::new(&format!("plugin-{name}"));
        let (mut rt, _) = with(&dir, name, json!({ "title": "Broken", "page": true }), &format!("export function render() {{ {body} }}"));
        rt.update(|s, _| crate::over::nav::go(s, Route::session("a")));
        settle(&mut rt);
        rt.key(KeyEvent { key: Key::Command('d'), mods: CMD });
        settle(&mut rt);
        rt.update(move |s, _| crate::over::nav::go(s, page(name)));
        settle(&mut rt);
        assert_eq!(rt.state.route(), Some(&page(name)));
        assert_eq!(rt.state.chats.iter().next().and_then(|p| p.nav.route()), Some(&Route::session("a")));
        rt.update(|s, _| chat_pane::activate(s, chat_pane::FIRST));
        rt.update(|s, _| s.chat_mut().composer.focused = true);
        for c in "hi".chars() {
            rt.key(KeyEvent { key: Key::Text(c.into()), mods: Mods::default() });
            rt.frame(DT);
        }
        assert_eq!(rt.state.chat().composer.text, "hi", "{name}: the chat beside it works");
    }
}

#[test]
fn a_plugin_draws_a_built_in_page_until_its_gone_or_broken() {
    if !isolated("plugins::a_plugin_draws_a_built_in_page_until_its_gone_or_broken") {
        return;
    }
    let dir = Dir::new("plugin-replaces");
    let (mut rt, folder) = with(&dir, "my-home", json!({ "title": "My home", "replaces": "home" }), UI);
    rt.update(|s, _| crate::over::nav::go(s, Route::home()));
    settle(&mut rt);
    assert!(says(&rt, "3 chats, 0 waiting") && !rt.presented("home-page").is_some());
    write(&folder, "my-home", json!({ "title": "My home", "replaces": "home" }), "export function render() { throw new Error('broken'); }");
    until(&mut rt, "the app draws its own when the plugin breaks", |rt| rt.presented("home-page").is_some());
    write(&folder, "my-home", json!({ "title": "My home", "replaces": "home" }), UI);
    until(&mut rt, "a fixed one is back", |rt| says(rt, "3 chats, 0 waiting"));
    std::fs::remove_dir_all(folder.join("my-home")).unwrap();
    until(&mut rt, "and without it the app draws its own", |rt| rt.presented("home-page").is_some());
}

#[test]
fn a_plugin_reaches_nothing_but_the_api() {
    if !isolated("plugins::a_plugin_reaches_nothing_but_the_api") {
        return;
    }
    let dir = Dir::new("plugin-sandbox");
    let ui = r#"export function render() {
        const found = [];
        if (typeof process !== "undefined") found.push("process");
        if (typeof fetch !== "undefined") found.push("fetch");
        if (typeof XMLHttpRequest !== "undefined") found.push("XMLHttpRequest");
        if (typeof WebSocket !== "undefined") found.push("WebSocket");
        for (const m of ["fs", "node:fs", "child_process", "../../../layout.json"]) { try { require(m); found.push(m); } catch {} }
        return <text>{`reached: ${found.join(",") || "nothing"}`}</text>;
    }"#;
    let (mut rt, _) = with(&dir, "nosy", json!({ "title": "Nosy", "page": true }), ui);
    rt.update(|s, _| crate::over::nav::go(s, page("nosy")));
    settle(&mut rt);
    assert!(says(&rt, "reached: nothing"));
}
