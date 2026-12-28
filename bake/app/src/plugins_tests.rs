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
#[cfg_attr(not(target_os = "macos"), ignore = "presses the Mac's keys")]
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
    let dir = Dir::new("plugin-sent");
    let (mut rt, _) = with(&dir, "says", json!({ "title": "Says", "page": true, "can": ["send"], "commands": [{ "name": "count", "title": "Count" }] }), SAY);
    let bodies = takes_messages(&mut rt);
    rt.update(|s, _| crate::over::nav::go(s, page("says")));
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
