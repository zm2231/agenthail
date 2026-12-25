//! `chats` in `@agenthail/api`: the list the Chats page shows in each pane, for a plugin that draws that page. The app reads
//! it, as it does for its own page, and keeps what's asked for in `listing::State`, so the two show the same.
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};

use agenthail_ui::nav::{CHATS, Route};
use feed::listing::{SCOPES, STATUSES, TreeProject};
use rune::{El, TextEdit};
use rune_kit::Kit;
use rune_psychoscript::{Data, JsError, JsObj, NodeArgs, Val};

use super::{Ctx, NOT_BY_HAND, Plugin, Room, Shared, What, address, kit, replacing};
use crate::App;
use crate::over::listing::{self, State};
use crate::over::sessions::{self, Facts, Shown};
use crate::ui::chat_pane::{self, Id};

pub const ELSEWHERE: &str = "chats works only on a page that draws Chats instead of the app";
const NOT_ON_CHATS: &str = "That works only on the Chats page.";
const NOT_BOTH: &str = "It asked for more of a list and for another list at once.";
const NOT_UNDERSTOOD: &str = "The plugin asked for chats in a way there isn't.";
/// What a row counts for, besides the call that draws it.
pub const ROW: usize = 4;
const DEEPEST: f64 = 8.0;

/// What a person's press asks of the list.
pub enum Ask {
    Narrow(Narrow),
    Unfold { project: String, all: bool },
    More,
    Again,
}

/// What `narrow` changes. What's left out stays as it is.
#[derive(Default)]
pub struct Narrow {
    search: Option<String>,
    scope: Option<usize>,
    status: Option<Option<String>>,
    agent: Option<Option<String>>,
    project: Option<Option<String>>,
}

impl Ask {
    pub fn long(&self) -> usize {
        let of = |x: &Option<Option<String>>| x.iter().flatten().map(String::len).max().unwrap_or(0);
        match self {
            Ask::Narrow(x) => x.search.as_ref().map_or(0, String::len).max(of(&x.status)).max(of(&x.agent)).max(of(&x.project)),
            Ask::Unfold { project, .. } => project.len(),
            Ask::More | Ask::Again => 0,
        }
    }
}

/// A pane's list as a plugin's page there finds it.
pub struct List {
    /// Changes when anything the page can read of it does.
    pub mark: u64,
    /// The search box's words and cursor, and the box's name.
    pub search: TextEdit,
    pub box_key: String,
    read: Rc<Read>,
}

struct Read {
    object: JsObj,
    rows: HashMap<String, Shown>,
}

fn mark(s: &App, k: &Kit) -> u64 {
    let (st, mut h) = (listing::state(s), std::hash::DefaultHasher::new());
    // A pane's own, as another's may have read as often and found something else.
    s.chat().id.hash(&mut h);
    (st.changes, st.scope, &st.project, &st.status, &st.surface, &st.query.text, &st.error, listing::current(s), st.loading_more()).hash(&mut h);
    let mut expanded: Vec<_> = st.expanded.iter().collect();
    expanded.sort();
    expanded.hash(&mut h);
    // Only an empty list says that it's being read.
    let empty = st.listing.as_ref().is_none_or(|l| l.rows.is_empty() || l.view.families.is_empty());
    (empty && st.loading(), s.hosts.client().is_some(), s.selected(), k.text_size(1.0).to_bits()).hash(&mut h);
    // What each row says is of the app's last rebuild, but what needs a person can come before the next.
    (s.built_at.to_bits(), s.now, s.ov.d.now, s.ov.own() == feed::decisions::Own::Heard).hash(&mut h);
    for need in &s.ov.needs {
        (format!("{:?}", need.target), format!("{:?}", need.kind), &need.title, &need.label).hash(&mut h);
    }
    h.finish()
}

fn map<const N: usize>(fields: [(&str, Data); N]) -> Data {
    Data::Map(fields.into_iter().map(|(name, value)| (name.to_string(), value)).collect::<BTreeMap<_, _>>())
}

fn words(words: impl Into<String>) -> Data {
    Data::String(words.into())
}

fn count(n: usize) -> Data {
    Data::Integer(n as i64)
}

fn maybe(x: Option<impl Into<String>>) -> Data {
    x.map_or(Data::Nil, words)
}

fn choices<'a>(of: impl IntoIterator<Item = (&'a str, String)>) -> Data {
    Data::List(of.into_iter().map(|(value, label)| map([("value", words(value)), ("label", words(label))])).collect())
}

fn read(s: &App, mark: u64, k: &Kit) -> (Data, HashMap<String, Shown>) {
    let (st, listed, projects) = (listing::state(s), sessions::listed(s), sessions::groups(s));
    let visible: Vec<TreeProject> = projects.iter().map(|p| sessions::shown_in(s, p)).collect();
    let computers = sessions::computers(s, &visible);
    let mut rows = HashMap::new();
    let groups = projects.iter().zip(&visible).map(|(p, shown)| group(s, p, shown, &computers, &mut rows, k)).collect();
    let scopes = SCOPES.iter().map(|(label, scope)| map([("value", words(*scope)), ("label", words(*label)), ("count", listed.and_then(|l| l.view.count(scope)).map_or(Data::Nil, count))]));
    let known = sessions::known_projects(s);
    let list = map([
        ("query", map([("search", words(&st.query.text)), ("scope", words(SCOPES[st.scope.min(SCOPES.len() - 1)].1)), ("status", maybe(st.status.clone())), ("agent", maybe(st.surface.clone())), ("project", maybe(st.project.clone()))])),
        ("scopes", Data::List(scopes.collect())),
        ("statuses", choices(STATUSES.iter().map(|(value, label)| (*value, label.to_string())))),
        // The one asked for is there before any chat of its has been read.
        ("agents", choices(st.surfaces().iter().chain(st.surface.iter().filter(|x| !st.surfaces().contains(x))).map(|x| (x.as_str(), feed::projects::surface_label(x))))),
        ("projects", choices(known.iter().map(|(id, label)| (id.as_str(), label.clone())))),
        ("groups", Data::List(groups)),
        ("nothing", words(if projects.is_empty() { sessions::empty_note(s) } else { "" })),
        ("problem", maybe(st.error.clone())),
        ("loadingMore", Data::Bool(st.loading_more())),
        ("more", Data::Bool(listed.is_some_and(|l| l.next.is_some()))),
        ("version", words(format!("{mark:x}"))),
    ]);
    (list, rows)
}

fn group(s: &App, p: &TreeProject, shown: &TreeProject, computers: &HashMap<String, String>, rows: &mut HashMap<String, Shown>, k: &Kit) -> Data {
    let Facts { needs, working, hosts } = sessions::facts(s, p);
    let (expanded, keeping, told) = (listing::state(s).expanded.contains(&p.id), s.selected(), p.shows_checkouts());
    let branches = shown.checkouts.iter().map(|c| {
        let chats = c.families.iter().flat_map(|f| &f.rows).map(|r| {
            let id = r.session.id.clone();
            rows.insert(id.clone(), sessions::session_row(s, r.session, r.depth, computers.get(&id).cloned(), k));
            map([("id", words(id)), ("depth", count(r.depth.into()))])
        });
        let chats = Data::List(chats.collect());
        map([("id", words(&c.id)), ("label", maybe(told.then(|| c.label.clone()))), ("computer", maybe(c.host.clone())), ("dirty", Data::Bool(c.dirty)), ("rows", chats)])
    });
    let branches = Data::List(branches.collect());
    map([
        ("key", words(&p.id)),
        ("name", words(&p.name)),
        ("chats", count(p.counts.sessions)),
        ("needs", count(needs)),
        ("working", count(working)),
        ("computers", Data::List(hosts.into_iter().map(words).collect())),
        ("open", maybe(s.ov.d.project(&p.id).map(|_| address(&Route::project(p.id.clone()))))),
        ("hidden", count(p.family_total().saturating_sub(shown.family_count()))),
        ("unfolded", Data::Bool(expanded && p.more_label(expanded, keeping).is_some())),
        ("branches", branches),
    ])
}

impl Plugin {
    /// Has a pane's list ready to be read, if this plugin draws Chats there now.
    pub(super) fn list_chats(&self, s: &App, pane: Id, room: &Room) {
        let draws = !agenthail_ui::form::touch() && s.route().is_some_and(|at| at.is(CHATS) && replacing(s, at).is_some_and(|p| p.name == self.name));
        let Some(k) = self.shared.kit.borrow().clone().filter(|_| draws) else {
            room.list.take();
            return;
        };
        let mark = mark(s, &k);
        let had = room.list.borrow().as_ref().filter(|had| had.mark == mark).map(|had| had.read.clone());
        let made = had.or_else(|| {
            let (list, rows) = read(s, mark, &k);
            let object = self.script.with_ctx(|ctx| {
                let list = list.to_val(ctx);
                JsObj::pin(ctx, list)
            })??;
            Some(Rc::new(Read { object, rows }))
        });
        let box_key = s.chats.get(pane).map(|p| p.key("sessions-search")).unwrap_or_default();
        room.list.replace(made.map(|read| Rc::new(List { mark, search: listing::state(s).query.clone(), box_key, read })));
    }
}

fn list(shared: &Weak<Shared>) -> Option<(Rc<Shared>, Rc<List>)> {
    let shared = shared.upgrade()?;
    // In a press or a command, the pane it was in, whichever was drawn last.
    let room = match shared.from.get() {
        Some(pane) => shared.rooms.borrow().get(&pane).cloned()?,
        None => shared.room(),
    };
    let list = room.list.borrow().clone()?;
    Some((shared, list))
}

pub fn api(ctx: &mut Ctx, module: Val, shared: &Rc<Shared>) {
    let chats = ctx.new_object(4);
    let reads = Rc::downgrade(shared);
    let listed = ctx.new_local_fn("list", move |ctx, _| match list(&reads) {
        Some((_, list)) => Ok(list.read.object.val(ctx)),
        None => Err(JsError::runtime(ELSEWHERE).to_val(ctx)),
    });
    ctx.obj_set_str(chats, "list", listed);
    type Understand = fn(&[Data]) -> Result<Ask, String>;
    let asks: [(&str, Understand); 3] = [("narrow", narrow), ("unfold", unfold), ("load", load)];
    for (name, understand) in asks {
        let shared = Rc::downgrade(shared);
        let ask = ctx.new_local_fn(name, move |ctx, args| {
            let given: Vec<Data> = (0..args.len()).map(|i| Data::from_val(ctx, args.get(i))).collect();
            // Noted as well as thrown, so nothing else asked for in the same go is done either.
            let refuse = |why| shared.upgrade().iter().for_each(|shared| shared.refuse(why));
            let Some((asked, _)) = list(&shared) else {
                refuse(NOT_ON_CHATS);
                return Err(JsError::runtime(ELSEWHERE).to_val(ctx));
            };
            if asked.go.borrow().is_none() {
                return Err(JsError::runtime(NOT_BY_HAND).to_val(ctx));
            }
            let ask = understand(&given).map_err(|why| {
                refuse(NOT_UNDERSTOOD);
                JsError::type_error(why).to_val(ctx)
            })?;
            // More of what: the list there is, or the one asked for that hasn't been read?
            let with = |other: fn(&Ask) -> bool| asked.go.borrow().iter().flat_map(|go| &go.asked).any(|what| matches!(what, What::Chats(had) if other(had)));
            if matches!(ask, Ask::More) && with(|had| matches!(had, Ask::Narrow(_))) || matches!(ask, Ask::Narrow(_)) && with(|had| matches!(had, Ask::More)) {
                refuse(NOT_BOTH);
                return Err(JsError::runtime("load(\"more\") and narrow can't go together: there's no more of a list that hasn't been read").to_val(ctx));
            }
            asked.ask(What::Chats(ask)).map(|()| Val::UNDEFINED).map_err(|why| JsError::runtime(why).to_val(ctx))
        });
        ctx.obj_set_str(chats, name, ask);
    }
    ctx.obj_set_str(module, "chats", chats);
}

fn narrow(given: &[Data]) -> Result<Ask, String> {
    let Some(Data::Map(fields)) = given.first() else { return Err("narrow takes what to change, such as { scope: \"all\" }".into()) };
    let mut change = Narrow::default();
    for (name, value) in fields {
        let one = match value {
            Data::String(x) => Some(x.clone()),
            Data::Nil => None,
            _ => return Err(format!("{name} is words or null")),
        };
        let one_of = |known: &[(&str, &str)], x: &str, what: &str| Err(format!("there's no {what} {x:?}: there's {}", known.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ")));
        match (name.as_str(), one) {
            ("search", Some(x)) => change.search = Some(x.replace(char::is_control, " ")),
            ("scope", Some(x)) => match SCOPES.iter().position(|(_, scope)| *scope == x) {
                Some(at) => change.scope = Some(at),
                None => return one_of(&SCOPES.map(|(label, scope)| (scope, label)), &x, "scope"),
            },
            ("status", Some(x)) if !STATUSES.iter().any(|(status, _)| *status == x) => return one_of(&STATUSES, &x, "status"),
            ("status", x) => change.status = Some(x),
            ("agent", x) => change.agent = Some(x),
            ("project", x) => change.project = Some(x),
            ("search" | "scope", None) => return Err(format!("{name} can't be null")),
            _ => return Err(format!("chats can't be narrowed by {name:?}: there's search, scope, status, agent and project")),
        }
    }
    Ok(Ask::Narrow(change))
}

fn unfold(given: &[Data]) -> Result<Ask, String> {
    match given {
        [Data::String(project), Data::Bool(all), ..] => Ok(Ask::Unfold { project: project.clone(), all: *all }),
        _ => Err("unfold(project, all) takes a group's key and whether to show all of it".into()),
    }
}

fn load(given: &[Data]) -> Result<Ask, String> {
    match given.first() {
        Some(Data::String(x)) if x == "more" => Ok(Ask::More),
        Some(Data::String(x)) if x == "again" => Ok(Ask::Again),
        _ => Err("load takes \"more\" or \"again\"".into()),
    }
}

/// Does it in the pane it was asked in, whichever is in use by now.
pub fn answer(s: &mut App, from: Id, ask: Ask) {
    match ask {
        Ask::Narrow(change) => listing::change(s, from, |list: &mut State| {
            list.opened.clear();
            if let Some(search) = change.search.filter(|x| *x != list.query.text) {
                let focused = list.query.focused;
                list.query = TextEdit::new(&search);
                list.query.focused = focused;
            }
            list.scope = change.scope.unwrap_or(list.scope);
            for (kept, new) in [(&mut list.status, change.status), (&mut list.surface, change.agent), (&mut list.project, change.project)] {
                if let Some(new) = new {
                    *kept = new;
                }
            }
        }),
        Ask::Unfold { project, all } => {
            // Of the list that's asked for, which may not be the one that's read.
            let read = chat_pane::within(s, from, |s| listing::current(s)).unwrap_or(true);
            listing::change(s, from, |list| {
                for of in std::iter::once(&mut list.expanded).chain((!read).then_some(&mut list.opened)) {
                    if all { of.insert(project.clone()) } else { of.remove(&project) };
                }
            });
        }
        Ask::More | Ask::Again => {
            chat_pane::within(s, from, |s| {
                // The page's own reads stop when it's turned from.
                if !s.route().is_some_and(|at| at.is(CHATS)) {
                    return;
                }
                match ask {
                    Ask::More if listing::current(s) => listing::more(s),
                    Ask::More => {}
                    _ => listing::retry(s),
                }
            });
        }
    }
}

/// `<chat id={…} depth={…} />`: the app's own row for one of the list's chats, with its menu. Any other draws nothing.
pub fn row(shared: &Weak<Shared>, args: &mut NodeArgs) -> Result<El, String> {
    let k = kit(shared)?;
    let list = shared.upgrade().ok_or("the plugin is gone")?.room().list.borrow().clone().ok_or(ELSEWHERE)?;
    let id = args.string("id").ok_or("a chat takes the id of one of chats.list()'s rows")?;
    let Some(shown) = list.read.rows.get(id) else { return Ok(rune::el()) };
    let mut shown = shown.clone();
    if let Some(depth) = args.number("depth") {
        shown.row.depth = depth.clamp(0.0, DEEPEST) as u8;
    }
    Ok(shown.el(&k))
}
