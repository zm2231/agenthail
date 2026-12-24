//! Features written in TypeScript that load while the app runs. Each is a folder in `~/.agenthail/plugins` with a
//! `plugin.json` that says what it adds and a `ui.tsx` that draws it. It can use `@agenthail/api` and nothing else: no
//! files, no network. One that breaks or never ends is stopped and only its own page says so.
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use agenthail_ui::nav::Route;
use agenthail_ui::page::Page;
use agenthail_ui::theme;
use rune::{Cx, El, Tx};
use rune_kit::KitCx;
use rune_psychoscript::{Data, ErrorKind, Host, JsFn, JsObj, JsResult, LogLevel, Script, ScriptError, ScriptOptions, Sources, Val};
use serde::Deserialize;

use crate::App;
use crate::commands::{Command, Keys};

const ENTRY: &str = "ui.tsx";
const LOOK_EVERY: Duration = Duration::from_secs(1);
const SLICE: Duration = Duration::from_millis(100);
const MEMORY: usize = 64 << 20;
const LOGGED: usize = 50;
const CHANGED: &str = "changed";

/// `plugin.json`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// What a person calls it.
    pub title: String,
    /// Whether it has a page of its own, listed in the sidebar.
    #[serde(default)]
    pub page: bool,
    /// A built-in page it draws instead, by the name its address starts with.
    #[serde(default)]
    pub replaces: Option<String>,
    #[serde(default)]
    pub commands: Vec<Declared>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Declared {
    /// The function in `ui.tsx` it runs.
    pub name: String,
    pub title: String,
    /// Such as `alt+mod+n`, until the person chooses others.
    #[serde(default)]
    pub keys: Option<String>,
}

enum Ask {
    Open(String),
    Run(String),
}

/// What the app and a plugin's script share.
#[derive(Default)]
struct Shared {
    now: RefCell<Data>,
    object: RefCell<Option<JsObj>>,
    asked: RefCell<Vec<Ask>>,
}

pub struct Plugin {
    pub name: &'static str,
    pub manifest: Manifest,
    script: Script,
    shared: Rc<Shared>,
    files: Sources,
    render: RefCell<Option<JsFn>>,
    broke: RefCell<Option<Broke>>,
}

/// Why its page couldn't be drawn. It isn't tried again until something it runs on changes, and one that never ended
/// not until its files do.
struct Broke {
    why: ScriptError,
    version: u64,
}

impl Plugin {
    /// Its page, or why there isn't one.
    fn page(&self, cx: &Cx<App>) -> Result<El, ScriptError> {
        if let Some(why) = self.script.error() {
            return Err(why);
        }
        if let Some(broke) = &*self.broke.borrow()
            && (broke.version == self.script.version() || broke.why.kind == ErrorKind::Timeout)
        {
            return Err(broke.why.clone());
        }
        let dark = cx.system_dark();
        let made = self.function("render").and_then(|f| self.script.render_fn::<App>("page", self.script.version(), dark, &f, &[]));
        *self.broke.borrow_mut() = made.as_ref().err().map(|why| {
            eprintln!("agenthail: plugin {}: {}", self.name, why.message);
            Broke { why: why.clone(), version: self.script.version() }
        });
        made.map(|page| page.unwrap_or_else(rune::el))
    }

    /// `render`, looked up once for each load of the script.
    fn function(&self, name: &str) -> Result<JsFn, ScriptError> {
        if let Some(f) = &*self.render.borrow()
            && Some(f.vm_id()) == self.script.vm_id()
        {
            return Ok(f.clone());
        }
        let module = self.script.module();
        let found = module.and_then(|module| self.script.with_ctx(|ctx| module.get_fn(ctx, name))?);
        let found = found.ok_or_else(|| ScriptError::new(ErrorKind::Missing, format!("{ENTRY} doesn't export {name}")))?;
        *self.render.borrow_mut() = Some(found.clone());
        Ok(found)
    }
}

#[derive(Default)]
pub struct State {
    dir: Option<PathBuf>,
    pub plugins: Vec<Plugin>,
    /// Folders that couldn't be read, with why.
    pub refused: Vec<(String, String)>,
    looked: Cell<Option<Instant>>,
    built_at: Option<f64>,
    log: Rc<RefCell<Vec<String>>>,
}

pub fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".agenthail/plugins"))
}

pub fn start(s: &mut App, dir: PathBuf) {
    s.plugins.dir = Some(dir);
    look(s);
}

/// Names are leaked, once each, as pages and commands are known by them for as long as the app runs.
fn known(text: &str) -> &'static str {
    thread_local! {
        static KNOWN: RefCell<std::collections::HashSet<&'static str>> = RefCell::default();
    }
    KNOWN.with_borrow_mut(|known| {
        if let Some(text) = known.get(text) {
            return *text;
        }
        let text: &'static str = Box::leak(text.to_string().into_boxed_str());
        known.insert(text);
        text
    })
}

fn colour(name: &str, _: bool) -> Option<rune::Color> {
    Some(match name {
        "ink" => theme::ink(),
        "ink2" => theme::ink2(),
        "ink3" => theme::ink3(),
        "raised" => theme::raised(),
        "hover" => theme::hover(),
        "line" => theme::line(),
        "accent" => theme::accent(),
        "working" => theme::working(),
        "you" => theme::you(),
        "fail" => theme::fail(),
        "pass" => theme::pass(),
        _ => return None,
    })
}

/// `@agenthail/api`, made afresh for each load of a plugin.
fn api(host: &mut Host, shared: &Rc<Shared>) -> JsResult<()> {
    // Fired once new data is in, so what read the old is drawn again.
    host.signal(CHANGED)?;
    let ctx = host.ctx();
    let module = ctx.new_object(3);
    let app = ctx.new_object(2);
    let object = JsObj::pin(ctx, app).expect("an object");
    fill(ctx, &object, &shared.now.borrow());
    *shared.object.borrow_mut() = Some(object);
    ctx.obj_set_str(module, "app", app);
    type Made = fn(String) -> Ask;
    let calls: [(&str, Made); 2] = [("open", Ask::Open), ("run", Ask::Run)];
    for (name, ask) in calls {
        let shared = shared.clone();
        let call = ctx.new_local_fn(name, move |ctx, args| {
            if let Data::String(text) = Data::from_val(ctx, args.get(0)) {
                shared.asked.borrow_mut().push(ask(text));
            }
            Ok(Val::UNDEFINED)
        });
        ctx.obj_set_str(module, name, call);
    }
    host.register_module("@agenthail/api", module);
    Ok(())
}

fn fill(ctx: &mut rune_psychoscript::HostCtx, object: &JsObj, now: &Data) {
    let Data::Map(fields) = now else { return };
    for (name, value) in fields {
        let value = value.to_val(ctx);
        object.set(ctx, name, value);
    }
}

fn load(name: &str, manifest: Manifest, files: Sources, now: &Data, log: &Rc<RefCell<Vec<String>>>) -> Plugin {
    let shared = Rc::new(Shared { now: RefCell::new(now.clone()), ..Shared::default() });
    let (made, log, said) = (shared.clone(), log.clone(), name.to_string());
    let options = ScriptOptions::new()
        .palette(Rc::new(colour))
        .time_limit(SLICE)
        .memory_limit(MEMORY)
        .setup(move |host| api(host, &made))
        .on_log(move |level, line| {
            if level == LogLevel::Error {
                eprintln!("agenthail: plugin {said}: {line}");
            }
            let mut log = log.borrow_mut();
            log.push(format!("{said}: {line}"));
            let extra = log.len().saturating_sub(LOGGED);
            log.drain(..extra);
        });
    let script = Script::with_options(name, files.clone().entry(ENTRY), options);
    Plugin { name: known(name), manifest, script, shared, files, render: RefCell::default(), broke: RefCell::default() }
}

fn named_well(name: &str) -> bool {
    name.len() <= 40 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn read(folder: &Path) -> Result<(Manifest, Sources), String> {
    let text = std::fs::read_to_string(folder.join("plugin.json")).map_err(|e| format!("plugin.json: {e}"))?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| format!("plugin.json: {e}"))?;
    if let Some(page) = &manifest.replaces
        && !crate::kinds::all().iter().any(|k| k.name() == page)
    {
        return Err(format!("plugin.json: there's no page called {page:?} to replace"));
    }
    let files = Sources::from_dir(folder).map_err(|e| e.to_string())?;
    if files.get(ENTRY).is_none() {
        return Err(format!("there's no {ENTRY}"));
    }
    Ok((manifest, files))
}

/// Takes in what changed in the folder. Whether anything did.
fn look(s: &mut App) -> bool {
    let Some(dir) = s.plugins.dir.clone() else { return false };
    s.plugins.looked.set(Some(Instant::now()));
    let mut names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|e| e.path().join("plugin.json").is_file()).filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort();
    let mut refused = Vec::new();
    let mut was = std::mem::take(&mut s.plugins.plugins);
    let before: Vec<_> = was.iter().map(|p| (p.name, p.manifest.clone())).collect();
    let mut changed = false;
    let mut plugins = Vec::new();
    for name in names {
        let had = was.iter().position(|p| p.name == name).map(|i| was.remove(i));
        let found = if named_well(&name) { read(&dir.join(&name)) } else { Err("its folder needs a name of lowercase letters, digits and dashes".into()) };
        match (found, had) {
            (Ok((manifest, files)), Some(mut plugin)) => {
                if files != plugin.files {
                    changed = true;
                    plugin.files = files.clone();
                    plugin.broke.take();
                    if plugin.script.error().is_some() {
                        let now = plugin.shared.now.borrow().clone();
                        plugin = load(&name, manifest.clone(), files, &now, &s.plugins.log);
                    } else {
                        // One that doesn't build is logged, and what was running stays.
                        let _ = plugin.script.reload(files.entry(ENTRY));
                    }
                }
                plugin.manifest = manifest;
                plugins.push(plugin);
            }
            (Ok((manifest, files)), None) => {
                changed = true;
                let now = now(s);
                plugins.push(load(&name, manifest, files, &now, &s.plugins.log));
            }
            // A file half saved is no reason to lose what was running.
            (Err(why), had) => {
                plugins.extend(had);
                refused.push((name, why));
            }
        }
    }
    changed |= !was.is_empty() || refused != s.plugins.refused;
    for (name, why) in refused.iter().filter(|x| !s.plugins.refused.contains(x)) {
        eprintln!("agenthail: plugin {name} not loaded: {why}");
    }
    s.plugins.refused = refused;
    s.plugins.plugins = plugins;
    if before != s.plugins.plugins.iter().map(|p| (p.name, p.manifest.clone())).collect::<Vec<_>>() {
        changed = true;
        crate::commands::set_added(s.plugins.plugins.iter().flat_map(commands).collect());
        crate::ui::bindings::commands_changed();
    }
    changed
}

fn commands(plugin: &Plugin) -> Vec<Command> {
    let made = |c: &Declared| {
        let keys = c.keys.as_deref().map_or(Keys::None, |keys| Keys::Usual(known(keys)));
        Command::plugin(known(&format!("plugin.{}.{}", plugin.name, c.name)), known(&c.title), keys, plugin.name, known(&c.name))
    };
    plugin.manifest.commands.iter().map(made).collect()
}

/// What plugins can read, as `app` in `@agenthail/api`.
fn now(s: &App) -> Data {
    let needy: std::collections::HashMap<&str, &str> = s.ov.needs.iter().filter_map(|n| if let feed::derive::needs::Target::Session(id) = &n.target { Some((id.as_str(), n.title.as_str())) } else { None }).collect();
    let chats: Vec<_> = s
        .ov
        .d
        .sessions
        .iter()
        .filter(|x| !x.archived)
        .map(|x| {
            let needs = needy.get(x.id.as_str());
            let state = if needs.is_some() { "waiting" } else if feed::derive::sessions::busy(x) { "working" } else { "idle" };
            serde_json::json!({ "id": x.id, "title": x.title(), "agent": x.surface, "project": x.project.as_ref().map(|p| &p.name), "state": state, "needs": needs, "lastActive": x.last_active })
        })
        .collect();
    let projects: Vec<_> = s.ov.d.projects.iter().map(|p| serde_json::json!({ "key": p.key, "name": p.name })).collect();
    Data::from_json(&serde_json::json!({ "chats": chats, "projects": projects }))
}

fn share(s: &mut App) -> bool {
    if s.plugins.plugins.is_empty() || s.plugins.built_at == Some(s.built_at) {
        return false;
    }
    s.plugins.built_at = Some(s.built_at);
    let now = now(s);
    let mut changed = false;
    for plugin in &s.plugins.plugins {
        if *plugin.shared.now.borrow() == now {
            continue;
        }
        plugin.shared.now.replace(now.clone());
        let object = plugin.shared.object.borrow();
        if let Some(object) = object.as_ref() {
            plugin.script.with_ctx(|ctx| fill(ctx, object, &now));
            changed |= plugin.script.fire(CHANGED, []);
        }
    }
    changed
}

pub fn poll(s: &mut App, at: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.plugins.dir.is_some() && s.plugins.looked.get().is_none_or(|was| agenthail_ui::wake::due(was + LOOK_EVERY)) {
        changed |= look(s);
    }
    changed |= share(s);
    let mut asked = Vec::new();
    for plugin in &s.plugins.plugins {
        changed |= plugin.script.poll(at, tx);
        asked.append(&mut plugin.shared.asked.borrow_mut());
    }
    for ask in asked {
        changed = true;
        match ask {
            Ask::Open(address) => match crate::link::parse(&format!("{}://{address}", crate::link::SCHEME)) {
                Some(link) => crate::ui::window::asked(s, |s| crate::link::follow(s, link, tx)),
                None => eprintln!("agenthail: a plugin asked for a page there isn't: {address}"),
            },
            Ask::Run(id) => {
                crate::ui::window::asked(s, |s| crate::commands::run(s, &id, tx));
            }
        }
    }
    changed
}

/// Runs a command a plugin declared.
pub fn call(s: &mut App, plugin: &str, function: &str) -> bool {
    let Some(plugin) = get(s, plugin) else { return false };
    if let Err(error) = plugin.script.call(function, []) {
        eprintln!("agenthail: plugin {}: {error}", plugin.name);
        s.ov.notice = Some(format!("{} couldn't do that.", plugin.manifest.title));
    }
    true
}

pub fn get<'a>(s: &'a App, name: &str) -> Option<&'a Plugin> {
    s.plugins.plugins.iter().find(|p| p.name == name)
}

/// A page drawn by a plugin in place of the app, unless it can't, when the app draws it again.
pub fn instead(s: &App, cx: &mut Cx<App>, at: &Route, chrome: &rune_kit::KitTheme) -> Option<El> {
    let plugin = s.plugins.plugins.iter().find(|p| p.manifest.replaces.as_deref() == Some(at.kind()) && at.parts().is_empty())?;
    let page = plugin.page(cx).ok()?;
    Some(framed(s, cx, plugin, page, chrome))
}

/// A plugin's own page, or what's wrong with it.
pub fn draw(s: &App, cx: &mut Cx<App>, plugin: &Plugin, chrome: &rune_kit::KitTheme) -> El {
    let page = plugin.page(cx).unwrap_or_else(|why| plugin.script.error_card::<App>(&why, cx.system_dark()));
    framed(s, cx, plugin, page, chrome)
}

fn framed(s: &App, cx: &mut Cx<App>, plugin: &Plugin, page: El, chrome: &rune_kit::KitTheme) -> El {
    let main_kit = cx.kit();
    cx.with_kit(chrome, |cx| {
        let k = cx.kit();
        let title = crate::over::nav::title(s, &k, crate::over::ui::crumb(&[(&plugin.manifest.title, true)], &k));
        let page = Page::new(rune::col().w_full().h_full().child(page)).title(title).actions(crate::over::ui::needs_button(s, &k));
        crate::over::ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, &main_kit)
    })
}
