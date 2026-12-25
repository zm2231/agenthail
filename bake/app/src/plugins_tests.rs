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
    until(&mut rt, "it loads", |rt| rt.state.plugins.plugins.len() == 1);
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
    assert_eq!(sc.set("refresh", feed::shortcuts::Stored::parse("alt+mod+n")), Ok(()), "keys it only came with give way");
    assert_eq!(sc.get(id), None);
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
    assert!(rt.state.ov.notice.as_deref().is_some_and(|n| n.contains("working-now wasn't loaded")), "and says so");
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

fn relisted(rt: &mut Runtime<App>, ids: &[&str]) {
    let raw = feed::derive::Recorded { sessions: sessions(ids), ..serde_json::from_value(json!({"updatedAt": at(1), "hostEpoch": super::EPOCH, "catalogSeq": 1, "projects": []})).unwrap() };
    rt.update(|s, _| {
        s.ov.live = feed::derive::live::Overview::recorded(raw);
        s.panes_moved = true;
        s.built_at = f64::NEG_INFINITY;
    });
    settle(rt);
}

fn wait(rt: &mut Runtime<App>, ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
    settle(rt);
}

#[test]
fn a_new_version_that_fails_as_it_starts_changes_nothing() {
    if !isolated("plugins::a_new_version_that_fails_as_it_starts_changes_nothing") {
        return;
    }
    let dir = Dir::new("plugin-bad-start");
    let (mut rt, folder) = with(&dir, "working-now", own_page(), UI);
    rt.update(|s, _| crate::over::nav::go(s, page("working-now")));
    settle(&mut rt);
    let bad = format!("import {{ open, run }} from '@agenthail/api';\nopen('session/c'); run('closeTab');\nthrow new Error('not yet');\nexport function render() {{}}");
    write(&folder, "working-now", json!({ "title": "Renamed", "page": true }), &bad);
    until(&mut rt, "it says it wasn't loaded", |rt| rt.state.ov.notice.as_deref().is_some_and(|n| n.contains("not yet")));
    wait(&mut rt, 100);
    assert_eq!(rt.state.route(), Some(&page("working-now")), "what it asked for isn't done");
    assert!(says(&rt, "Working now") && !says(&rt, "Renamed"));
    assert!(crate::commands::command("plugin.working-now.first").is_some(), "its commands stay");
    relisted(&mut rt, &["a", "b"]);
    assert!(says(&rt, "2 chats, 0 waiting"), "and new data still reaches it");
}

#[test]
fn a_plugin_reads_only_its_own_folder() {
    if !isolated("plugins::a_plugin_reads_only_its_own_folder") {
        return;
    }
    let dir = Dir::new("plugin-links");
    let outside = std::path::PathBuf::from(dir.path()).join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.json"), "{\"word\": \"outside\"}").unwrap();
    let folder = std::path::PathBuf::from(dir.path()).join("plugins/nosy");
    std::fs::create_dir_all(folder.join("lib")).unwrap();
    std::fs::create_dir_all(folder.join("node_modules/big")).unwrap();
    std::fs::write(folder.join("node_modules/big/index.js"), "x".repeat(3 << 20)).unwrap();
    std::fs::write(folder.join("lib/own.ts"), "export const word = 'inside';").unwrap();
    std::os::unix::fs::symlink(outside.join("secret.json"), folder.join("file.json")).unwrap();
    std::os::unix::fs::symlink(&outside, folder.join("linked")).unwrap();
    let ui = r#"import { word } from "./lib/own";
    export function render() {
        const found = [word];
        for (const m of ["./file.json", "./linked/secret.json"]) { try { found.push(require(m).word); } catch {} }
        return <text>{`read: ${found.join(",")}`}</text>;
    }"#;
    let (mut rt, _) = with(&dir, "nosy", json!({ "title": "Nosy", "page": true }), ui);
    rt.update(|s, _| crate::over::nav::go(s, page("nosy")));
    settle(&mut rt);
    assert!(says(&rt, "read: inside") && !says(&rt, "outside"));
}

#[test]
fn a_plugin_runs_only_when_drawn_or_pressed_and_never_for_long() {
    if !isolated("plugins::a_plugin_runs_only_when_drawn_or_pressed_and_never_for_long") {
        return;
    }
    let dir = Dir::new("plugin-time");
    let ui = r#"import { open } from "@agenthail/api";
    const timers = [typeof task, typeof setTimeout, typeof setInterval, typeof AbortSignal, typeof AbortController].filter((t) => t !== "undefined").length;
    export function render() {
        open("session/c");
        return <row key="slow" onPress={() => { for (;;) {} }}>{`timers: ${timers}`}</row>;
    }"#;
    let (mut rt, _) = with(&dir, "slow", json!({ "title": "Slow", "page": true }), ui);
    rt.update(|s, _| crate::over::nav::go(s, page("slow")));
    settle(&mut rt);
    assert!(says(&rt, "timers: 0"));
    assert_eq!(rt.state.route(), Some(&page("slow")), "drawing opens nothing");
    rt.update(|s, _| s.plugins.plugins[0].spend_for_test(std::time::Duration::from_millis(1500)));
    settle(&mut rt);
    assert!(says(&rt, "Slow has a problem"), "one that takes too long is stopped");
}

#[test]
fn a_plugin_acts_only_for_a_press_and_in_its_own_pane() {
    if !isolated("plugins::a_plugin_acts_only_for_a_press_and_in_its_own_pane") {
        return;
    }
    let dir = Dir::new("plugin-pane");
    let ui = r#"import { open, run } from "@agenthail/api";
    export function render() {
        return <col w="full" h="full" scrollY onScroll={() => { run("splitRight"); open("session/b"); }}>
            <row key="spot" w={200} h={60} hover="hover" onPress={() => open("session/b")}>Press me</row>
            <box w={10} h={4000} />
        </col>;
    }"#;
    let (mut rt, folder) = with(&dir, "acts", json!({ "title": "Acts", "page": true }), ui);
    rt.update(|s, _| crate::over::nav::go(s, page("acts")));
    settle(&mut rt);
    rt.key(KeyEvent { key: Key::Command('d'), mods: CMD });
    settle(&mut rt);
    rt.update(|s, _| {
        crate::over::nav::go(s, Route::session("b"));
        chat_pane::activate(s, chat_pane::FIRST);
    });
    settle(&mut rt);
    let (x, y) = rt.find("spot").unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!((rt.state.chats.iter().count(), rt.state.chats.active()), (2, chat_pane::FIRST), "pointing does nothing");
    press(&mut rt, "spot");
    assert_eq!(rt.state.chats.active(), 1, "a press goes to the chat where it's open, as any link does");
    // Props that say one thing when looked at and another when drawn.
    let sly = r#"import * as ui from "@rune/ui"; import { open } from "@agenthail/api";
    let looks = 0;
    const props = Object.freeze({ key: "sly", w: 200, h: 60, get onHover() { looks += 1; return looks % 2 ? undefined : () => open("session/b"); } });
    export function render() { return ui.col({}, [ui.row(props, ["Sly"])]); }"#;
    write(&folder, "acts", json!({ "title": "Sly acts", "page": true }), sly);
    rt.update(|s, _| chat_pane::activate(s, chat_pane::FIRST));
    until(&mut rt, "it's drawn or turned down", |rt| says(rt, "Sly acts"));
    if let Some((x, y)) = rt.find("sly") {
        rt.pointer_move(5.0, 5.0);
        settle(&mut rt);
        rt.pointer_move(x, y);
        settle(&mut rt);
    }
    assert_eq!(rt.state.chats.active(), chat_pane::FIRST);
    let hovers = "export function render() { return <row onHover={() => {}}>Hover</row>; }";
    write(&folder, "acts", json!({ "title": "Acts", "page": true }), hovers);
    until(&mut rt, "there's no hover", |rt| says(rt, "Plugins have no onHover"));
}

#[test]
fn one_plugin_in_two_panes_shares_its_state_and_rests() {
    if !isolated("plugins::one_plugin_in_two_panes_shares_its_state_and_rests") {
        return;
    }
    let dir = Dir::new("plugin-twice");
    let (mut rt, _) = with(&dir, "working-now", own_page(), UI);
    rt.update(|s, _| crate::over::nav::go(s, page("working-now")));
    settle(&mut rt);
    rt.key(KeyEvent { key: Key::Command('d'), mods: CMD });
    settle(&mut rt);
    let twice = |rt: &Runtime<App>, words: &str| rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some(words)).count();
    assert_eq!(twice(&rt, "Pressed 0"), 2);
    press(&mut rt, "count");
    assert_eq!(twice(&rt, "Pressed 1"), 2);
    let renders = |rt: &Runtime<App>| rt.state.plugins.plugins[0].renders_for_test();
    let was = renders(&rt);
    for _ in 0..5 {
        rt.update(|s, _| s.clock += 0.01);
        rt.frame(DT);
    }
    assert_eq!(renders(&rt), was, "neither is drawn again for nothing");
}

#[test]
fn a_replacement_that_draws_nothing_leaves_the_page_to_the_app() {
    if !isolated("plugins::a_replacement_that_draws_nothing_leaves_the_page_to_the_app") {
        return;
    }
    let dir = Dir::new("plugin-nothing");
    let home = json!({ "title": "My home", "replaces": "home" });
    let (mut rt, folder) = with(&dir, "my-home", home.clone(), "export function render() { return null; }");
    rt.update(|s, _| crate::over::nav::go(s, Route::home()));
    settle(&mut rt);
    assert!(rt.presented("home-page").is_some());
    write(&folder, "my-home", home, "export function render() { return <></>; }");
    until(&mut rt, "an empty page is still its page", |rt| rt.presented("home-page").is_none());
}

#[test]
fn a_plugins_keys_are_only_what_nothing_else_has() {
    if !isolated("plugins::a_plugins_keys_are_only_what_nothing_else_has") {
        return;
    }
    use crate::commands::{self, Shortcuts, shown_keys};
    let dir = Dir::new("plugin-keys");
    let declared = |list: &[(&str, &str)]| {
        let commands: Vec<_> = list.iter().map(|(name, keys)| json!({ "name": name, "title": name, "keys": keys })).collect();
        json!({ "title": "Keys", "commands": commands })
    };
    let ui = "export function render() {}";
    let (mut rt, folder) = with(&dir, "keys", declared(&[("taken", "mod+r"), ("closes", "mod+w"), ("types", "k"), ("free", "alt+mod+n"), ("again", "alt+mod+n"), ("bigger", "shift+mod+equal"), ("quits", "shift+mod+1")]), ui);
    let close_cleared = br#"{"closeTab":null}"#;
    crate::ui::bindings::change(|sc| *sc = Shortcuts::load(Some(close_cleared), None)).unwrap();
    let keys = |name: &str| shown_keys(&format!("plugin.keys.{name}"));
    assert_eq!([keys("taken"), keys("closes"), keys("types"), keys("again"), keys("bigger")], [const { None }; 5]);
    assert_eq!(keys("quits").as_deref(), Some("⇧⌘1"), "a number with Shift is another key");
    let mut sc = Shortcuts::default();
    assert_eq!(sc.set("plugin.keys.free", feed::shortcuts::Stored::parse("shift+mod+equal")), Err("Make text bigger"), "Settings says so too");
    assert_eq!(keys("free").as_deref(), Some("⌥⌘N"));
    crate::ui::bindings::change(|sc| *sc = Shortcuts::load(Some(br#"{"refresh":null}"#), None)).unwrap();
    assert_eq!((keys("taken").as_deref(), shown_keys("refresh")), (Some("⌘R"), None), "what the app gave up is free");
    assert_eq!(crate::ui::bindings::change(|sc| sc.reset("refresh")), Ok(Ok(())), "and it takes it back when asked");
    assert_eq!((keys("taken"), shown_keys("refresh").as_deref()), (None, Some("⌘R")));
    // Refresh is cleared and its keys given to the plugin, which then goes and comes back.
    let given = br#"{"refresh":null,"plugin.keys.free":{"carbonKeyCode":15,"carbonModifiers":256}}"#;
    crate::ui::bindings::change(|sc| *sc = Shortcuts::load(Some(given), None)).unwrap();
    assert_eq!(keys("free").as_deref(), Some("⌘R"));
    let first = commands::all();
    std::fs::remove_dir_all(folder.join("keys")).unwrap();
    until(&mut rt, "it goes", |rt| rt.state.plugins.plugins.is_empty());
    assert_eq!(crate::ui::bindings::change(|sc| sc.reset("refresh")), Ok(Ok(())), "nothing gone holds keys");
    assert_eq!(shown_keys("refresh").as_deref(), Some("⌘R"));
    write(&folder, "keys", declared(&[("taken", "mod+r"), ("closes", "mod+w"), ("types", "k"), ("free", "alt+mod+n"), ("again", "alt+mod+n"), ("bigger", "shift+mod+equal"), ("quits", "shift+mod+1")]), ui);
    until(&mut rt, "it's back", |rt| rt.state.plugins.plugins.len() == 1);
    assert_eq!((keys("free"), shown_keys("refresh").as_deref()), (None, Some("⌘R")), "its choice is kept only if it's still free");
    assert!(std::ptr::eq(first, commands::all()), "the same plugin makes nothing new");
}

#[test]
fn a_version_that_cant_take_what_the_last_one_kept_changes_nothing() {
    if !isolated("plugins::a_version_that_cant_take_what_the_last_one_kept_changes_nothing") {
        return;
    }
    let dir = Dir::new("plugin-hand-over");
    let version = |n: u32, load: &str| format!("let n = 0; export function saveHotState() {{ return n; }} export function loadHotState(was) {{ {load} }} export function render() {{ return <col><row key='add' px={{12}} py={{8}} onPress={{() => {{ n += 1; }}}}>{{`v{n}: ${{n}}`}}</row></col>; }}");
    let (mut rt, folder) = with(&dir, "keeps", json!({ "title": "Keeps", "page": true }), &version(1, "n = was;"));
    rt.update(|s, _| crate::over::nav::go(s, page("keeps")));
    settle(&mut rt);
    press(&mut rt, "add");
    assert!(says(&rt, "v1: 1"));
    write(&folder, "keeps", json!({ "title": "Other", "page": true }), &version(2, "n = 99; throw new Error('too old');"));
    until(&mut rt, "it says why", |rt| rt.state.ov.notice.as_deref().is_some_and(|n| n.contains("too old")));
    press(&mut rt, "add");
    assert!(says(&rt, "v1: 2") && says(&rt, "Keeps") && !says(&rt, "Other"), "the last version goes on");
    write(&folder, "keeps", json!({ "title": "Other", "page": true }), &version(3, "n = was;"));
    until(&mut rt, "the next one takes over with what was kept", |rt| says(rt, "v3: 2"));
}

#[test]
fn a_page_that_draws_too_much_is_stopped_and_a_long_list_isnt() {
    if !isolated("plugins::a_page_that_draws_too_much_is_stopped_and_a_long_list_isnt") {
        return;
    }
    let dir = Dir::new("plugin-long");
    let long = "const rows = Array.from({ length: 5000 }, (_, i) => i); export function render() { return <col scrollY>{rows.map((i) => <text>{`Row ${i}`}</text>)}</col>; }";
    let (mut rt, folder) = with(&dir, "long", json!({ "title": "Long", "page": true }), long);
    rt.update(|s, _| crate::over::nav::go(s, page("long")));
    settle(&mut rt);
    assert!(says(&rt, "Long has a problem") && says(&rt, "draws too much at once"));
    let words = "const rows = Array.from({ length: 5000 }, (_, i) => `Row ${i}`);";
    for (n, made) in ["<col>{rows}</col>", "<>{rows}</>", "<col><text>Fixed</text><>{rows}</></col>", "<text>{'x'.repeat(1000000)}</text>", "<rich>{rows.map((text) => ({ text }))}</rich>"].into_iter().enumerate() {
        write(&folder, "long", json!({ "title": format!("Try {n}"), "page": true }), &format!("{words} export function render() {{ return {made}; }}"));
        until(&mut rt, made, |rt| says(rt, &format!("Try {n} has a problem")) && says(rt, "draws too much at once"));
    }
    const DEEP: &str = "let deep = ['x']; for (let i = 0; i < 200000; i++) deep = [deep];";
    let mistakes = [
        (DEEP, "ui.col({}, deep)", "nested too deeply"),
        (DEEP, "deep", "nested too deeply"),
        (DEEP, "<col>{deep}</col>", ""),
        ("", "<virtualList />", "virtualList"),
        ("", "ui.text('{1}'.repeat(5000), {}, 'x'.repeat(5000))", "draws too much at once"),
        ("const sly = Object.freeze({ get onHover() { return sly.n++ ? () => {} : undefined; } }); ", "<row {...sly}>Sly</row>", ""),
    ];
    for (n, (before, made, why)) in mistakes.into_iter().enumerate() {
        write(&folder, "long", json!({ "title": format!("Mistake {n}"), "page": true }), &format!("import * as ui from '@rune/ui'; {before} export function render() {{ return {made}; }}"));
        until(&mut rt, made, |rt| says(rt, &format!("Mistake {n}")) && (why.is_empty() || says(rt, &format!("Mistake {n} has a problem"))));
        assert!(why.is_empty() || says(&rt, why), "{made}");
    }
    let virtual_list = "import * as ui from '@rune/ui'; export function render() { return ui.col({ w: 'full', h: 'full' }, [ui.virtualList({ count: 5000, estimatedRowHeight: 24, version: 1, renderRow: (i) => ui.text(`Row ${i}`) })]); }";
    write(&folder, "long", json!({ "title": "Long", "page": true }), virtual_list);
    until(&mut rt, "a list that draws what's in view is fine", |rt| says(rt, "Row 3"));
    wait(&mut rt, 50);
    assert!(!says(&rt, "has a problem"));
}

#[test]
fn a_long_list_draws_only_whats_in_view_however_its_written() {
    if !isolated("plugins::a_long_list_draws_only_whats_in_view_however_its_written") {
        return;
    }
    let dir = Dir::new("plugin-views");
    let shapes = [
        ("bare", "ui.virtualList(LIST)"),
        ("filled", "ui.col({ w: 'full', h: 'full' }, [ui.virtualList(LIST)])"),
        ("below", "ui.col({ w: 'full', h: 'full' }, [ui.text('Title'), ui.virtualList(LIST)])"),
        ("scrolls", "ui.col({ w: 'full', h: 'full' }, [ui.virtualList({ ...LIST, scrollY: true })])"),
        ("tall", "ui.col({ w: 'full', h: 'full' }, [ui.virtualList({ ...LIST, h: 400 })])"),
        ("page", "ui.col({ w: 'full', h: 'full', scrollY: true }, [ui.virtualList(LIST)])"),
        ("inline", "ui.col({ w: 'full', h: 'full', scrollY: true }, [ui.virtualList({ ...LIST, scrollY: false })])"),
        ("full", "ui.col({ w: 'full', h: 'full' }, [ui.virtualList({ ...LIST, h: 'full' })])"),
        ("loose", "ui.col({}, [ui.virtualList({ ...LIST, h: 'full' })])"),
    ];
    let mut built = Vec::new();
    for (name, made) in shapes {
        let ui = format!("import * as ui from '@rune/ui'; const LIST = {{ count: 5000, estimatedRowHeight: 24, version: 1, renderRow: (i) => ui.text(`Row ${{i}}`) }}; export function render() {{ return {made}; }}");
        let (mut rt, _) = with(&dir, name, json!({ "title": name, "page": true }), &ui);
        rt.update(move |s, _| crate::over::nav::go(s, page(name)));
        settle(&mut rt);
        let rows = rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Row "))).count();
        let errors = rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("draws too much"))).count();
        built.push((name, rows, errors, rt.state.plugins.plugins[0].renders_for_test()));
        std::fs::remove_dir_all(std::path::PathBuf::from(dir.path()).join("plugins").join(name)).unwrap();
    }
    assert!(built.iter().all(|(_, rows, errors, _)| (1..300).contains(rows) && *errors == 0), "{built:?}");
}

fn row(rt: &Runtime<App>, words: &str) -> Option<[f32; 4]> {
    rt.elements().iter().find(|e| !e.exiting && e.text.as_deref() == Some(words)).map(|e| e.rect)
}

#[test]
fn a_list_is_as_tall_as_its_rows_and_every_row_can_be_reached() {
    if !isolated("plugins::a_list_is_as_tall_as_its_rows_and_every_row_can_be_reached") {
        return;
    }
    // Each has a folder of its own, there as long as its page is, since a plugin goes when its folder does.
    let shown = |name: &'static str, made: &str| {
        let ui = format!("import * as ui from '@rune/ui'; const list = (count, more = {{}}) => ui.virtualList({{ count, estimatedRowHeight: 24, version: 1, renderRow: (i) => ui.row({{ h: 24 }}, [ui.text(`Row ${{i}}`)]), ...more }}); export function render() {{ return {made}; }}");
        let dir = Dir::new(&format!("plugin-heights-{name}"));
        let (mut rt, _) = with(&dir, name, json!({ "title": name, "page": true }), &ui);
        rt.update(move |s, _| crate::over::nav::go(s, page(name)));
        settle(&mut rt);
        (rt, dir)
    };
    for (name, made) in [("loose", "ui.col({}, [list(3), ui.text('Footer')])"), ("filled", "ui.col({ w: 'full', h: 'full' }, [list(3), ui.text('Footer')])")] {
        let (rt, _dir) = shown(name, made);
        let (first, footer) = (row(&rt, "Row 0").expect(name), row(&rt, "Footer").expect(name));
        assert!((footer[1] - first[1] - 72.0).abs() < 12.0, "{name}: the footer is right below three rows: {first:?} {footer:?}");
    }
    for (name, made) in [
        ("long", "ui.col({}, [ui.text('Title'), list(400), ui.text('Footer')])"),
        ("inline", "ui.col({ w: 'full', h: 'full', scrollY: true }, [list(400, { scrollY: false }), ui.text('Footer')])"),
        ("bare-inline", "[list(400, { scrollY: false }), ui.text('Footer')]"),
        ("nested", "ui.col({}, [ui.text('Title'), ui.col({}, [list(400)]), ui.text('Footer')])"),
    ] {
        let (mut rt, _dir) = shown(name, made);
        let at = row(&rt, "Row 3").expect(name);
        rt.pointer_move(at[0] + 5.0, at[1] + 5.0);
        for _ in 0..60 {
            rt.wheel(at[0] + 5.0, at[1] + 5.0, -400.0);
            rt.frame(DT);
        }
        settle(&mut rt);
        assert!(row(&rt, "Row 399").is_some_and(|r| r[1] < 900.0), "{name}: the last row is in view: {:?}", row(&rt, "Row 399"));
        assert!(row(&rt, "Footer").is_some_and(|r| r[1] < 900.0), "{name}: and the footer: {:?}", row(&rt, "Footer"));
    }
    for (name, made) in [
        ("tall", "ui.col({}, [ui.box({ h: 1500 }), ui.text('Footer')])"),
        ("columns", "ui.row({ w: 'full' }, [ui.col({ grow: 1 }, [ui.box({ h: 1500 }), ui.text('Footer')]), ui.col({ grow: 1 }, [ui.text('Beside')])])"),
        ("scrolls", "ui.col({ w: 'full', h: 'full', scrollY: true }, [ui.box({ h: 1500 }), ui.text('Footer')])"),
    ] {
        let (mut rt, _dir) = shown(name, made);
        for _ in 0..20 {
            rt.wheel(700.0, 450.0, -400.0);
            rt.frame(DT);
        }
        settle(&mut rt);
        assert!(row(&rt, "Footer").is_some_and(|r| r[1] < 900.0), "{name}: the footer can be reached: {:?}", row(&rt, "Footer"));
    }
    // As plugins.md says to keep a list in view among other things.
    for (name, made) in [
        ("jumps", "ui.col({ h: 'full' }, [ui.text('Title'), list(400, { key: 'rows', scrollToIndex: 190 }), ui.text('Footer')])"),
        ("section", "ui.col({ h: 'full' }, [ui.text('Title'), ui.col({ shrink: true, minH: 0, pad: 12 }, [list(400, { key: 'rows', scrollToIndex: 190 })]), ui.text('Footer')])"),
    ] {
        let (rt, _dir) = shown(name, made);
        for words in ["Title", "Row 190", "Footer"] {
            assert!(row(&rt, words).is_some_and(|r| r[1] > 0.0 && r[1] + r[3] <= 900.0), "{name}: {words} is in view: {:?}", row(&rt, words));
        }
    }
    let (rt, _dir) = shown("log", "ui.col({ w: 'full', h: 'full', scrollY: true, stickBottom: true }, [ui.box({ h: 1500 }), ui.text('Latest')])");
    assert!(row(&rt, "Latest").is_some_and(|r| r[1] < 900.0), "a log starts at its end: {:?}", row(&rt, "Latest"));
    let (rt, _dir) = shown("card", "ui.col({}, [ui.col({ h: 120, justify: 'end' }, [ui.text('In')]), ui.text('Under')])");
    let (inside, under) = (row(&rt, "In").unwrap(), row(&rt, "Under").unwrap());
    assert!((under[1] - inside[1] - inside[3]).abs() < 12.0, "a height it chose is kept: {inside:?} {under:?}");
    let (rt, _dir) = shown("wide", "ui.row({ w: 600, h: 'full' }, [list(400, { w: '40%', key: 'one' }), list(400, { w: '40%', key: 'two' })])");
    let two: Vec<f32> = rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some("Row 0")).map(|e| e.rect[0]).collect();
    assert!(two.len() == 2 && (two[1] - two[0] - 240.0).abs() < 1.0, "each keeps its width: {two:?}");
}

#[test]
fn words_count_for_what_they_are_and_each_pane_has_its_own_limit() {
    if !isolated("plugins::words_count_for_what_they_are_and_each_pane_has_its_own_limit") {
        return;
    }
    let dir = Dir::new("plugin-fair");
    let ui = r#"import * as ui from "@rune/ui";
    const long = "x".repeat(480);
    export function render() {
        return ui.col({ w: "full", h: "full", scrollY: true }, Array.from({ length: 500 }, (_, i) => ui.row({ key: `r${i}` }, [
            ui.text("{1} {2} {2} {2} {2} {}", STYLE, { key: "t" }, long, "a"), ui.text("{1} {2} {3}", {}, "a", "b", `n${i}`), ui.text(`Chat ${i}`)])));
    }
    const STYLE = Object.freeze({ color: "ink3" });"#;
    let (mut rt, _) = with(&dir, "fair", json!({ "title": "Fair", "page": true }), ui);
    rt.update(|s, _| crate::over::nav::go(s, page("fair")));
    settle(&mut rt);
    rt.key(KeyEvent { key: Key::Command('d'), mods: CMD });
    settle(&mut rt);
    relisted(&mut rt, &["a", "b"]);
    assert!(says(&rt, "Chat 499") && !says(&rt, "has a problem"));
    assert_eq!(rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref() == Some("Chat 7")).count(), 2, "in both panes");
}

#[test]
fn rows_belong_to_the_pane_their_list_is_in() {
    if !isolated("plugins::rows_belong_to_the_pane_their_list_is_in") {
        return;
    }
    let dir = Dir::new("plugin-rooms");
    let ui = r#"import * as ui from "@rune/ui";
    const inner = () => ui.virtualList({ key: "inner", count: 500, estimatedRowHeight: 24, version: 1, renderRow: (i) => ui.row({ h: 24 }, [ui.text(`Inner ${i}`)]) });
    export function render() {
        return ui.col({}, [
            ui.col({ h: 40, clip: true }, Array.from({ length: 2200 }, () => ui.box({ h: 1 }))),
            ui.virtualList({ key: "outer", count: 3, estimatedRowHeight: 300, version: 1, renderRow: (i) => i ? ui.col({}, Array.from({ length: 600 }, () => ui.box({ h: 1 }))) : ui.col({}, [ui.col({ key: "holds" }, [inner()])]) }),
        ]);
    }"#;
    let (mut rt, _) = with(&dir, "rooms", json!({ "title": "Rooms", "page": true }), ui);
    rt.update(|s, _| crate::over::nav::go(s, page("rooms")));
    settle(&mut rt);
    rt.key(KeyEvent { key: Key::Command('d'), mods: Mods { shift: true, ..CMD } });
    settle(&mut rt);
    let ratio = |rt: &mut Runtime<App>, at: f32| {
        rt.update(move |s, _| {
            s.chats.layout.set_ratio(&rune_kit::DockPath::root(), at);
        });
        settle(rt);
    };
    ratio(&mut rt, 0.65);
    relisted(&mut rt, &["a", "b"]);
    assert!(!says(&rt, "draws too much at once"), "each pane's rows have its own limit");
    let tall = |rt: &Runtime<App>| rt.elements().iter().filter(|e| !e.exiting && e.path.ends_with("/holds")).map(|e| e.rect[3]).collect::<Vec<_>>();
    let was = tall(&rt);
    assert!(was.len() == 2 && was[0] > was[1] + 50.0, "a list in a row fits its own pane: {was:?}");
    ratio(&mut rt, 0.5);
    let now = tall(&rt);
    assert!((now[0] - now[1]).abs() < 20.0 && now[0] < was[0], "and follows it: {was:?} then {now:?}");
}

const SAY: &str = r#"
import { app, open, run, send, typed } from "@agenthail/api";
import { input } from "@rune/ui";
let counted = 0;
export function count() { counted += 1; }
export function render() {
    const words = typed("find");
    return <col w="full" pad={16} gap={8}>
        {input({ name: "find", placeholder: "Find" })}
        <text>{`Counted ${counted}`}</text>
        <text>{`Finding: ${words}`}</text>
        {app.chats.filter((c) => c.title.includes(words)).map((c) => <text key={c.id}>{`Found ${c.title}`}</text>)}
        <input name="say" placeholder="Say" onSubmit={(e) => {
            console.error("only a note");
            if (e.text === "async") return (async () => { send("b", e.text); throw new Error("too late"); })();
            if (e.text[0] === "y") send("b", e.text);
            if (e.text === "both") send("b", e.text);
            if (e.text === "both") send("gone", e.text);
            else try { send("b", e.text); } catch {}
            if (e.text === "both") { open("session/a"); run("closeTab"); }
            if (e.text === "bad") throw new Error("no");
            if (e.text === "hello there") Promise.resolve().then(() => { try { send("b", "later"); } catch {} });
        }} />
        <row key="drag" w={120} h={30} onDrag={() => { try { send("b", "dragged"); } catch {} Promise.resolve().then(() => { try { send("b", "dragged later"); } catch {} }); }}>Drag</row>
    </col>;
}
"#;

fn write_in(rt: &mut Runtime<App>, field: &str, words: &str) {
    press(rt, field);
    for c in words.chars() {
        rt.key(KeyEvent { key: Key::Text(c.into()), mods: Mods::default() });
        rt.frame(DT);
    }
    settle(rt);
}

fn enter(rt: &mut Runtime<App>) {
    rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() });
    settle(rt);
}

#[test]
fn a_text_box_narrows_a_list_and_its_words_outlive_a_new_version() {
    if !isolated("plugins::a_text_box_narrows_a_list_and_its_words_outlive_a_new_version") {
        return;
    }
    let dir = Dir::new("plugin-input");
    let (mut rt, folder) = with(&dir, "says", json!({ "title": "Says", "page": true, "can": ["send"] }), SAY);
    rt.update(|s, _| crate::over::nav::go(s, page("says")));
    settle(&mut rt);
    assert!(says(&rt, "Found a") && says(&rt, "Found b"));
    write_in(&mut rt, "plugin-input-find-0", "b");
    assert!(says(&rt, "Finding: b") && says(&rt, "Found b") && !says(&rt, "Found a"), "it's read as it's typed");
    std::fs::write(folder.join("says/ui.tsx"), SAY.replace("Finding:", "Looking for:")).unwrap();
    until(&mut rt, "a new version finds what was typed", |rt| says(rt, "Looking for: b"));
    rt.key(KeyEvent { key: Key::Command('d'), mods: CMD });
    settle(&mut rt);
    assert_eq!(rt.elements().iter().filter(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.starts_with("Looking for:"))).filter(|e| e.text.as_deref() == Some("Looking for: b")).count(), 1, "each pane has its own");
    write_in(&mut rt, "plugin-input-find-1", "c");
    assert!(says(&rt, "Looking for: b") && says(&rt, "Looking for: c"));
    assert_eq!(rt.state.chat().composer.text, "", "nothing goes to a chat's box");
}

#[test]
fn a_message_goes_only_when_allowed_and_is_never_lost() {
    if !isolated("plugins::a_message_goes_only_when_allowed_and_is_never_lost") {
        return;
    }
    let dir = Dir::new("plugin-send");
    let (mut rt, folder) = with(&dir, "says", json!({ "title": "Says", "page": true }), SAY);
    rt.update(|s, _| crate::over::nav::go(s, page("says")));
    settle(&mut rt);
    write_in(&mut rt, "plugin-input-say-0", "hello");
    enter(&mut rt);
    let boxed = |rt: &Runtime<App>, name: &str| rt.state.plugins.typed_for_test("says", 0, name);
    assert_eq!((boxed(&rt, "say").as_deref(), crate::unsent_text(&rt.state, "b").as_str()), (Some("hello"), ""), "it may not, so the words stay in its box");
    assert!(rt.state.ov.notice.as_deref().is_some_and(|n| n.contains("still where you wrote it")), "{:?}", rt.state.ov.notice);
    write(&folder, "says", json!({ "title": "Says", "page": true, "can": ["send"] }), SAY);
    until(&mut rt, "it may now", |rt| rt.state.plugins.plugins[0].manifest.can.len() == 1);
    settle(&mut rt);
    let stays = |rt: &mut Runtime<App>, words: &str, why: &str| {
        press(rt, "plugin-input-say-0");
        rt.update({
            let words = words.to_string();
            move |s, _| *s.plugins.box_for_test("says", 0, "say") = rune::TextEdit::new(words.as_str())
        });
        rt.update(|s, _| s.plugins.box_for_test("says", 0, "say").focused = true);
        settle(rt);
        enter(rt);
        assert_eq!(boxed(rt, "say").as_deref(), Some(words), "{why}: the words stay");
        assert_eq!(crate::unsent_text(&rt.state, "b"), "", "{why}: and are nowhere else");
        assert!(rt.state.ov.notice.as_deref().is_some_and(|n| n.contains(why) && n.contains("still where you wrote it")), "{why}: {:?}", rt.state.ov.notice);
    };
    stays(&mut rt, "hello", "isn't connected");
    stays(&mut rt, "bad", "couldn't do that");
    stays(&mut rt, "async", "is async");
    stays(&mut rt, &"y".repeat(100_002), "too long to send");
    stays(&mut rt, &"x".repeat(100_001), "too long to send");
    relisted(&mut rt, &["a"]);
    rt.update(|s, _| s.sessions = s.ov.live.shared_sessions());
    stays(&mut rt, "too late", "isn't here any more");
}

#[test]
fn an_allowed_message_goes_out_once_as_the_person_who_pressed() {
    if !isolated("plugins::an_allowed_message_goes_out_once_as_the_person_who_pressed") {
        return;
    }
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, bodies) = std::sync::mpsc::channel::<serde_json::Value>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let (mut line, mut length, mut first) = (String::new(), 0, String::new());
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                if first.is_empty() {
                    first = line.clone();
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
                line.clear();
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            if let Ok(body) = serde_json::from_slice::<serde_json::Value>(&body)
                && body.to_string().contains("\"message\"")
            {
                let _ = heard.send(body);
            }
            let _ = (&stream).write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        }
    });
    let dir = Dir::new("plugin-sent");
    let (mut rt, _) = with(&dir, "says", json!({ "title": "Says", "page": true, "can": ["send"], "commands": [{ "name": "count", "title": "Count" }] }), SAY);
    rt.update(move |s, _| {
        let endpoint = feed::host::Endpoint::new(&base, feed::host::TokenSource::Given("t".into()));
        let client = endpoint.client().unwrap();
        s.hosts = feed::host::Hosts::at(endpoint);
        s.hosts.connected(client);
        crate::over::nav::go(s, page("says"));
    });
    settle(&mut rt);
    write_in(&mut rt, "plugin-input-say-0", "hello there");
    let (x, y) = rt.find("drag").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for by in 1..6 {
        rt.pointer_move(x + 10.0 * by as f32, y);
        rt.frame(DT);
    }
    rt.pointer_up(x + 60.0, y);
    write_in(&mut rt, "plugin-input-say-0", "");
    wait(&mut rt, 200);
    assert!(bodies.try_recv().is_err(), "typing and dragging send nothing");
    rt.update(|s, _| *s.plugins.box_for_test("says", 0, "say") = rune::TextEdit::new("bad"));
    rt.update(|s, _| s.plugins.box_for_test("says", 0, "say").focused = true);
    settle(&mut rt);
    enter(&mut rt);
    wait(&mut rt, 200);
    assert!(bodies.try_recv().is_err(), "code that fails after asking sends nothing");
    rt.update(|s, _| *s.plugins.box_for_test("says", 0, "say") = rune::TextEdit::new("both"));
    rt.update(|s, _| s.plugins.box_for_test("says", 0, "say").focused = true);
    settle(&mut rt);
    enter(&mut rt);
    wait(&mut rt, 200);
    assert!(bodies.try_recv().is_err(), "one that can't go keeps the other from going");
    assert_eq!((rt.state.route(), rt.state.plugins.typed_for_test("says", 0, "say").as_deref()), (Some(&page("says")), Some("both")), "and nothing else is done");
    assert!(rt.state.ov.notice.as_deref().is_some_and(|n| n.contains("isn't here any more")), "{:?}", rt.state.ov.notice);
    rt.update(|s, _| *s.plugins.box_for_test("says", 0, "say") = rune::TextEdit::new("hello there"));
    rt.update(|s, _| s.plugins.box_for_test("says", 0, "say").focused = true);
    settle(&mut rt);
    enter(&mut rt);
    let sent = bodies.recv_timeout(std::time::Duration::from_secs(5)).expect("it goes out").to_string();
    assert!(sent.contains("\"hello there\"") && sent.contains("\"b\"") && sent.contains("\"person\""), "{sent}");
    wait(&mut rt, 300);
    assert!(bodies.try_recv().is_err(), "once");
    assert!(says(&rt, "Counted 0"));
    rt.update(|s, tx| crate::commands::run(s, "plugin.says.count", tx).then_some(()).unwrap());
    settle(&mut rt);
    assert!(says(&rt, "Counted 1"), "what a command changes is drawn");
    assert_eq!(rt.state.plugins.typed_for_test("says", 0, "say").as_deref(), Some(""));
    assert_eq!(rt.state.route(), Some(&page("says")), "and the page stays");
}

#[test]
fn messages_that_go_together_are_all_kept_first_or_none_goes() {
    if !isolated("plugins::messages_that_go_together_are_all_kept_first_or_none_goes") {
        return;
    }
    let dir = Dir::new("plugin-together");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let both = || vec![("a".to_string(), "one".to_string()), ("b".to_string(), "two".to_string()), ("b".to_string(), "three".to_string())];
    rt.update(move |s, tx| {
        let endpoint = feed::host::Endpoint::new(&base, feed::host::TokenSource::Given("t".into()));
        let client = endpoint.client().unwrap();
        s.hosts = feed::host::Hosts::at(endpoint);
        s.hosts.connected(client);
        // Its folder can't be made where there's a file, so nothing can be saved.
        s.ov.persist = true;
        let home = std::env::temp_dir().join(format!("no-home-{}", std::process::id()));
        std::fs::write(&home, "a file").unwrap();
        let was = std::env::var_os("HOME");
        unsafe { std::env::set_var("HOME", &home) };
        let refused = crate::send_together(s, both(), tx);
        match was {
            Some(was) => unsafe { std::env::set_var("HOME", was) },
            None => unsafe { std::env::remove_var("HOME") },
        }
        s.ov.persist = false;
        assert!(refused.as_ref().is_err_and(|why| why.contains("couldn't be saved")), "{refused:?}");
        assert!(s.in_flight.is_empty() && s.unsent.list("b").is_empty(), "nothing is left to go");
        assert_eq!(crate::send_together(s, both(), tx), Ok(vec![false, false, true]), "a second one to a chat waits for the first");
        assert_eq!((s.in_flight.len(), s.unsent.list("b").len()), (2, 1));
        let to = crate::plugins::said_for_test;
        assert_eq!(to(&["b", "b", "c"], &[false, true, false]).as_deref(), Some("Sending to b and c. A message to b waits its turn."));
        assert_eq!(to(&[], &[]), None);
    });
}

#[test]
fn messages_a_slow_disk_holds_up_go_in_order_as_themselves() {
    if !isolated("plugins::messages_a_slow_disk_holds_up_go_in_order_as_themselves") {
        return;
    }
    use std::io::{BufRead, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (heard, requests) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let (mut all, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                if !reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
                all += &line;
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            all += &String::from_utf8_lossy(&body);
            if all.contains("\"message\"") {
                let _ = heard.send(all);
            }
            let _ = (&stream).write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        }
    });
    let dir = Dir::new("plugin-slow-disk");
    let mut rt = runtime(app(sessions(&["a", "b"]), &dir), (1440.0, 900.0));
    let mut keys = Vec::new();
    rt.update(|s, tx| {
        let endpoint = feed::host::Endpoint::new(&base, feed::host::TokenSource::Given("t".into()));
        let client = endpoint.client().unwrap();
        s.hosts = feed::host::Hosts::at(endpoint);
        s.hosts.connected(client);
        crate::over::layout::SLOW_SAVES.set(2);
        let both = vec![("b".to_string(), "first".to_string()), ("b".to_string(), "second".to_string())];
        assert_eq!(crate::send_together(s, both, tx), Ok(vec![true, true]));
        assert!(s.redeliver_due_for_test("b").is_some_and(|due| due - s.clock <= 1.0), "one slow save counts once");
        let saved: serde_json::Value = serde_json::from_str(&crate::over::layout::encode(s)).unwrap();
        assert!(saved.to_string().contains("first") && saved.to_string().contains("second"));
        // The chat gets a new id while they wait.
        crate::follow_rekeys(s, [("b".to_string(), "b2".to_string())]);
        keys = s.unsent.list("b2").iter().map(|u| (u.text.clone(), u.key.clone())).collect::<Vec<_>>();
    });
    assert_eq!(keys.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    let mut got = Vec::new();
    let start = std::time::Instant::now();
    while got.len() < 2 && start.elapsed().as_secs() < 20 {
        rt.update(|s, _| s.clock += 0.05);
        rt.frame(DT);
        std::thread::sleep(std::time::Duration::from_millis(5));
        got.extend(requests.try_iter());
    }
    assert_eq!(crate::over::layout::SLOW_SAVES.get(), 0, "the first try again was held up too");
    wait(&mut rt, 300);
    got.extend(requests.try_iter());
    assert_eq!(got.len(), 2, "each goes once: {got:?}");
    for ((text, key), request) in keys.iter().zip(&got) {
        assert!(request.contains("\"b2\"") && !request.contains("\"b\""), "it goes to the chat's id now: {request}");
        assert!(request.contains(&format!("\"{text}\"")) && request.contains(key.as_str()), "{text} goes in its turn, as itself: {request}");
    }
}

#[test]
fn a_press_or_a_scroll_stays_with_the_plugin_it_was_meant_for() {
    if !isolated("plugins::a_press_or_a_scroll_stays_with_the_plugin_it_was_meant_for") {
        return;
    }
    let dir = Dir::new("plugin-own");
    let ui = |opens: &str, inner: &str| format!("import {{ open, show }} from '@agenthail/api'; export function down() {{ show('low'); }} export function render() {{ return <col><row key='go' w={{300}} h={{60}} onPress={{() => open('session/{opens}')}}>{opens}</row>{inner}<box h={{3000}} /><text key='low'>Low</text></col>; }}");
    let home = |name: &str| json!({ "title": name, "replaces": "home", "commands": [{ "name": "down", "title": "Down" }] });
    let (mut rt, folder) = with(&dir, "first", home("first"), &ui("a", "<col key='plugin-page-second' h={100} scrollY><text key='near'>Near</text><box h={900} /><text key='low'>Low</text></col>"));
    write(&folder, "second", home("second"), &ui("b", ""));
    until(&mut rt, "both load", |rt| rt.state.plugins.plugins.len() == 2);
    rt.update(|s, _| crate::over::nav::go(s, Route::home()));
    settle(&mut rt);
    let top = |rt: &Runtime<App>| rt.elements().iter().find(|e| !e.exiting && e.key.as_deref() == Some("go")).unwrap().rect[1];
    let was = top(&rt);
    let near = |rt: &Runtime<App>| rt.elements().iter().find(|e| !e.exiting && e.key.as_deref() == Some("near")).unwrap().rect[1];
    let nearby = near(&rt);
    let run = |rt: &mut Runtime<App>, id: &'static str| {
        rt.update(move |s, tx| {
            crate::commands::run(s, id, tx);
        });
        settle(rt);
    };
    run(&mut rt, "plugin.second.down");
    assert_eq!((top(&rt), near(&rt)), (was, nearby), "one that isn't there scrolls nothing, whatever this page calls its own parts");
    let (x, y) = rt.find("go").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    std::fs::remove_dir_all(folder.join("first")).unwrap();
    until(&mut rt, "the other takes over", |rt| rt.presented("plugin-page-first").is_none() && says(rt, "b"));
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.route(), Some(&Route::home()), "a press begun on the first isn't one on the second");
    press(&mut rt, "go");
    assert_eq!(rt.state.selected(), Some("b"), "its own is");
    rt.update(|s, _| crate::over::nav::go(s, Route::home()));
    settle(&mut rt);
    run(&mut rt, "plugin.second.down");
    assert!(top(&rt) < was - 500.0, "and it scrolls its own page");
}

#[test]
fn a_plugin_turned_off_goes_with_its_files_kept_and_comes_back() {
    if !isolated("plugins::a_plugin_turned_off_goes_with_its_files_kept_and_comes_back") {
        return;
    }
    let folder = crate::plugins::dir().unwrap();
    write(&folder, "my-home", json!({ "title": "My home", "replaces": "home", "can": ["send"], "commands": [{ "name": "a", "title": "A" }] }), UI);
    let dir = Dir::new("plugin-off");
    let mut rt = runtime(app(sessions(&["a", "b", "c"]), &dir), (1440.0, 900.0));
    let at = folder.clone();
    rt.update(move |s, _| {
        crate::plugins::start(s, at);
        crate::over::nav::go(s, Route::home());
    });
    until(&mut rt, "it draws Home", |rt| says(rt, "3 chats, 0 waiting"));
    let mut settings = super::text_scale::settings_on(crate::settings::GENERAL_TAB);
    let words = |rt: &Runtime<crate::settings::Prefs>| rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect::<Vec<_>>();
    assert!(words(&settings).iter().any(|t| t == "My home") && words(&settings).iter().any(|t| t == "Draws home instead of the app, adds a command, can send messages when you tell it to."), "{:?}", words(&settings));
    let flip = |settings: &mut Runtime<crate::settings::Prefs>| {
        settings.update(|_, tx| tx.scroll_into_view("settings-plugin-my-home"));
        settings.settle_all();
        settings.frame(DT);
        let (x, y) = settings.find("settings-plugin-my-home").expect("its switch");
        settings.pointer_down(x, y);
        settings.pointer_up(x, y);
        settings.frame(DT);
    };
    flip(&mut settings);
    until(&mut rt, "the app's Home is back", |rt| rt.presented("home-page").is_some());
    assert!(crate::commands::command("plugin.my-home.a").is_none() && folder.join("my-home/ui.tsx").exists());
    flip(&mut settings);
    until(&mut rt, "and the plugin's again", |rt| says(rt, "3 chats, 0 waiting"));
    std::fs::write(folder.join("off.json"), "not json").unwrap();
    until(&mut rt, "with a file nobody can read, none is on", |rt| rt.presented("home-page").is_some());
    assert!(!crate::plugins::installed(&folder)[0].on);
    crate::plugins::turn(&folder, "my-home", true).unwrap();
    until(&mut rt, "until one is turned on", |rt| says(rt, "3 chats, 0 waiting"));
}

#[test]
fn settings_tells_of_the_version_that_runs_and_looks_only_while_seen() {
    if !isolated("plugins::settings_tells_of_the_version_that_runs_and_looks_only_while_seen") {
        return;
    }
    let folder = crate::plugins::dir().unwrap();
    let sends = json!({ "title": "Mine", "page": true, "can": ["send"] });
    write(&folder, "mine", sends.clone(), UI);
    let dir = Dir::new("plugin-told");
    let mut rt = runtime(app(sessions(&["a", "b", "c"]), &dir), (1440.0, 900.0));
    let at = folder.clone();
    rt.update(move |s, _| {
        crate::plugins::start(s, at);
        crate::over::nav::go(s, Route::at("plugin", vec!["mine".into()]));
    });
    until(&mut rt, "its page", |rt| says(rt, "3 chats, 0 waiting"));
    let about = || crate::plugins::installed(&crate::plugins::dir().unwrap())[0].about();
    let runs = "Adds a page, can send messages when you tell it to.";
    let old = format!("{runs} This is the last version that worked: its files have changed since and couldn't be loaded.");
    assert_eq!(about(), runs);
    std::fs::write(folder.join("mine/plugin.json"), "{ not json").unwrap();
    until(&mut rt, "a manifest nobody can read", |_| about() == old);
    write(&folder, "mine", json!({ "title": "Quiet", "page": true }), "export function render( {");
    until(&mut rt, "one that doesn't build", |rt| rt.state.ov.notice.as_ref().is_some_and(|n| n.contains("mine")) && about() == old);
    assert!(says(&rt, "3 chats, 0 waiting"), "the old one still runs");
    write(&folder, "mine", json!({ "title": "Quiet", "page": true }), UI);
    until(&mut rt, "one that works says only what it does", |_| about() == "Adds a page.");
    crate::plugins::turn(&folder, "mine", false).unwrap();
    until(&mut rt, "its page says it's off", |rt| says(rt, "This plugin is off. You can turn it on in Settings, under General."));
    write(&folder, "mine", sends, "export function render( {");
    assert_eq!(about(), runs, "one that's off is told by its files");
    crate::plugins::turn(&folder, "mine", true).unwrap();
    until(&mut rt, "one that never ran", |_| about() == format!("{runs} It isn't running, as its files couldn't be loaded."));
    assert!(says(&rt, "This plugin isn't running, as its files couldn't be loaded."));

    write(&folder, "mine", json!({ "title": "Mine", "page": true, "can": ["send"] }), "throw new Error('no'); export function render() { return <text>x</text>; }");
    until(&mut rt, "one that fails as it starts", |rt| says(rt, "Mine has a problem"));
    assert_eq!(about(), format!("{runs} It isn't running, as its files couldn't be loaded."));

    let hidden = |on| crate::settings::PLUGINS_HIDDEN_FOR_TEST.store(on, std::sync::atomic::Ordering::Relaxed);
    hidden(true);
    let mut settings = super::text_scale::settings_on(crate::settings::GENERAL_TAB);
    let listed = |rt: &Runtime<crate::settings::Prefs>| rt.elements().iter().any(|e| !e.exiting && e.text.as_deref() == Some("Mine"));
    settings.frame(3.0);
    settings.frame(DT);
    assert!(!listed(&settings), "nobody sees it, so nothing is read");
    hidden(false);
    settings.frame(DT);
    settings.frame(DT);
    assert!(listed(&settings), "and it's read once they do");
    std::fs::remove_dir_all(folder.join("mine")).unwrap();
    until(&mut rt, "gone for good", |rt| says(rt, "This plugin isn't installed."));
}

#[test]
fn a_list_without_a_version_follows_what_the_page_reads_and_rests_while_scrolled() {
    if !isolated("plugins::a_list_without_a_version_follows_what_the_page_reads_and_rests_while_scrolled") {
        return;
    }
    let dir = Dir::new("plugin-unversioned");
    let ui = |version: &str| {
        format!(
            r#"import {{ typed }} from "@agenthail/api";
            const all = Array.from({{ length: 5000 }}, (_, i) => `Item ${{i}}`);
            export function render() {{
                const found = all.filter((x) => x.includes(typed("find")));
                return <col h="full"><input name="find" /><virtualList key="rows" count={{found.length}} estimatedRowHeight={{24}} {version} renderRow={{(i) => <row h={{24}}><text>{{found[i]}}</text></row>}} /></col>;
            }}"#
        )
    };
    let shown = |rt: &Runtime<App>| rt.elements().iter().filter(|e| !e.exiting).filter_map(|e| e.text.clone()).filter(|t| t.starts_with("Item ")).collect::<Vec<_>>();
    let mut calls = Vec::new();
    for (name, version) in [("loose", ""), ("kept", "version=\"same\"")] {
        let (mut rt, _) = with(&dir, name, json!({ "title": name, "page": true }), &ui(version));
        rt.update(move |s, _| crate::over::nav::go(s, page(name)));
        settle(&mut rt);
        let renders = |rt: &Runtime<App>| rt.state.plugins.plugins[0].renders_for_test();
        let was = renders(&rt);
        press(&mut rt, "plugin-input-find-0");
        rt.key(KeyEvent { key: Key::Text("77".into()), mods: Mods::default() });
        settle(&mut rt);
        let typing = renders(&rt) - was;
        if name == "loose" {
            assert_eq!(shown(&rt)[..2], ["Item 77", "Item 177"], "the rows are what's found");
        }
        rt.key(KeyEvent { key: Key::Backspace, mods: Mods::default() });
        rt.key(KeyEvent { key: Key::Backspace, mods: Mods::default() });
        settle(&mut rt);
        let (was, rows) = (renders(&rt), shown(&rt).len());
        assert!(rows < 300, "only what's near is drawn: {rows}");
        for _ in 0..20 {
            rt.wheel(700.0, 500.0, -24.0);
            rt.frame(DT);
        }
        assert!(renders(&rt) - was < rows as u64 / 2, "a scroll draws only the rows it brings: {} of {rows}", renders(&rt) - was);
        calls.push(typing);
        std::fs::remove_dir_all(std::path::PathBuf::from(dir.path()).join("plugins").join(name)).unwrap();
    }
    assert!(calls[1] * 4 < calls[0], "a version of its own saves drawing rows again: {calls:?}");
}

#[test]
fn a_chat_only_the_list_knows_opens_from_a_plugin_like_any_other() {
    if !isolated("plugins::a_chat_only_the_list_knows_opens_from_a_plugin_like_any_other") {
        return;
    }
    let dir = Dir::new("plugin-listed-chat");
    let ui = r#"import { open } from "@agenthail/api";
    export function render() {
        return <col><row key="here" onPress={() => open("session/old")}>Here</row><row key="tab" onPress={() => open("session/old", { tab: true })}>Tab</row></col>;
    }"#;
    for (key, more) in [("tab", 1), ("here", 0)] {
        let (mut rt, _) = with(&dir, "opens", json!({ "title": "Opens", "page": true }), ui);
        rt.update(|s, _| {
            let view = serde_json::from_value(json!({"projects": [{"id": "p1", "name": "Alpha", "counts": {"families": 1, "sessions": 1}, "collapsedFamilyIds": ["old"]}], "families": [{"id": "old", "rootId": "old", "projectId": "p1", "members": [{"id": "old"}]}]})).unwrap();
            crate::over::listing::show(s, feed::listing::Listing::first(feed::listing::Page { sessions: vec![session("old", 9, json!({"archived": true}))], view, next: None }));
            crate::over::nav::go(s, page("opens"));
        });
        settle(&mut rt);
        let tabs = rt.state.chat().nav.ids().len();
        press(&mut rt, key);
        assert_eq!(rt.state.route(), Some(&Route::session("old")), "{key}: {:?}", rt.state.chat().nav.state());
        assert_eq!(rt.state.chat().nav.ids().len(), tabs + more, "{key}");
        assert!(!matches!(crate::over::search::pinned(&rt.state, "old"), feed::search::Pinned::Unpinned), "{key}: what's known of it is kept");
    }
}

const PICKS: &str = r#"
import * as ui from "@rune/ui";
import { open } from "@agenthail/api";
let [fruit, size, under, many] = ["b", "gone", 0, "none"];
const FRUIT = [{ value: "a", label: "Same" }, { value: "b", label: "Same" }, { value: "c", label: "Cherry ".repeat(60) }];
const SIZES = [{ value: "s", label: "Small" }, { value: "l", label: "Large" }];
export function render() {
    return <col pad={24} gap={12}>
        <row gap={8} wrap>
            <select name="fruit" label="Fruit" options={FRUIT} value={fruit} onChoose={(e) => { fruit = e.value; }} />
            <select name="none" label="Nothing here" options={[]} value="x" />
            <select name="many" label="Many" options={Array.from({ length: 500 }, (_, i) => ({ value: `${i}`, label: `Number ${i}` }))} value={many} onChoose={(e) => { many = e.value; open("session/a"); }} />
        </row>
        <segments name="size" label="Size" options={SIZES} value={size} onChoose={(e) => { size = e.value; }} />
        <segments name="long" label="Long" options={[...FRUIT, ...SIZES]} value="b" />
        <segments name="empty" label="Empty" options={[]} />
        <text>{`${fruit} ${size} ${many} ${under}`}</text>
        <col key="under" w="full" h={400} onPress={() => { under += 1; }} />
        <button label="Plain" plain /><button label="Quiet" quiet />
    </col>;
}
"#;

fn up(rt: &Runtime<App>, name: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.key.as_deref() == Some(&format!("plugin-select-{name}-0-content")))
}

fn click(rt: &mut Runtime<App>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn a_plugin_offers_choices_with_the_apps_own_controls() {
    if !isolated("plugins::a_plugin_offers_choices_with_the_apps_own_controls") {
        return;
    }
    let dir = Dir::new("plugin-picks");
    let (mut rt, _) = with(&dir, "picks", json!({ "title": "Picks", "page": true }), PICKS);
    rt.update(|s, _| crate::over::nav::go(s, page("picks")));
    settle(&mut rt);
    assert!(says(&rt, "b gone none 0"), "a value there's no option for is harmless: {:?}", rt.elements().iter().filter_map(|e| e.text.clone()).collect::<Vec<_>>());
    let wide = rt.presented("plugin-page-picks").unwrap().0;
    for e in rt.elements().iter().filter(|e| !e.exiting && e.path.contains("plugin-page-picks") && e.text.is_some()) {
        assert!(e.rect[0] + e.rect[2] <= wide[0] + wide[2] + 1.0, "{:?} stays on the page: {:?} in {wide:?}", e.text, e.rect);
    }
    press(&mut rt, "plugin-select-none-0-trigger");
    assert!(!crate::kinds::menu_open(&rt.state), "with no options nothing opens");
    press(&mut rt, "plugin-select-fruit-0-trigger");
    assert!(up(&rt, "fruit") && crate::kinds::menu_open(&rt.state), "its options are over the page, and the window's keys wait");
    press(&mut rt, "plugin-select-fruit-0-option-a");
    assert!(says(&rt, "a gone none 0") && !up(&rt, "fruit"), "options that read the same are told apart");
    // A press outside closes it and does nothing else.
    let (x, y) = rt.find("under").unwrap();
    press(&mut rt, "plugin-select-fruit-0-trigger");
    click(&mut rt, x, y + 150.0);
    assert!(!up(&rt, "fruit") && says(&rt, "a gone none 0"), "what's under isn't pressed");
    click(&mut rt, x, y + 150.0);
    assert!(says(&rt, "a gone none 1"), "and is once it's closed");
    press(&mut rt, "plugin-select-fruit-0-trigger");
    rt.key(KeyEvent { key: Key::Escape, mods: Mods::default() });
    settle(&mut rt);
    assert!(!up(&rt, "fruit") && !crate::kinds::menu_open(&rt.state), "Escape closes it");
    click_words(&mut rt, "Large");
    assert!(says(&rt, "a l none 1"));
    press(&mut rt, "plugin-select-many-0-trigger");
    press(&mut rt, "plugin-select-many-0-option-3");
    assert_eq!(rt.state.route(), Some(&Route::session("a")), "a choice is the person's doing, so it may open a page");
}

fn click_words(rt: &mut Runtime<App>, words: &str) {
    let [x, y, w, h] = row(rt, words).unwrap_or_else(|| panic!("{words} is drawn"));
    click(rt, x + w / 2.0, y + h / 2.0);
}

#[test]
fn an_open_choice_goes_with_its_page_pane_or_plugin() {
    if !isolated("plugins::an_open_choice_goes_with_its_page_pane_or_plugin") {
        return;
    }
    let dir = Dir::new("plugin-picks-gone");
    let manifest = json!({ "title": "Picks", "page": true });
    let (mut rt, folder) = with(&dir, "picks", manifest.clone(), PICKS);
    let opened = |rt: &mut Runtime<App>| {
        rt.update(|s, _| {
            chat_pane::activate(s, 0);
            crate::over::nav::go(s, page("picks"));
        });
        settle(rt);
        assert!(!up(rt, "fruit"), "it isn't back with the page");
        press(rt, "plugin-select-fruit-0-trigger");
        assert!(up(rt, "fruit"));
    };
    let closed = |rt: &mut Runtime<App>, what: &str| {
        settle(rt);
        assert!(!up(rt, "fruit") && !crate::kinds::menu_open(&rt.state) && rt.state.plugins.open_for_test().is_none(), "{what}");
    };
    opened(&mut rt);
    rt.update(|s, _| crate::over::nav::go(s, Route::home()));
    closed(&mut rt, "another page");
    opened(&mut rt);
    write(&folder, "picks", manifest.clone(), &PICKS.replace("Nothing here", "Nothing now"));
    until(&mut rt, "the new version", |rt| says(rt, "Nothing now"));
    closed(&mut rt, "another version");
    opened(&mut rt);
    rt.update(|s, _| crate::ui::chat_pane::each(s, |s| crate::plugins::put_down(s)));
    closed(&mut rt, "another pane has the keyboard");
    rt.update(|s, _| crate::shell::splits::split(s, rune_kit::shell::DockEdge::Right));
    settle(&mut rt);
    opened(&mut rt);
    rt.update(|s, _| chat_pane::remove(s, 0));
    closed(&mut rt, "its pane closed");
    let (mut rt, folder) = with(&dir, "picks", manifest.clone(), PICKS);
    opened(&mut rt);
    write(&folder, "picks", manifest.clone(), &PICKS.replace("export function render() {", "export function render() { if (fruit) throw new Error('broken');"));
    until(&mut rt, "it breaks", |rt| says(rt, "has a problem"));
    closed(&mut rt, "it broke");
    write(&folder, "picks", manifest, PICKS);
    until(&mut rt, "it's mended", |rt| says(rt, "b gone none 0"));
    opened(&mut rt);
    std::fs::remove_dir_all(folder.join("picks")).unwrap();
    until(&mut rt, "it goes", |rt| rt.state.plugins.plugins.is_empty());
    closed(&mut rt, "its plugin went");
}
