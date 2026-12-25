//! `<select>` and `<segments>`: picking one of a few, with the app's own controls.
use std::rc::Weak;

use agenthail_ui::menu::Select;
use agenthail_ui::nav::Route;
use agenthail_ui::theme;
use rune::{El, Tx};
use rune_kit::{Kit, SegmentedControl};
use rune_psychoscript::{Data, NodeArgs, Press, Val};

use super::{Ctx, Plugin, Shared, drawing, get, kit};
use crate::App;
use crate::ui::chat_pane::Id;

/// All of an open menu is laid out at once, and side by side there's room for far fewer.
const MOST: usize = 500;
const MOST_BESIDE: usize = 12;
const LONGEST: usize = 200;
const LONGEST_BESIDE: usize = 60;

/// The `<select>` that's open: whose, in which pane, on which page there, and its name.
#[derive(Clone, Debug)]
pub struct Open {
    pub by: &'static str,
    pub pane: Id,
    pub at: Option<Route>,
    pub name: String,
}

impl Open {
    fn here(&self, s: &App) -> bool {
        s.chats.get(self.pane).is_some_and(|pane| pane.nav.route() == self.at.as_ref())
    }
}

#[derive(Clone)]
pub struct Choices {
    name: String,
    label: String,
    /// Each option's value and what it says.
    options: Vec<(String, String)>,
    value: Option<String>,
    choose: Option<Press>,
}

pub fn known(name: &str) -> bool {
    ["name", "label", "options", "value", "onChoose"].contains(&name)
}

/// Options count as drawn.
pub fn count(ctx: &Ctx, props: Val) -> usize {
    let options = if ctx.is_object(props) && !ctx.is_array(props) { ctx.obj_get_str(props, "options") } else { None };
    options.and_then(|x| ctx.array_len(x)).unwrap_or(0)
}

fn read(args: &NodeArgs, what: &str, most: usize, longest: usize) -> Result<Choices, String> {
    let name = args.string("name").filter(|x| !x.is_empty()).ok_or_else(|| format!("{what} needs a name"))?.to_string();
    let given = match args.data("options") {
        Some(Data::List(given)) => given,
        // A list with nothing in it may come as either.
        None | Some(Data::Nil) => Vec::new(),
        Some(Data::Map(x)) if x.is_empty() => Vec::new(),
        Some(_) => return Err(format!("{what} takes a list of options")),
    };
    if given.len() > most {
        return Err(format!("{what} has at most {most} options, and {name:?} has {}", given.len()));
    }
    let mut options: Vec<(String, String)> = Vec::with_capacity(given.len());
    for option in given {
        let field = |name: &str| if let Data::Map(x) = &option && let Some(Data::String(words)) = x.get(name) { Some(words.clone()) } else { None };
        let (Some(value), Some(label)) = (field("value"), field("label")) else { return Err(format!("{what} takes options like {{ value: \"a\", label: \"A\" }}")) };
        // Two of the same value couldn't be told apart when one is picked.
        if !options.iter().any(|(known, _)| *known == value) {
            options.push((value, short(&label, longest)));
        }
    }
    let value = args.string("value").filter(|value| options.iter().any(|(known, _)| known == value)).map(String::from);
    Ok(Choices { label: short(args.string("label").unwrap_or(&name), longest), name, options, value, choose: args.press_later("onChoose") })
}

fn short(words: &str, longest: usize) -> String {
    let line = words.replace(char::is_control, " ");
    if line.chars().count() <= longest { line } else { line.chars().take(longest - 1).chain(['…']).collect() }
}

impl Choices {
    fn control(&self, plugin: &'static str, pane: Id, open: bool) -> Select {
        let (name, chosen) = (self.name.clone(), self.choose.clone());
        Select::known(format!("plugin-select-{}-{pane}", self.name), self.options.clone())
            .label(self.label.clone())
            .placeholder(&self.label)
            .current(self.value.as_deref())
            .disabled(self.options.is_empty())
            .open(open && !self.options.is_empty())
            .on_toggle(move |s: &mut App| {
                let open = opened(s, plugin, pane).as_ref() == Some(&name);
                let at = s.chats.get(pane).and_then(|pane| pane.nav.route().cloned());
                s.plugins.open = (!open).then(|| Open { by: plugin, pane, at, name: name.clone() });
            })
            .on_close(|s: &mut App| s.plugins.open = None)
            .on_choose(move |s: &mut App, value: &str, tx: &mut Tx| {
                s.plugins.open = None;
                if let Some(chosen) = &chosen {
                    chosen.run(s, tx, vec![("value", Data::String(value.to_string()))]);
                }
            })
    }
}

/// The closed control. What opens from it lies over the window, so `popup` makes that.
pub fn select(plugin: &'static str, shared: &Weak<Shared>, args: &mut NodeArgs) -> Result<El, String> {
    let k = kit(shared)?;
    let shared = shared.upgrade().ok_or("the plugin is gone")?;
    if shared.in_row.get() {
        return Err("a select can't be in a virtualList's row".into());
    }
    let choices = read(args, "a select", MOST, LONGEST)?;
    let room = shared.room();
    let open = room.open.borrow().as_ref() == Some(&choices.name);
    let made = choices.control(plugin, room.pane.get(), open).build(&k, &mut Vec::new());
    if let Some(had) = room.selects.borrow_mut().insert(choices.name.clone(), choices) {
        return Err(format!("two selects on the page are called {:?}", had.name));
    }
    Ok(made.max_w_full().min_w(0.0))
}

pub fn segments(shared: &Weak<Shared>, args: &mut NodeArgs) -> Result<El, String> {
    let k = kit(shared)?;
    let room = shared.upgrade().ok_or("the plugin is gone")?.room();
    let Choices { label, options, value, choose, .. } = read(args, "segments", MOST_BESIDE, LONGEST_BESIDE)?;
    if options.is_empty() {
        return Ok(rune::el());
    }
    let labels: Vec<&str> = options.iter().map(|(_, label)| label.as_str()).collect();
    let picked = options.iter().position(|(known, _)| Some(known) == value.as_ref());
    let control = SegmentedControl::new(&labels, picked).label(label);
    // Each is as wide as the widest needs, or their share of the page if that's more than it has.
    let fits = wide(&labels, &k) <= room.wide.get();
    let control = if fits { control.fit() } else { control.width(None) };
    let values: Vec<String> = options.iter().map(|(value, _)| value.clone()).collect();
    let made = control.on_pick(move |s: &mut App, i, tx: &mut Tx| {
        if let (Some(choose), Some(value)) = (&choose, values.get(i)) {
            choose.run(s, tx, vec![("value", Data::String(value.clone()))]);
        }
    });
    let made = made.build(&k);
    Ok(if fits { made } else { made.max_w_full() })
}

fn wide(labels: &[&str], k: &Kit) -> f32 {
    let widest = labels.iter().map(|label| rune::text::advance(label, k.text(theme::BODY))).fold(0.0, f32::max);
    (widest + theme::space::S24) * labels.len() as f32
}

/// The name of this plugin's select that's open in a pane.
pub fn opened(s: &App, plugin: &str, pane: Id) -> Option<String> {
    s.plugins.open.as_ref().filter(|open| open.by == plugin && open.pane == pane && open.here(s)).map(|open| open.name.clone())
}

/// The open select's options, over the window.
pub fn popup(s: &App, plugin: &Plugin, layer: &mut Vec<El>) {
    let pane = s.chat().id;
    let Some(name) = opened(s, plugin.name, pane) else { return };
    let (Some(k), room) = (plugin.shared.kit.borrow().clone(), plugin.shared.room()) else { return };
    if let Some(choices) = room.selects.borrow().get(&name) {
        let _ = choices.control(plugin.name, pane, true).build(&k, layer);
    }
}

/// Whether what's open is still on a page that's drawn.
fn stands(s: &App, open: &Open) -> bool {
    if !open.here(s) {
        return false;
    }
    let drawn = s.chats.get(open.pane).and_then(|pane| crate::kinds::drawn(&pane.nav)).and_then(|at| drawing(s, at)).is_some_and(|p| p.name == open.by);
    let Some(plugin) = get(s, open.by).filter(|p| drawn && p.broke.borrow().is_none()) else { return false };
    let rooms = plugin.shared.rooms.borrow();
    rooms.get(&open.pane).is_some_and(|room| room.selects.borrow().get(&open.name).is_some_and(|x| !x.options.is_empty()))
}

pub fn menu_open(s: &App) -> bool {
    s.plugins.open.as_ref().is_some_and(|open| open.pane == s.chat().id && stands(s, open))
}

/// Closes a menu whose page, pane, plugin or place on the page is gone, so it isn't back when they are.
pub fn close_gone(s: &mut App) -> bool {
    let gone = s.plugins.open.as_ref().is_some_and(|open| !stands(s, open));
    if gone {
        s.plugins.open = None;
    }
    gone
}
