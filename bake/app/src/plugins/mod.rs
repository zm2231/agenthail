//! Features written in TypeScript that load while the app runs. Each is a folder in `~/.agenthail/plugins` with a
//! `plugin.json` that says what it adds and a `ui.tsx` that draws it. It can use `@agenthail/api` and nothing else: no
//! files, no network, no timers. Its code only runs to draw its page or because a person did something, for a short time
//! each go, and one that takes too long is stopped until its files change.
mod files;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use agenthail_ui::nav::Route;
use agenthail_ui::page::Page;
use agenthail_ui::theme;
use rune::{Cx, El, TextEdit, Tx};
use rune_kit::{Kit, KitCx};
use rune_psychoscript::{Data, ErrorKind, Host, HostNode, JsError, NodeArgs, Press, JsFn, JsObj, JsResult, LogLevel, Script, ScriptError, ScriptOptions, Val};
use serde::Deserialize;

use crate::App;
use crate::commands::{Command, Keys};
use crate::ui::chat_pane::{self, Id};
use files::{Built, News};

const ENTRY: &str = "ui.tsx";
const CHANGED: &str = "changed";
/// The longest one go of a plugin's code may take.
const GO: Duration = Duration::from_millis(if cfg!(debug_assertions) { 250 } else { 50 });
/// The longest all its goes between two frames may take together.
const FRAME: Duration = Duration::from_millis(if cfg!(debug_assertions) { 1000 } else { 200 });
const MEMORY: usize = 64 << 20;
const MOST_ASKED: usize = 8;
const LONGEST_ASKED: usize = 2048;
const LONGEST_SENT: usize = 100_000;
const LONGEST_LINE: usize = 500;
/// What a plugin has none of: with these it could run whenever it liked.
const NO_TIMERS: [&str; 7] = ["task", "setTimeout", "clearTimeout", "setInterval", "clearInterval", "AbortSignal", "AbortController"];
/// The most a plugin may newly draw in one frame. Laying it out takes the window far longer than its code took to ask. The
/// rows a virtual list keeps from earlier frames come on top: no more than are in view, each within this when it was new.
const MOST_DRAWN: usize = 4000;
const TOO_MUCH: &str = "This page draws too much at once. Long lists need ui.virtualList, which draws only what's in view.";
/// Everything in `@rune/ui` that makes something to draw.
const DRAWS: [&str; 7] = ["row", "col", "box", "spacer", "text", "rich", "virtualList"];
/// What a virtual list counts for besides its rows, so there can't be one for every row of something.
const LIST: usize = 100;
/// How deep children may be nested, as in Rune, and how many are looked at to count what they draw.
const DEEPEST: usize = 32;
/// How tall a page is taken to be until it has been drawn once, and where that's kept.
const TALL: usize = 900;
const HEIGHT: &str = "plugin-height";
const SEEN: usize = 4 * MOST_DRAWN;
/// With one, moving the pointer over a page could do what a person never chose to.
const NOT_SENDING: &str = "To send messages, a plugin says so in plugin.json: \"can\": [\"send\"].";
const STILL_THERE: &str = "What you wrote is still where you wrote it.";
const NOT_BY_HAND: &str = "This works only straight from a press, a command or an input's onSubmit.";
const LATER: &str = "The plugin's code is async, and has to do this straight away.";
const TOO_LONG: &str = "It's too long to send.";
const TOO_MANY: &str = "It asked for too much at once.";
/// The props whose functions a person sets off. Only what these do before they return counts as the person's doing.
const BY_HAND: [&str; 4] = ["onPress", "onMiddlePress", "onLink", "onSubmit"];
const NO_HOVER: &str = "Plugins have no onHover. To show what the pointer is over, use hover or revealOnHover.";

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
    #[serde(default)]
    pub can: Vec<Can>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Declared {
    /// The function in `ui.tsx` it runs.
    pub name: String,
    pub title: String,
    /// Such as `alt+mod+n`, until the person chooses others. Left out while something else has them.
    #[serde(default)]
    pub keys: Option<String>,
}

/// What a plugin may do beyond opening pages and running commands. A person sees it in `plugin.json` before adding it.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Can {
    /// Send messages to chats.
    Send,
}

enum What {
    Open(String),
    Run(String),
    Send { chat: String, words: String },
}

/// Everything the plugin asked for while one press, submit or command ran. It's all done or none of it.
struct Go {
    /// The pane the plugin was in.
    from: Id,
    asked: Vec<What>,
    /// Why something it asked for couldn't be taken in, even if its code didn't mind.
    refused: Option<&'static str>,
}

/// What the app and one load of a plugin share. Each load has its own, so nothing of one that was turned down is left.
#[derive(Default)]
struct Shared {
    now: RefCell<Rc<Data>>,
    object: RefCell<Option<JsObj>>,
    /// What a person's press, submit or command has it asking for now, and what earlier ones did.
    go: RefCell<Option<Go>>,
    asked: RefCell<Vec<Go>>,
    /// The pane whose event its code is running for.
    from: Cell<Option<Id>>,
    /// Each pane its page is in, and the one it's drawing for.
    rooms: RefCell<HashMap<Id, Rc<Room>>>,
    room: RefCell<Rc<Room>>,
    kit: RefCell<Option<Rc<Kit>>>,
    /// Whether it's drawing a list's row.
    in_row: Cell<bool>,
}

/// A pane as the plugin's page there finds it.
#[derive(Default)]
struct Room {
    /// How much the page has drawn this frame.
    drawn: Cell<usize>,
    tall: Cell<usize>,
    pane: Cell<Id>,
    /// What's typed in the page's text boxes, by name.
    typed: RefCell<HashMap<String, TextEdit>>,
}

pub struct Plugin {
    pub name: &'static str,
    pub manifest: Manifest,
    script: Script,
    /// What this load's drawings are kept under, so none of the last one's are taken for them.
    drawn_as: String,
    shared: Rc<Shared>,
    render: RefCell<Option<JsFn>>,
    broke: RefCell<Option<Broke>>,
    spent: Cell<Duration>,
}

/// Why its page couldn't be drawn. It isn't tried again until what it draws from changes, and one that took too long not
/// until its files do.
struct Broke {
    why: ScriptError,
    version: u64,
}

#[derive(Default)]
pub struct State {
    pub plugins: Vec<Plugin>,
    watching: Option<(Receiver<News>, Arc<()>)>,
    news: VecDeque<News>,
    /// What plugins read, as of the rebuild at this clock.
    now: RefCell<Option<(f64, Rc<Data>)>>,
    /// The text boxes of every plugin's page in every pane. Kept here, so a new version of a plugin finds them as they were.
    typed: HashMap<(&'static str, Id), HashMap<String, TextEdit>>,
}

#[cfg(test)]
impl State {
    pub fn box_for_test(&mut self, plugin: &'static str, pane: Id, name: &str) -> &mut TextEdit {
        self.typed.entry((plugin, pane)).or_default().entry(name.into()).or_insert_with(|| TextEdit::new(""))
    }

    pub fn typed_for_test(&self, plugin: &'static str, pane: Id, name: &str) -> Option<String> {
        Some(self.typed.get(&(plugin, pane))?.get(name)?.text.clone())
    }
}

pub fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".agenthail/plugins"))
}

pub fn start(s: &mut App, dir: PathBuf) {
    s.plugins.watching = Some(files::watch(dir));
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

/// `@agenthail/api`.
fn api(host: &mut Host, shared: &Rc<Shared>, can: &[Can]) -> JsResult<()> {
    for name in NO_TIMERS {
        host.global(name, Val::UNDEFINED);
    }
    limit_drawing(host, shared)?;
    // Fired once new data is in, so what read the old is drawn again.
    host.signal(CHANGED)?;
    let ctx = host.ctx();
    let module = ctx.new_object(3);
    let app = ctx.new_object(2);
    let object = JsObj::pin(ctx, app).expect("an object");
    fill(ctx, &object, &shared.now.borrow());
    *shared.object.borrow_mut() = Some(object);
    ctx.obj_set_str(module, "app", app);
    type Made = fn(String) -> What;
    let calls: [(&str, Made); 2] = [("open", What::Open), ("run", What::Run)];
    for (name, what) in calls {
        // A plugin's script holds this, and this mustn't hold the script.
        let shared = Rc::downgrade(shared);
        let call = ctx.new_local_fn(name, move |ctx, args| {
            if let Some(shared) = shared.upgrade()
                && let Data::String(text) = Data::from_val(ctx, args.get(0))
            {
                let _ = shared.ask(what(text));
            }
            Ok(Val::UNDEFINED)
        });
        ctx.obj_set_str(module, name, call);
    }
    let may_send = can.contains(&Can::Send);
    let asks = Rc::downgrade(shared);
    let send = ctx.new_local_fn("send", move |ctx, args| {
        // Noted as well as thrown, as the plugin may not mind it but a person would.
        let refuse = |why| {
            if let Some(go) = asks.upgrade().as_ref().and_then(|shared| shared.go.try_borrow_mut().ok()).as_mut().and_then(|go| go.as_mut()) {
                go.refused = Some(why);
            }
        };
        if !may_send {
            refuse("This plugin doesn't say that it sends messages.");
            return Err(JsError::runtime(NOT_SENDING).to_val(ctx));
        }
        let (Data::String(chat), Data::String(words)) = (Data::from_val(ctx, args.get(0)), Data::from_val(ctx, args.get(1))) else {
            refuse("The plugin didn't say which chat or what to send.");
            return Err(JsError::type_error("send(chat, words) takes a chat's id and what to say").to_val(ctx));
        };
        // Whatever keeps it from going is an error, so nobody takes it for sent.
        let asked = asks.upgrade().map_or(Err(NOT_BY_HAND), |shared| if words.trim().is_empty() { Ok(()) } else { shared.ask(What::Send { chat, words }) });
        asked.map(|()| Val::UNDEFINED).map_err(|why| JsError::runtime(why).to_val(ctx))
    });
    ctx.obj_set_str(module, "send", send);
    let reads = Rc::downgrade(shared);
    let typed = ctx.new_local_fn("typed", move |ctx, args| {
        let name = ctx.as_str(args.get(0)).map(|x| x.to_string()).unwrap_or_default();
        let words = reads.upgrade().and_then(|shared| shared.room().typed.borrow().get(&name).map(|edit| edit.text.clone()));
        Ok(ctx.new_str(&words.unwrap_or_default()))
    });
    ctx.obj_set_str(module, "typed", typed);
    host.register_module("@agenthail/api", module);
    Ok(())
}

/// Counts everything the plugin draws, and stops it at the most there may be. Nothing it drew before is kept to be drawn
/// again uncounted, so there's no `each` here, nor `view.Memo` in `Plugin::render_fn`: with this limit it needs neither.
fn limit_drawing(host: &mut Host, shared: &Rc<Shared>) -> JsResult<()> {
    let Some(ui) = host.get_module("@rune/ui") else { return Ok(()) };
    let ctx = host.ctx();
    ctx.obj_set_str(ui, "each", Val::UNDEFINED);
    for name in DRAWS {
        let Some(draw) = ctx.obj_get_str(ui, name).and_then(|f| ctx.pin_fn(f)) else { continue };
        let shared = Rc::downgrade(shared);
        let counted = ctx.new_local_fn(name, move |ctx, args| {
            let mut given: Vec<Val> = (0..args.len()).map(|i| args.get(i)).collect();
            if let Some(shared) = shared.upgrade() {
                let more = match name {
                    "text" => written(ctx, &given),
                    "rich" => pieces(ctx, given.first().copied().unwrap_or(Val::UNDEFINED)),
                    "virtualList" => LIST,
                    _ => given.iter().map(|x| children(ctx, *x)).sum(),
                };
                shared.draw(ctx, 1 + more)?;
                for x in &mut given {
                    if ctx.is_object(*x) && !ctx.is_array(*x) {
                        *x = props(ctx, *x, &shared)?;
                        if name == "virtualList" {
                            tell_height(ctx, *x, shared.room().tall.get());
                            fit(ctx, *x, shared.room().tall.get());
                        }
                    }
                }
            }
            let draw = ctx.get_fn(draw);
            ctx.call_fn_val(draw, Val::UNDEFINED, &given)
        });
        ctx.obj_set_str(ui, name, counted);
    }
    // The text box is the app's, made as `BOX` below. Its props are read as everything else's are.
    let (made, module) = (Rc::downgrade(shared), JsObj::pin(ctx, ui));
    let input = ctx.new_local_fn("input", move |ctx, args| {
        let mut given = args.get(0);
        if let Some(shared) = made.upgrade()
            && ctx.is_object(given)
        {
            given = props(ctx, given, &shared)?;
        }
        let draw = module.as_ref().and_then(|ui| ui.get(ctx, BOX)).unwrap_or(Val::UNDEFINED);
        ctx.call_fn_val(draw, Val::UNDEFINED, &[given])
    });
    ctx.obj_set_str(ui, "input", input);
    Ok(())
}

const BOX: &str = "textBox";

type Ctx<'a> = rune_psychoscript::HostCtx<'a>;

fn words(ctx: &Ctx, x: Val) -> usize {
    ctx.as_str(x).map_or(0, |words| words.len() / 200)
}

/// A text with what goes in its `{1}`, `{2}`… each time it does.
fn written(ctx: &Ctx, given: &[Val]) -> usize {
    let long = |x: Option<&Val>| x.and_then(|x| ctx.as_str(*x)).map_or(0, |x| x.len());
    let Some(said) = given.first().and_then(|x| ctx.as_str(*x)) else { return 0 };
    // Where the values start, as `ui.text` finds it: after the text, and a style, and props, each if it's there.
    let at = |i: usize| given.get(i).copied().unwrap_or(Val::UNDEFINED);
    let styled = |i: usize| ctx.is_object(at(i)) && !ctx.is_array(at(i));
    let values = match (styled(1), styled(2)) {
        (true, true) => 3,
        (true, false) if at(2).is_nullish() && given.len() > 3 => 3,
        (true, false) => 2,
        (false, true) if at(1).is_nullish() => 3,
        (false, false) if at(1).is_nullish() && given.len() > 2 => 2,
        _ => 1,
    };
    let mut total = said.len();
    for place in said.split('{').skip(1) {
        let number = place.split_once('}').and_then(|(n, _)| n.parse::<usize>().ok());
        total += number.filter(|n| *n > 0).map_or(0, |n| long(given.get(values + n - 1)));
    }
    total / 200
}

/// Words and numbers among children are drawn without a call of their own. What was made by a call was counted there.
fn children(ctx: &Ctx, x: Val) -> usize {
    let mut left = vec![(x, 0)];
    let (mut seen, mut drawn) = (0, 0);
    while let Some((x, deep)) = left.pop() {
        seen += 1;
        if seen > SEEN || drawn > MOST_DRAWN {
            return MOST_DRAWN + 1;
        }
        if ctx.as_str(x).is_some() {
            drawn += 1 + words(ctx, x);
        } else if ctx.is_array(x) {
            // Rune turns down what's deeper than this, and says so.
            if deep < DEEPEST {
                let n = ctx.array_len(x).unwrap_or(0).min(SEEN);
                left.extend((0..n).filter_map(|i| ctx.array_get(x, i)).map(|x| (x, deep + 1)));
            }
        } else if x.as_f64().is_some() {
            drawn += 1;
        }
    }
    drawn
}

fn pieces(ctx: &Ctx, x: Val) -> usize {
    let piece = |x: Val| 1 + words(ctx, x) + if ctx.is_object(x) { ctx.obj_get_str(x, "text").map_or(0, |x| words(ctx, x)) } else { 0 };
    let n = if ctx.is_array(x) { ctx.array_len(x).unwrap_or(0).min(MOST_DRAWN + 1) } else { 0 };
    (0..n).filter_map(|i| ctx.array_get(x, i)).map(piece).sum()
}

/// Props as they are now, so what was looked at here is what's drawn, with a list's rows counted as they're drawn.
fn props(ctx: &mut Ctx, given: Val, shared: &Rc<Shared>) -> Result<Val, Val> {
    let mut fields = Vec::new();
    ctx.obj_for_each(given, |name, value| fields.push((name.to_string(), value)));
    let copy = ctx.new_object(fields.len());
    for (name, mut value) in fields {
        if name == "onHover" && !value.is_nullish() {
            return Err(JsError::runtime(NO_HOVER).to_val(ctx));
        }
        if BY_HAND.contains(&name.as_str()) && ctx.is_fn(value) {
            value = by_hand(ctx, value, name == "onSubmit", shared);
        }
        if name == "renderRow" && ctx.is_fn(value) {
            value = counting(ctx, value, shared);
        }
        ctx.obj_set_str(copy, &name, value);
    }
    Ok(copy)
}

/// `f`, run because a person did something. What it asks for before it returns is one go, and nothing if it fails.
fn by_hand(ctx: &mut Ctx, f: Val, submits: bool, shared: &Rc<Shared>) -> Val {
    let (held, shared) = (JsFn::pin(ctx, f), Rc::downgrade(shared));
    ctx.new_local_fn("byHand", move |ctx, args| {
        let given: Vec<Val> = (0..args.len()).map(|i| args.get(i)).collect();
        let (Some(f), Some(shared)) = (held.as_ref().map(|f| f.val(ctx)), shared.upgrade()) else { return Ok(Val::UNDEFINED) };
        let Some(from) = shared.from.get() else { return ctx.call_fn_val(f, Val::UNDEFINED, &given) };
        let was = shared.go.replace(Some(Go { from, asked: Vec::new(), refused: None }));
        let out = ctx.call_fn_val(f, Val::UNDEFINED, &given);
        let mut go = shared.go.replace(was);
        // One that answers later may still fail then, when it's too late to take anything back.
        let later = out.as_ref().is_ok_and(|x| ctx.is_object(*x) && ctx.obj_get_str(*x, "then").is_some_and(|then| ctx.is_fn(then)));
        if let Some(go) = go.as_mut()
            && later
            && (submits || !go.asked.is_empty())
        {
            go.refused = Some(LATER);
        }
        // What it was refused is said even if its code minded and failed.
        if out.is_ok() || go.as_ref().is_some_and(|go| go.refused.is_some()) {
            shared.asked.borrow_mut().extend(go);
        }
        out
    })
}

/// Rows are kept until their list's version changes. A list in one of them fits the page's height, so that's part of it.
fn tell_height(ctx: &mut Ctx, list: Val, page: usize) {
    let version = ctx.obj_get_str(list, "version").filter(|x| !x.is_nullish());
    let version = version.and_then(|x| ctx.as_str(x).map(|x| x.to_string()).or_else(|| x.as_f64().map(|n| n.to_string())));
    if let Some(version) = version {
        let version = ctx.new_str(&format!("{version}@{page}"));
        ctx.obj_set_str(list, "version", version);
    }
}

/// A list that scrolls but says nothing of its height would be as tall as all its rows, and so draw every one. This one is
/// as tall as its rows up to the page it's on, and gives up room to what's beside it.
fn fit(ctx: &mut Ctx, list: Val, page: usize) {
    let field = |ctx: &Ctx, name: &str| ctx.obj_get_str(list, name).filter(|x| !x.is_nullish());
    let scrolls = field(ctx, "scrollY").and_then(|x| x.as_bool()) != Some(false);
    let said = field(ctx, "maxH").is_some() || field(ctx, "h").is_some_and(|h| h.as_f64().is_some());
    if !scrolls || said {
        return;
    }
    ctx.obj_set_str(list, "maxH", Val::from(page));
    // A share of the room it's in, such as 75%, is kept.
    if field(ctx, "h").and_then(|h| ctx.as_str(h).map(|h| h.to_string())).is_some_and(|h| h != "full") {
        return;
    }
    for (name, usual) in [("minH", Val::from(0usize)), ("shrink", Val::bool(true))] {
        if field(ctx, name).is_none() {
            ctx.obj_set_str(list, name, usual);
        }
    }
}

/// A list's `renderRow`, with words and numbers it returns by themselves counted too. Rows are drawn after the page is, so
/// each goes back to the pane its list is in.
fn counting(ctx: &mut Ctx, f: Val, shared: &Rc<Shared>) -> Val {
    let (held, room, shared) = (JsFn::pin(ctx, f), shared.room(), Rc::downgrade(shared));
    ctx.new_local_fn("renderRow", move |ctx, args| {
        let given: Vec<Val> = (0..args.len()).map(|i| args.get(i)).collect();
        let (Some(f), Some(shared)) = (held.as_ref().map(|f| f.val(ctx)), shared.upgrade()) else { return Ok(Val::UNDEFINED) };
        let was = shared.room.replace(room.clone());
        shared.in_row.set(true);
        let made = ctx.call_fn_val(f, Val::UNDEFINED, &given).and_then(|made| {
            let more = children(ctx, made);
            shared.draw(ctx, more).map(|()| made)
        });
        shared.in_row.set(false);
        shared.room.replace(was);
        made
    })
}

/// `<input name="say" onSubmit={…} />`: a text box of the app's own. What's in it is the app's, by its name.
fn input(plugin: &'static str, shared: &Weak<Shared>, args: &mut NodeArgs) -> Result<El, String> {
    let shared = shared.upgrade().ok_or("the plugin is gone")?;
    let name = args.string("name").filter(|x| !x.is_empty()).ok_or("an input needs a name, to keep what's typed in it")?.to_string();
    if shared.in_row.get() {
        return Err("an input can't be in a virtualList's row".into());
    }
    let room = shared.room();
    room.drawn.set(room.drawn.get() + 3);
    let pane = room.pane.get();
    let typed = room.typed.borrow();
    let edit = typed.get(&name).cloned().unwrap_or_else(|| TextEdit::new(""));
    let label = args.string("label").or(args.string("placeholder")).unwrap_or(&name).to_string();
    let k = shared.kit.borrow().clone().ok_or("an input can only be drawn on a page")?;
    let lines = args.flag("lines");
    let at = name.clone();
    let mut field = rune::text_input(&edit, k.text(theme::BODY))
        .key(format!("plugin-input-{name}-{pane}"))
        .label(label)
        .grow(1.0)
        .min_w(0.0)
        .color(theme::ink())
        .on_edit(move |s: &mut App| s.plugins.typed.entry((plugin, pane)).or_default().entry(at.clone()).or_insert_with(|| TextEdit::new("")));
    if let Some(words) = args.string("placeholder") {
        field = field.placeholder(words.to_string(), theme::ink3());
    }
    if !lines {
        field = field.single_line();
    }
    if let Some(submit) = args.press_later("onSubmit") {
        field = field.on_submit(move |s: &mut App, tx: &mut Tx| submitted(s, plugin, pane, &name, &submit, tx));
    }
    let shape = rune::row().w_full().px(theme::space::S12).py(theme::space::S8).min_h(agenthail_ui::form::target(0.0)).radius(theme::radius::CONTROL).fill(theme::raised()).items_center();
    Ok(shape.child(field))
}

/// Hands over what was typed, and empties the box. If the plugin's code fails or a message can't go, nothing is done and the
/// words stay as they are.
fn submitted(s: &mut App, plugin: &'static str, pane: Id, name: &str, submit: &Press, tx: &mut Tx) {
    let words = s.plugins.typed.get(&(plugin, pane)).and_then(|boxes| boxes.get(name)).map(|edit| edit.text.clone()).unwrap_or_default();
    let Some((shared, title)) = get(s, plugin).map(|p| (p.shared.clone(), p.manifest.title.clone())) else { return };
    let before = shared.asked.borrow().len();
    submit.run(s, tx, vec![("text", Data::String(words))]);
    let go = shared.asked.borrow_mut().split_off(before).pop();
    let Some(go) = go else {
        s.ov.notice = Some(format!("{title} couldn't do that. {STILL_THERE}"));
        return;
    };
    // Messages go now rather than with the next frame, as the box only empties once they have.
    let Some(rest) = send_all(s, go, tx) else { return };
    if let Some(edit) = s.plugins.typed.get_mut(&(plugin, pane)).and_then(|boxes| boxes.get_mut(name)) {
        let focused = edit.focused;
        *edit = TextEdit::new("");
        edit.focused = focused;
    }
    shared.asked.borrow_mut().push(rest);
}

/// Another pane has the keyboard now.
pub fn put_down(s: &mut App) {
    let pane = s.chat().id;
    for (_, boxes) in s.plugins.typed.iter_mut().filter(|((_, at), _)| *at == pane) {
        boxes.values_mut().for_each(|edit| edit.focused = false);
    }
}

impl Shared {
    fn room(&self) -> Rc<Room> {
        self.room.borrow().clone()
    }

    fn draw(&self, ctx: &mut Ctx, more: usize) -> Result<(), Val> {
        let room = self.room();
        room.drawn.set(room.drawn.get() + more);
        if room.drawn.get() > MOST_DRAWN { Err(JsError::runtime(TOO_MUCH).to_val(ctx)) } else { Ok(()) }
    }

    fn ask(&self, what: What) -> Result<(), &'static str> {
        let mut go = self.go.borrow_mut();
        let Some(go) = go.as_mut() else { return Err(NOT_BY_HAND) };
        let fits = match &what {
            What::Open(text) | What::Run(text) => text.len() <= LONGEST_ASKED,
            What::Send { chat, words } => chat.len() <= LONGEST_ASKED && words.len() <= LONGEST_SENT,
        };
        if !fits || go.asked.len() >= MOST_ASKED {
            let why = if fits { TOO_MANY } else { TOO_LONG };
            go.refused = Some(why);
            return Err(why);
        }
        go.asked.push(what);
        Ok(())
    }

    /// Runs `f`, the plugin's code, for something that happened in pane `from`.
    fn during<T>(&self, from: Id, f: impl FnOnce() -> T) -> T {
        let was = self.from.replace(Some(from));
        let out = f();
        self.from.set(was);
        out
    }
}

fn fill(ctx: &mut rune_psychoscript::HostCtx, object: &JsObj, now: &Data) {
    let Data::Map(fields) = now else { return };
    for (name, value) in fields {
        let value = value.to_val(ctx);
        object.set(ctx, name, value);
    }
}

fn load(name: &str, built: Built, now: Rc<Data>) -> Plugin {
    static LOADS: AtomicU64 = AtomicU64::new(0);
    let shared = Rc::new(Shared { now: RefCell::new(now), ..Shared::default() });
    let (made, routed, said) = (shared.clone(), shared.clone(), name.to_string());
    let (plugin, boxes, can) = (known(name), Rc::downgrade(&shared), built.manifest.can.clone());
    let known_props = |name: &str| ["name", "label", "placeholder", "lines", "onSubmit"].contains(&name);
    let options = ScriptOptions::new()
        .palette(Rc::new(colour))
        .time_limit(GO)
        .memory_limit(MEMORY)
        .node(HostNode::new(BOX, move |args| input(plugin, &boxes, args)).props(known_props))
        .setup(move |host| api(host, &made, &can))
        .event_router(move |tag, event, tx| routed.during(tag as Id, || event.run(tx)))
        .on_log(move |level, line| {
            if level == LogLevel::Error {
                eprintln!("agenthail: plugin {said}: {}", line.chars().take(LONGEST_LINE).collect::<String>());
            }
        });
    let script = Script::with_compiled(name, built.files, built.compiled, options);
    Plugin { name: plugin, manifest: built.manifest, script, drawn_as: format!("page-{}", LOADS.fetch_add(1, Ordering::Relaxed)), shared, render: RefCell::default(), broke: RefCell::default(), spent: Cell::default() }
}

impl Plugin {
    /// Its page in pane `pane`, nothing if it has none now, or why it can't be drawn.
    fn page(&self, s: &App, cx: &Cx<App>, pane: Id) -> Result<Option<El>, ScriptError> {
        if let Some(why) = self.script.error() {
            return Err(why);
        }
        if self.stopped() {
            return Err(self.broke.borrow().as_ref().expect("it's stopped").why.clone());
        }
        self.refresh(s);
        if let Some(broke) = &*self.broke.borrow()
            && broke.version == self.script.version()
        {
            return Err(broke.why.clone());
        }
        let dark = cx.system_dark();
        let tall = s.chat().sizes.get(HEIGHT).map_or(TALL, |h| h.max(1.0) as usize);
        let room = self.shared.rooms.borrow_mut().entry(pane).or_default().clone();
        room.tall.set(tall);
        room.drawn.set(0);
        room.pane.set(pane);
        self.shared.kit.replace(Some(cx.kit()));
        self.shared.room.replace(room.clone());
        let mut version = std::hash::DefaultHasher::new();
        (self.script.version(), tall).hash(&mut version);
        if let Some(typed) = s.plugins.typed.get(&(self.name, pane)) {
            let mut names: Vec<_> = typed.iter().collect();
            names.sort_by_key(|(name, _)| *name);
            for (name, edit) in names {
                (name, &edit.text, edit.anchor, edit.focus, edit.focused, edit.preedit()).hash(&mut version);
            }
            room.typed.replace(typed.clone());
        }
        let made = self.script.with_event_tag(pane as u64, || self.render_fn().and_then(|f| self.script.render_fn::<App>(&self.drawn_as, version.finish(), dark, &f, &[])));
        *self.broke.borrow_mut() = made.as_ref().err().map(|why| {
            eprintln!("agenthail: plugin {}: {}", self.name, why.message);
            Broke { why: why.clone(), version: self.script.version() }
        });
        made
    }

    /// Its `render`, looked up once.
    fn render_fn(&self) -> Result<JsFn, ScriptError> {
        if let Some(f) = &*self.render.borrow() {
            return Ok(f.clone());
        }
        let module = self.script.module();
        let found = module.and_then(|module| {
            self.script.with_ctx(|ctx| {
                let render = module.get(ctx, "render").filter(|f| ctx.is_fn(*f))?;
                let held = JsFn::pin(ctx, render)?;
                let shared = Rc::downgrade(&self.shared);
                let page = ctx.new_local_fn("page", move |ctx, args| {
                    ctx.obj_set_str(args.get(0), "Memo", Val::UNDEFINED);
                    let render = held.val(ctx);
                    let made = ctx.call_fn_val(render, Val::UNDEFINED, &[args.get(0)])?;
                    let more = children(ctx, made);
                    shared.upgrade().map_or(Ok(()), |shared| shared.draw(ctx, more))?;
                    Ok(made)
                });
                JsFn::pin(ctx, page)
            })?
        });
        let found = found.ok_or_else(|| ScriptError::new(ErrorKind::Missing, format!("{ENTRY} doesn't export render")))?;
        *self.render.borrow_mut() = Some(found.clone());
        Ok(found)
    }

    /// Gives it what's true now, if that has changed.
    fn refresh(&self, s: &App) {
        let now = now(s);
        if Rc::ptr_eq(&self.shared.now.borrow(), &now) {
            return;
        }
        let same = **self.shared.now.borrow() == *now;
        self.shared.now.replace(now.clone());
        if same {
            return;
        }
        if let Some(object) = self.shared.object.borrow().as_ref() {
            self.script.with_ctx(|ctx| fill(ctx, object, &now));
        }
        self.script.fire(CHANGED, []);
    }

    fn stopped(&self) -> bool {
        self.broke.borrow().as_ref().is_some_and(|b| b.why.kind == ErrorKind::Timeout)
    }

    /// Stops it with why, until its files change.
    fn stop(&self, why: &str) {
        eprintln!("agenthail: plugin {} was stopped: {why}", self.name);
        *self.broke.borrow_mut() = Some(Broke { why: ScriptError::new(ErrorKind::Timeout, why), version: self.script.version() });
    }

    /// Stops it if what it ran since the last frame took too long, or it found a way to run later. Whether it did.
    fn weigh(&self) -> bool {
        let spent = self.script.metrics().vm_time;
        let over = spent - self.spent.replace(spent) > FRAME;
        let later = self.script.next_deadline().is_some();
        if over {
            self.stop("It took too long, so it was stopped.");
        } else if later {
            self.stop("It tried to run by itself later, so it was stopped.");
        }
        over || later
    }

    #[cfg(test)]
    pub fn spend_for_test(&self, time: Duration) {
        let slow = self.script.module().and_then(|m| self.script.with_ctx(|ctx| m.get_fn(ctx, "render"))?);
        let start = Instant::now();
        while start.elapsed() < time {
            self.script.eval_fn(slow.as_ref().expect("a render"), &[]).ok();
        }
    }

    #[cfg(test)]
    pub fn renders_for_test(&self) -> u64 {
        self.script.metrics().vm_calls
    }

    /// What it keeps across a change to its files, if it says so with `saveHotState`. The new version is only taken in if
    /// it takes this too.
    fn hand_over(&self, to: &Plugin) -> Result<(), ScriptError> {
        let has = |p: &Plugin, name: &str| p.script.module().is_some_and(|m| p.script.with_ctx(|ctx| m.get_fn(ctx, name)).flatten().is_some());
        if !self.stopped() && has(self, "saveHotState") && has(to, "loadHotState") {
            let state = self.script.query("saveHotState", [])?;
            to.script.query("loadHotState", [state])?;
        }
        Ok(())
    }
}

/// Takes in one plugin that came, changed or went. Whether any did.
fn take(s: &mut App) -> bool {
    let State { watching, news, .. } = &mut s.plugins;
    let Some((rx, _)) = watching else { return false };
    news.extend(rx.try_iter());
    let Some(next) = news.pop_front() else { return false };
    if !news.is_empty() {
        // One a frame, as each may take a go to start.
        agenthail_ui::wake::due(Instant::now() + Duration::from_millis(1));
    }
    match next {
        News::Gone(name) => s.plugins.plugins.retain(|p| p.name != name),
        News::Refused(name, why) => refuse(s, &name, &why),
        News::Built(name, built) => {
            let plugin = load(&name, *built, now(s));
            let at = s.plugins.plugins.iter().position(|p| p.name == name);
            match (plugin.script.error(), at) {
                // Nothing of it is taken in: not its manifest, nor what it asked for as it started.
                (Some(why), Some(_)) => refuse(s, &name, &why.message),
                (_, Some(at)) => match s.plugins.plugins[at].hand_over(&plugin) {
                    Ok(()) => s.plugins.plugins[at] = plugin,
                    Err(why) => refuse(s, &name, &why.message),
                },
                (why, None) => {
                    if let Some(why) = why {
                        refuse(s, &name, &why.message);
                    }
                    s.plugins.plugins.push(plugin);
                    s.plugins.plugins.sort_by_key(|p| p.name);
                }
            }
        }
    }
    crate::commands::set_added(s.plugins.plugins.iter().flat_map(commands).collect());
    true
}

fn refuse(s: &mut App, name: &str, why: &str) {
    eprintln!("agenthail: plugin {name} not loaded: {why}");
    let why: String = why.lines().next().unwrap_or_default().chars().take(LONGEST_LINE).collect();
    s.ov.notice = Some(format!("The plugin {name} wasn't loaded. {why}"));
}

fn commands(plugin: &Plugin) -> Vec<Command> {
    let made = |c: &Declared| {
        let keys = c.keys.as_deref().map_or(Keys::None, |keys| Keys::Usual(known(keys)));
        Command::plugin(known(&format!("{}{}.{}", crate::commands::PLUGIN, plugin.name, c.name)), known(&c.title), keys, plugin.name, known(&c.name))
    };
    plugin.manifest.commands.iter().map(made).collect()
}

/// What plugins can read, as `app` in `@agenthail/api`. Made once for each rebuild, when one first draws from it.
fn now(s: &App) -> Rc<Data> {
    if let Some((at, now)) = &*s.plugins.now.borrow()
        && at.total_cmp(&s.built_at).is_eq()
    {
        return now.clone();
    }
    let made = Rc::new(read(s));
    s.plugins.now.replace(Some((s.built_at, made.clone())));
    made
}

fn read(s: &App) -> Data {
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

pub fn poll(s: &mut App, at: f64, tx: &mut Tx) -> bool {
    let mut changed = take(s);
    let mut asked = Vec::new();
    for plugin in s.plugins.plugins.iter().filter(|p| !p.stopped()) {
        plugin.shared.rooms.borrow().values().for_each(|room| room.drawn.set(0));
        // Weighed first, so nothing it left for later runs.
        changed |= plugin.weigh() || plugin.script.poll(at, tx);
        asked.append(&mut plugin.shared.asked.borrow_mut());
    }
    let open: Vec<Id> = crate::ui::window::main_panes(s).iter().map(|p| p.id).collect();
    s.plugins.typed.retain(|(_, pane), _| open.contains(pane));
    for plugin in &s.plugins.plugins {
        plugin.shared.rooms.borrow_mut().retain(|pane, _| open.contains(pane));
        if !open.contains(&plugin.shared.room().pane.get()) {
            plugin.shared.room.take();
        }
    }
    for go in asked {
        changed = true;
        crate::ui::window::within(s, crate::ui::window::MAIN, |s| {
            if let Some(rest) = send_all(s, go, tx) {
                rest.asked.into_iter().for_each(|what| answer(s, rest.from, what, tx));
            }
        });
    }
    changed
}

fn answer(s: &mut App, from: Id, what: What, tx: &mut Tx) {
    let in_use = s.chats.active() == from;
    match what {
        What::Open(at) => {
            let Some(link) = crate::link::parse(&format!("{}://{at}", crate::link::SCHEME)) else {
                eprintln!("agenthail: a plugin asked for a page there isn't: {at}");
                return;
            };
            chat_pane::within(s, from, |s| {
                if in_use {
                    crate::ui::window::asked(s, |s| crate::link::follow(s, link, tx));
                } else if let Some(at) = crate::over::nav::facts(s).landing(&link) {
                    // Another pane has been turned to since, so this one goes there alone.
                    crate::over::nav::go_here(s, at);
                }
            });
        }
        What::Run(command) if in_use => {
            crate::ui::window::asked(s, |s| crate::commands::run(s, &command, tx));
        }
        What::Run(_) | What::Send { .. } => {}
    }
}

/// Sends every message of a go as the person who pressed, the way a reply from a notification goes, and gives back what else
/// it asked for. If one can't be sent none is, nothing else is done either, and the person is told why.
fn send_all(s: &mut App, go: Go, tx: &mut Tx) -> Option<Go> {
    let (sends, rest): (Vec<What>, Vec<What>) = go.asked.into_iter().partition(|what| matches!(what, What::Send { .. }));
    let sends: Vec<(String, String)> = sends.into_iter().filter_map(|what| if let What::Send { chat, words } = what { Some((feed::composer::current(&s.rekeyed, &chat).to_string(), words)) } else { None }).collect();
    let refused = go.refused.map(|why| format!("Nothing was done. {why}"));
    let refused = refused.or_else(|| sends.iter().any(|(id, _)| crate::session(s, id).is_none()).then(|| "Nothing was sent, as that chat isn't here any more.".into()));
    let titles: Vec<String> = sends.iter().filter_map(|(id, _)| Some(crate::session(s, id)?.title())).collect();
    let sent = match refused {
        Some(why) => Err(why),
        None if sends.is_empty() => Ok(Vec::new()),
        None => crate::send_together(s, sends, tx).map_err(|why| format!("Nothing was sent. {why}")),
    };
    match sent {
        Err(why) => {
            s.ov.notice = Some(format!("{why} {STILL_THERE}"));
            return None;
        }
        Ok(waits) => s.ov.notice = said(&titles, &waits).or(s.ov.notice.take()),
    }
    Some(Go { from: go.from, asked: rest, refused: None })
}

/// Which chats messages are on their way to, and which have one waiting its turn.
fn said(titles: &[String], waits: &[bool]) -> Option<String> {
    let to = |waiting: bool| {
        let mut to: Vec<&str> = Vec::new();
        for (title, _) in titles.iter().zip(waits).filter(|(_, waits)| **waits == waiting) {
            if !to.contains(&title.as_str()) {
                to.push(title);
            }
        }
        (!to.is_empty()).then(|| to.join(" and "))
    };
    let going = to(false).map(|to| format!("Sending to {to}."));
    let waiting = to(true).map(|to| format!("A message to {to} waits its turn."));
    let said: Vec<String> = going.into_iter().chain(waiting).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

#[cfg(test)]
pub fn said_for_test(titles: &[&str], waits: &[bool]) -> Option<String> {
    said(&titles.iter().map(|x| x.to_string()).collect::<Vec<_>>(), waits)
}

/// Runs a command a plugin declared.
pub fn call(s: &mut App, plugin: &str, function: &str) -> bool {
    if s.windows.current() != crate::ui::window::MAIN {
        // Its page and what it opens are in the main window, and it has no say over this one.
        crate::over::say_here(s, "That works in Agenthail's main window.".into());
        return true;
    }
    let pane = s.chats.active();
    let Some(plugin) = get(s, plugin).filter(|p| !p.stopped()) else { return false };
    plugin.refresh(s);
    let found = plugin.script.module().and_then(|module| {
        plugin.script.with_ctx(|ctx| {
            let f = module.get(ctx, function).filter(|f| ctx.is_fn(*f))?;
            let f = by_hand(ctx, f, false, &plugin.shared);
            JsFn::pin(ctx, f)
        })?
    });
    let found = found.ok_or_else(|| ScriptError::new(ErrorKind::Missing, format!("{ENTRY} doesn't export {function}")));
    let ran = found.and_then(|f| plugin.shared.during(pane, || plugin.script.eval_fn(&f, &[])));
    // It may have changed what the page draws from.
    plugin.script.fire(CHANGED, []);
    if let Err(error) = ran {
        let said = format!("{} couldn't do that.", plugin.manifest.title);
        eprintln!("agenthail: plugin {}: {}", plugin.name, error.message);
        s.ov.notice = Some(said);
    }
    true
}

pub fn get<'a>(s: &'a App, name: &str) -> Option<&'a Plugin> {
    s.plugins.plugins.iter().find(|p| p.name == name)
}

/// A page drawn by a plugin in place of the app, unless it can't or draws nothing, when the app draws it again.
pub fn instead(s: &App, cx: &mut Cx<App>, at: &Route, chrome: &rune_kit::KitTheme) -> Option<El> {
    let plugin = s.plugins.plugins.iter().find(|p| p.manifest.replaces.as_deref() == Some(at.kind()) && at.parts().is_empty())?;
    let page = plugin.page(s, cx, s.chat().id).ok()??;
    Some(framed(s, cx, plugin, page, chrome))
}

/// A plugin's own page, or what's wrong with it.
pub fn draw(s: &App, cx: &mut Cx<App>, plugin: &Plugin, chrome: &rune_kit::KitTheme) -> El {
    let page = match plugin.page(s, cx, s.chat().id) {
        Ok(Some(page)) => page,
        Ok(None) => rune::el(),
        Err(why) => broken(plugin, &why, &cx.kit()),
    };
    framed(s, cx, plugin, page, chrome)
}

fn broken(plugin: &Plugin, why: &ScriptError, k: &rune_kit::Kit) -> El {
    let why: String = why.message.chars().take(LONGEST_LINE).collect();
    rune::col()
        .key("plugin-broken")
        .w_full()
        .padding(agenthail_ui::form::gutter(theme::space::S32))
        .gap(theme::space::S8)
        .child(rune::text(format!("{} has a problem", plugin.manifest.title)).font(k.text(theme::BODY_STRONG)).color(theme::ink()))
        .child(rune::text(why).font(k.text(theme::BODY)).color(theme::fail()).wrap_anywhere())
        .child(rune::text("It's tried again when its files change.").font(k.text(theme::BODY)).color(theme::ink2()))
}

fn framed(s: &App, cx: &mut Cx<App>, plugin: &Plugin, page: El, chrome: &rune_kit::KitTheme) -> El {
    let (main_kit, pane) = (cx.kit(), s.chat().id);
    cx.with_kit(chrome, |cx| {
        let k = cx.kit();
        let title = crate::over::nav::title(s, &k, crate::over::ui::crumb(&[(&plugin.manifest.title, true)], &k));
        let page = rune::col()
            .key(s.chat().key("plugin-page"))
            .w_full()
            .h_full()
            // As a web page does. What the plugin made is left as it is: its size and any scrolling are its own.
            .scroll(rune::ScrollSpec { stick_bottom: false })
            .on_layout(move |s: &mut App, r: [f32; 4]| {
                crate::over::ui::keep_width(s, pane, HEIGHT, r[3]);
            })
            .child(page);
        let page = Page::new(page).title(title).actions(crate::over::ui::needs_button(s, &k));
        crate::over::ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, None, None, &k)), page, &main_kit)
    })
}
