use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

use feed::catalog::{Client, RespondError};
use feed::create::Host;
use feed::derive::world::ProjectRecord;
use feed::projects::{self, Confirm, Entry, Item, Offer, TileChange, TileOrder, TileReply, Tiles, Worktree};
use feed::wake::Sender;
use rune::{El, PointerPress, TextEdit, Tx, col, el, row, text, text_input};
use rune_kit::{Button, ButtonVariant, Combobox, ComboboxEvent, ComboboxOption, ComboboxState, ControlSize, Dialog, IconButton, IconButtonVariant, Kit, Menu, MenuEntry, MenuItem, Placement, SegmentedControl, Select, SelectAppearance};
use rune_theme_opencode::icons;

use crate::App;
use crate::over::ui::{self, BODY, META, base, strong, weak};
use crate::wake::channel;

const SURFACES: [(&str, &str); 2] = [("claude", "Claude"), ("codex", "Codex")];

#[derive(Clone, Debug)]
pub enum Job {
    Add { path: String, title: String, host: String },
    Rename { project: String, title: String },
    Remove { project: String },
    Archive { project: String, name: String, archived: bool },
    Tools { project: String, name: String, on: bool },
    ClearLead { project: String, name: String },
    StartLead { surface: String, folder: String, host: String, name: String, project: String, replace: bool },
    SetLead { session: String, replace: bool },
    Message { project: String, lead: String, text: String },
    Broadcast { project: String, text: String, key: String, names: HashMap<String, String> },
    Clean { session: String, ignored: Vec<String> },
}

impl Job {
    fn run(&self, c: &Client) -> Result<Settled, RespondError> {
        if let Job::Clean { session, ignored } = self {
            return c.work_clean(session, ignored).map(|w| Settled { note: w.outcome(), held: w.cleanup != "removed" });
        }
        if let Job::Message { project, lead, text } = self {
            return c.lead_send(project, text).map(|d| Settled { note: projects::lead_sent(lead, &d), held: d == feed::composer::Delivered::Unconfirmed });
        }
        if let Job::Broadcast { project, text, key, names } = self {
            return c.broadcast(project, text, key).map(|b| Settled { note: feed::project_message::sent(&b, |id| names.get(id).cloned().unwrap_or_else(|| id.to_string())), held: false });
        }
        if let Job::Add { path, title, host } = self {
            return c.project_add(path, title, host).map(|a| Settled { note: a.notice(), held: false });
        }
        let message = match self {
            Job::Add { .. } => Ok(String::new()),
            Job::Rename { project, title } => c.project_rename(project, title).map(|_| format!("Renamed to {title}.")),
            Job::Remove { project } => c.project_remove(project).map(|_| "Project removed.".into()),
            Job::Archive { project, name, archived } => c.project_archive(project, *archived).map(|_| projects::archive_done(name, *archived)),
            Job::Tools { project, name, on } => c.project_tools(project, *on).map(|_| projects::tools_changed(name, *on)),
            Job::ClearLead { project, name } => c.lead_clear(project).map(|_| format!("{name} has no lead now.")),
            Job::StartLead { surface, folder, host, name, project, replace } => c.lead_start(surface, folder, host, name, *replace).map(|l| format!("@{} leads {project}; its first message starts it.", l.name)),
            Job::SetLead { session, replace } => c.lead_set(session, *replace).map(|l| format!("@{} leads {}.", l.name, l.project_root)),
            Job::Message { .. } | Job::Broadcast { .. } => Ok(String::new()),
            Job::Clean { .. } => Ok(String::new()),
        }?;
        Ok(Settled { note: message, held: false })
    }

    fn replacing(&self) -> Option<Job> {
        match self {
            Job::StartLead { replace: false, .. } | Job::SetLead { replace: false, .. } => {
                let mut again = self.clone();
                if let Job::StartLead { replace, .. } | Job::SetLead { replace, .. } = &mut again {
                    *replace = true;
                }
                Some(again)
            }
            _ => None,
        }
    }

    fn what(&self) -> &'static str {
        match self {
            Job::Add { .. } => "Adding the project",
            Job::Rename { .. } => "The rename",
            Job::Remove { .. } => "Removing the project",
            Job::Archive { archived: true, .. } => "Archiving the project",
            Job::Archive { .. } => "Unarchiving the project",
            Job::Tools { .. } => "Changing the tools setting",
            Job::ClearLead { .. } => "Clearing the lead",
            Job::StartLead { .. } | Job::SetLead { .. } => "The lead change",
            Job::Message { .. } => "The message to the lead",
            Job::Broadcast { .. } => "The message to the project",
            Job::Clean { .. } => "Removing the worktree",
        }
    }
}

pub struct Settled {
    note: String,
    held: bool,
}

pub enum Done {
    Changed(Job, Option<u64>, Result<Settled, RespondError>),
    Tiles(TileReply),
    Hosts(Result<Vec<Host>, String>),
    Folders(String, Vec<String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Host,
    Recent,
    Checkout,
}

struct Picker {
    key: &'static str,
    pick: Pick,
    placeholder: &'static str,
    on: fn(&mut App, String),
}

pub enum Sheet {
    Add { host: String, folder: TextEdit, title: Box<TextEdit> },
    Rename { project: String, name: TextEdit },
    Lead { project: String, checkout: String, surface: &'static str, name: TextEdit },
    Broadcast { project: String, text: TextEdit, key: String, sent: Option<String>, unknown: bool },
}

pub struct State {
    pub tiles: Tiles,
    menu: Option<(String, Option<PointerPress>)>,
    archived_menu: bool,
    sheet: Option<Sheet>,
    sheet_id: u64,
    picking: Option<Pick>,
    saving: bool,
    error: Option<String>,
    confirm: Option<(Confirm, Job, Option<u64>)>,
    seen_reads: Option<u64>,
    pub lead_drafts: HashMap<String, TextEdit>,
    sending_to: HashSet<String>,
    pub keys: feed::shelf::Keys,
    recent: feed::shelf::Recent,
    more: ComboboxState,
    more_keys: Vec<String>,
    shortcut_menu: bool,
    hosts: Vec<Host>,
    folders: HashMap<String, Vec<String>>,
    cleaning: HashSet<String>,
    kept: HashMap<String, String>,
    behind: Vec<String>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Default for State {
    fn default() -> State {
        let (tx, rx) = channel();
        State {
            tiles: Tiles::default(),
            menu: None,
            archived_menu: false,
            sheet: None,
            sheet_id: 0,
            picking: None,
            saving: false,
            error: None,
            confirm: None,
            seen_reads: None,
            lead_drafts: HashMap::new(),
            sending_to: HashSet::new(),
            keys: Default::default(),
            recent: Default::default(),
            more: ComboboxState::default(),
            more_keys: Vec::new(),
            shortcut_menu: false,
            hosts: Vec::new(),
            folders: HashMap::new(),
            cleaning: HashSet::new(),
            kept: HashMap::new(),
            behind: Vec::new(),
            tx,
            rx,
        }
    }
}

pub fn listed(s: &App) -> Vec<&crate::over::Project> {
    let mut list: Vec<&crate::over::Project> = s.ov.d.projects.iter().collect();
    s.ov.projects.tiles.arrangement.sort(&mut list, |p| p.key.as_str(), |p| p.name.as_str());
    list
}

fn arranged(s: &App) -> Vec<String> {
    listed(s).into_iter().map(|p| p.key.clone()).collect()
}

fn record<'a>(s: &'a App, key: &str) -> Option<&'a ProjectRecord> {
    s.ov.d.record(key)
}

fn run(s: &mut App, job: Job, from_sheet: Option<u64>) {
    let Some(client) = s.client.clone() else {
        s.ov.notice = Some("Fixture mode: not sent".into());
        return;
    };
    if let Job::Clean { session, .. } = &job {
        if !s.ov.projects.cleaning.insert(session.clone()) {
            return;
        }
        s.ov.projects.kept.remove(session);
    }
    if let Job::Message { project, .. } = &job
        && !s.ov.projects.sending_to.insert(project.clone())
    {
        return;
    }
    if from_sheet.is_some() {
        s.ov.projects.saving = true;
        s.ov.projects.error = None;
    }
    let tx = s.ov.projects.tx.clone();
    std::thread::spawn(move || {
        let result = job.run(&client);
        let _ = tx.send(Done::Changed(job, from_sheet, result));
    });
}

fn ask(s: &mut App, confirm: Confirm, job: Job, from_sheet: Option<u64>) {
    s.ov.projects.menu = None;
    s.ov.projects.confirm = Some((confirm, job, from_sheet));
}

fn change_tiles(s: &mut App, change: TileChange) {
    if s.client.is_some() && !s.ov.projects.tiles.heard() {
        s.ov.notice = Some("Agenthail hasn't sent the project order yet; this change is sent once it does.".into());
    }
    let arranged = arranged(s);
    if let Some(order) = s.ov.projects.tiles.change(&change, &arranged) {
        send_tiles(s, order);
    }
}

fn send_tiles(s: &mut App, order: TileOrder) {
    let Some(client) = s.client.clone() else {
        let _ = s.ov.projects.tiles.answered(TileReply::Saved(order));
        return;
    };
    let tx = s.ov.projects.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Done::Tiles(client.put_tiles(&order)));
    });
}

fn choose(s: &mut App, key: &str, item: Item, tx: &mut Tx) {
    s.ov.projects.menu = None;
    let Some(p) = record(s, key).cloned() else { return };
    let name = p.name().to_string();
    match item {
        Item::NewConversation { host, folder } => crate::ui::new_session::open(s, crate::ui::new_session::Prefill { host, folder }, tx),
        Item::Rename => open_sheet(s, Sheet::Rename { project: p.id.clone(), name: focused(&name) }),
        Item::Message => open_sheet(s, Sheet::Broadcast { project: p.id.clone(), text: focused(""), key: String::new(), sent: None, unknown: false }),
        Item::Lead { .. } => {
            let first = p.lead_places().first().map(|c| c.key()).unwrap_or_default();
            open_sheet(s, Sheet::Lead { project: p.id.clone(), checkout: first, surface: "claude", name: focused("") });
        }
        Item::ClearLead => ask(s, projects::confirm_clear_lead(&name), Job::ClearLead { project: p.id.clone(), name }, None),
        Item::Pin(on) => change_tiles(s, TileChange::Pin(p.id.clone(), on)),
        Item::Earlier => change_tiles(s, TileChange::Step(p.id.clone(), -1)),
        Item::Later => change_tiles(s, TileChange::Step(p.id.clone(), 1)),
        Item::Tools { off } => run(s, Job::Tools { project: p.id.clone(), name, on: off }, None),
        Item::Archive(true) => ask(s, projects::confirm_archive(&name), Job::Archive { project: p.id.clone(), name, archived: true }, None),
        Item::Archive(false) => run(s, Job::Archive { project: p.id.clone(), name, archived: false }, None),
        Item::Remove { project_id, place } => ask(s, projects::confirm_remove(&name, &place), Job::Remove { project: project_id }, None),
    }
}

fn focused(value: &str) -> TextEdit {
    let mut edit = TextEdit::new(value);
    edit.focused = true;
    edit
}

fn open_sheet(s: &mut App, sheet: Sheet) {
    s.composer.focused = false;
    s.ov.projects.menu = None;
    s.ov.projects.archived_menu = false;
    s.ov.projects.error = None;
    s.ov.projects.saving = false;
    s.ov.projects.picking = None;
    let adding = matches!(sheet, Sheet::Add { .. });
    s.ov.projects.sheet = Some(sheet);
    s.ov.projects.sheet_id += 1;
    if adding {
        load_hosts(s);
        load_folders(s, "");
    }
}

pub fn add(s: &mut App) {
    open_sheet(s, Sheet::Add { host: String::new(), folder: focused(""), title: Box::new(TextEdit::new("")) });
}

pub fn set_lead(s: &mut App, key: &str, tx: &mut Tx) {
    choose(s, key, Item::Lead { change: false }, tx);
}

pub fn message_lead(s: &mut App, key: &str) {
    let text = s.ov.projects.lead_drafts.get(key).map(|t| t.text.trim().to_string()).unwrap_or_default();
    let Some(p) = s.ov.d.project(key) else { return };
    if text.is_empty() || s.ov.projects.sending_to.contains(key) {
        return;
    }
    let lead = p.lead_name.clone();
    run(s, Job::Message { project: key.to_string(), lead, text }, None);
}

pub fn lead_draft<'a>(s: &'a mut App, key: &str) -> &'a mut TextEdit {
    s.ov.projects.lead_drafts.entry(key.to_string()).or_insert_with(|| TextEdit::new(""))
}

pub fn messaging(s: &App, key: &str) -> bool {
    s.ov.projects.sending_to.contains(key)
}

pub fn make_lead(s: &mut App, session: &str) {
    run(s, Job::SetLead { session: session.to_string(), replace: false }, None);
}

pub fn leads(s: &App, session: &str) -> bool {
    s.ov.d.records.iter().any(|p| p.coordinators.iter().any(|c| projects::lead_session_id(c).as_deref() == Some(session)))
}

fn load_hosts(s: &mut App) {
    let Some(client) = s.client.clone() else { return };
    let tx = s.ov.projects.tx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Done::Hosts(client.hosts().map_err(|e| e.to_string())));
    });
}

fn load_folders(s: &mut App, host: &str) {
    let Some(client) = s.client.clone() else { return };
    if s.ov.projects.folders.contains_key(host) {
        return;
    }
    let (tx, host) = (s.ov.projects.tx.clone(), host.to_string());
    std::thread::spawn(move || {
        let Ok(options) = client.session_options(&host) else { return };
        let mut seen = HashSet::new();
        let folders = options.projects.into_iter().map(|p| p.root_path).chain(options.folders).filter(|f| seen.insert(f.clone())).collect();
        let _ = tx.send(Done::Folders(host, folders));
    });
}

fn close_sheet(s: &mut App) {
    let id = s.ov.projects.sheet_id;
    if s.ov.projects.confirm.as_ref().is_some_and(|(_, _, from)| *from == Some(id)) {
        s.ov.projects.confirm = None;
    }
    s.ov.projects.sheet = None;
    s.ov.projects.picking = None;
    s.ov.projects.error = None;
    s.ov.projects.saving = false;
}

fn sheet_job(s: &App) -> Option<Job> {
    match s.ov.projects.sheet.as_ref()? {
        Sheet::Broadcast { project, text, key, sent: None, .. } => {
            let names = s.ov.d.sessions.iter().map(|x| (x.id.clone(), s.ov.d.title(x))).collect();
            (!text.text.trim().is_empty()).then(|| Job::Broadcast { project: project.clone(), text: text.text.clone(), key: key.clone(), names })
        }
        Sheet::Broadcast { .. } => None,
        Sheet::Add { host, folder, title } => {
            let path = folder.text.trim();
            (!path.is_empty()).then(|| Job::Add { path: path.to_string(), title: title.text.trim().to_string(), host: host.clone() })
        }
        Sheet::Rename { project, name } => {
            let current = record(s, project).map(|p| p.name().to_string()).unwrap_or_default();
            projects::rename_problem(&name.text, &current).is_none().then(|| Job::Rename { project: project.clone(), title: name.text.trim().to_string() })
        }
        Sheet::Lead { project, checkout, surface, name } => {
            let p = record(s, project)?;
            let c = p.lead_place(checkout)?;
            Some(Job::StartLead { surface: surface.to_string(), folder: c.root_path.clone(), host: c.host.target().to_string(), name: name.text.trim().trim_start_matches('@').to_string(), project: p.name().to_string(), replace: false })
        }
    }
}

fn save(s: &mut App) {
    if s.ov.projects.saving {
        return;
    }
    if let Some(Sheet::Broadcast { key, unknown, .. }) = s.ov.projects.sheet.as_mut()
        && (key.is_empty() || *unknown)
    {
        *key = feed::catalog::request_key();
        *unknown = false;
    }
    if let Some(job) = sheet_job(s) {
        let id = s.ov.projects.sheet_id;
        run(s, job, Some(id));
    }
}

#[cfg(test)]
pub fn settle(s: &mut App, job: Job, result: Result<Settled, RespondError>) {
    settled(s, job, None, result);
}

fn settled(s: &mut App, job: Job, from_sheet: Option<u64>, result: Result<Settled, RespondError>) {
    let sheet_open = from_sheet.is_some_and(|id| id == s.ov.projects.sheet_id) && s.ov.projects.sheet.is_some();
    if sheet_open {
        s.ov.projects.saving = false;
    }
    if let Job::Clean { session, .. } = &job {
        s.ov.projects.cleaning.remove(session);
        crate::over::worktrees::changed(s);
    }
    if let Job::Message { project, text, .. } = &job {
        s.ov.projects.sending_to.remove(project);
        if result.as_ref().is_ok_and(|r| !r.held) && s.ov.projects.lead_drafts.get(project).is_some_and(|d| d.text.trim() == text) {
            s.ov.projects.lead_drafts.remove(project);
        }
    }
    let about = match &job {
        Job::SetLead { session, .. } | Job::Clean { session, .. } => Some(session.clone()),
        _ => None,
    };
    let tell = move |s: &mut App, message: String| match &about {
        Some(session) => crate::over::say_on(s, session, message),
        None => s.ov.notice = Some(message),
    };
    match result {
        Ok(Settled { note: message, held: kept }) => {
            crate::ask_overview(s, crate::Ask::Refresh);
            if let Job::Clean { session, .. } = &job
                && kept
            {
                s.ov.projects.kept.insert(session.clone(), message.clone());
            }
            if let (true, Job::Broadcast { .. }, Some(Sheet::Broadcast { text, sent, .. })) = (sheet_open, &job, s.ov.projects.sheet.as_mut()) {
                *text = TextEdit::new("");
                *sent = Some(message);
                return;
            }
            if sheet_open {
                close_sheet(s);
            }
            tell(s, message);
        }
        Err(error) if projects::needs_replace(&error) && job.replacing().is_some() && (from_sheet.is_none() || sheet_open) => {
            let again = job.replacing().unwrap_or(job);
            s.ov.projects.confirm = Some((projects::confirm_replace(&error), again, from_sheet));
        }
        Err(error) => {
            if let (true, Job::Broadcast { .. }, Some(Sheet::Broadcast { unknown, .. })) = (sheet_open, &job, s.ov.projects.sheet.as_mut()) {
                *unknown = error.outcome_unknown();
            }
            let message = if error.outcome_unknown() {
                feed::catalog::unknown_outcome(&error.message)
            } else if error.code == "project_active" {
                error.message.clone()
            } else if error.code == "no_members" {
                "No conversation in this project can take a message right now.".to_string()
            } else if error.code == "partial" {
                format!("{} was only partly done. {}.", job.what(), error.message)
            } else if error.maybe_delivered { format!("{} may have gone through anyway: {}. Check before trying again.", job.what(), error.message) } else { format!("{} didn't work: {}", job.what(), error.message) };
            if let Job::Clean { session, .. } = &job {
                s.ov.projects.kept.insert(session.clone(), message.clone());
            }
            if sheet_open {
                s.ov.projects.error = Some(message);
            } else {
                tell(s, message);
            }
        }
    }
}

pub fn catch_up(s: &mut App) {
    let behind = projects::behind(&s.ov.d.records, &s.sessions);
    if behind != s.ov.projects.behind {
        if !behind.is_empty() {
            crate::ask_overview(s, crate::Ask::Refresh);
        }
        s.ov.projects.behind = behind;
    }
}

pub fn drain(s: &mut App) -> bool {
    let mut changed = false;
    if let crate::Screen::Project(key) = &s.screen
        && s.ov.d.project(key).is_none()
    {
        let notice = s.ov.notice.take();
        crate::link::keeping(s, |s| crate::over::nav::redirect(s, |s| crate::over::go(s, crate::Screen::Now)));
        s.ov.notice = notice;
        changed = true;
    }
    let gone = match &s.ov.projects.sheet {
        Some(Sheet::Rename { project, .. } | Sheet::Lead { project, .. } | Sheet::Broadcast { project, .. }) => s.ov.d.record(project).is_none(),
        _ => false,
    };
    if gone {
        close_sheet(s);
        s.ov.notice = Some("That project is no longer listed, so the sheet was closed.".into());
        changed = true;
    }
    let started: Vec<(String, String)> = s.ov.projects.lead_drafts.keys().filter(|key| !s.ov.projects.sending_to.contains(*key)).filter_map(|key| Some((key.clone(), s.ov.d.project(key)?.lead.clone()?))).collect();
    for (key, lead) in started {
        if let Some(draft) = s.ov.projects.lead_drafts.remove(&key)
            && !draft.text.trim().is_empty()
        {
            let held = if s.composer_for.as_deref() == Some(lead.as_str()) { s.composer.text.clone() } else { s.drafts.get(&lead).to_string() };
            let text = if held.trim().is_empty() { draft.text.clone() } else { format!("{}\n{}", held.trim_end(), draft.text) };
            s.drafts.set(&lead, &text);
            if s.composer_for.as_deref() == Some(lead.as_str()) {
                s.composer = TextEdit::new(text.as_str());
            }
        }
        changed = true;
    }
    changed |= keep_recent(s);
    let remote = s.ov.d.tile_order.clone().or_else(|| s.client.is_none().then(TileOrder::default));
    let reads = s.ov.live.reads();
    let fresh = s.ov.projects.seen_reads != Some(reads);
    s.ov.projects.seen_reads = Some(reads);
    if let Some(order) = s.ov.projects.tiles.poll(remote.as_ref(), fresh) {
        send_tiles(s, order);
        changed = true;
    }
    if let Some((key, _)) = &s.ov.projects.menu
        && s.ov.d.record(key).is_none()
    {
        s.ov.projects.menu = None;
        changed = true;
    }
    while let Ok(done) = s.ov.projects.rx.try_recv() {
        changed = true;
        match done {
            Done::Changed(job, from_sheet, result) => settled(s, job, from_sheet, result),
            Done::Tiles(reply) => {
                if let Some(order) = s.ov.projects.tiles.answered(reply) {
                    send_tiles(s, order);
                }
                if let Some(error) = s.ov.projects.tiles.error.take() {
                    s.ov.notice = Some(error);
                }
            }
            Done::Hosts(Ok(hosts)) => s.ov.projects.hosts = hosts.into_iter().filter(Host::available).collect(),
            Done::Hosts(Err(_)) => s.ov.projects.hosts.clear(),
            Done::Folders(host, folders) => {
                s.ov.projects.folders.insert(host, folders);
            }
        }
    }
    changed
}

pub fn open_menu(s: &mut App, key: &str, at: Option<PointerPress>) {
    s.ov.projects.archived_menu = false;
    s.ov.projects.more.close();
    s.ov.projects.shortcut_menu = false;
    s.ov.projects.menu = match &s.ov.projects.menu {
        Some((k, None)) if k == key && at.is_none() => None,
        _ => Some((key.to_string(), at)),
    };
}

pub fn menu_button(key: &str, k: &Kit) -> El {
    let key = key.to_string();
    IconButton::new(&crate::icons::MORE)
        .variant(IconButtonVariant::Ghost)
        .label("Project actions")
        .on_press(move |s: &mut App| open_menu(s, &key, None))
        .build(k)
        .key("project-menu-trigger")
}

fn entry_item(key: &str, entry: Entry) -> MenuItem {
    let key = key.to_string();
    let item = entry.item.clone();
    let mut m = MenuItem::new(entry.label).key(match &entry.item {
        Item::NewConversation { host, .. } => format!("project-new-conversation-{host}"),
        Item::Remove { project_id, .. } => format!("project-remove-{project_id}"),
        item => format!("project-{}", item.key()),
    }).disabled(!entry.enabled);
    if let Some(note) = entry.note {
        m = m.description(note);
    }
    m.on_select_tx(move |s: &mut App, tx: &mut Tx| choose(s, &key, item.clone(), tx))
}

fn project_menu(s: &App, key: &str, at: Option<PointerPress>, layer: &mut Vec<El>, k: &Kit) {
    let Some(p) = record(s, key) else { return };
    let mut m = Menu::new("project-menu").open(true).min_width(240.0).on_close(|s: &mut App| s.ov.projects.menu = None);
    m = match at {
        Some(p) => m.at(p.x, p.y),
        None => m.placement(Placement::BottomEnd),
    };
    let decisions = !p.archived && s.ov.d.project(key).is_some();
    if decisions {
        let key = key.to_string();
        m = m.item(MenuItem::new("Open Decisions").shortcut("⌘⇧D").key("project-open-decisions").on_select(move |s: &mut App| {
            s.ov.projects.menu = None;
            crate::over::go(s, crate::Screen::Decisions(key.clone()));
        }));
    }
    for (i, group) in projects::entries(p, &s.ov.projects.tiles.arrangement, &arranged(s)).into_iter().enumerate() {
        if i > 0 || decisions {
            m = m.separator();
        }
        for entry in group {
            m = m.item(entry_item(key, entry));
        }
    }
    if !p.archived && s.ov.d.project(key).is_some() {
        m = m.separator();
        for item in shortcut_items(s, key) {
            m = m.item(item);
        }
    }
    let _ = m.build(k, layer);
}

fn shortcut_items(s: &App, key: &str) -> Vec<MenuItem> {
    let keys = &s.ov.projects.keys;
    let free = keys.free(|p| s.ov.d.project(p).is_some());
    let slots = free
        .iter()
        .map(|n| {
            let (key, n) = (key.to_string(), *n);
            MenuEntry::item(MenuItem::new(format!("⌃{n}")).key(format!("project-shortcut-{n}")).on_select(move |s: &mut App| set_shortcut(s, &key, Some(n))))
        })
        .collect();
    let mut out = vec![
        MenuItem::new(if keys.of(key).is_some() { "Change Shortcut" } else { "Set Shortcut" })
            .key("project-set-shortcut")
            .disabled(free.is_empty())
            .submenu(slots, s.ov.projects.shortcut_menu)
            .on_submenu(|s: &mut App, open| s.ov.projects.shortcut_menu = open),
    ];
    if let Some(n) = keys.of(key) {
        let key = key.to_string();
        out.push(MenuItem::new("Remove Shortcut").shortcut(format!("⌃{n}")).key("project-remove-shortcut").on_select(move |s: &mut App| set_shortcut(s, &key, None)));
    }
    out
}

fn set_shortcut(s: &mut App, key: &str, slot: Option<u8>) {
    s.ov.projects.menu = None;
    s.ov.projects.shortcut_menu = false;
    match slot {
        Some(n) => {
            let listed: HashSet<String> = s.ov.d.projects.iter().map(|p| p.key.clone()).collect();
            s.ov.projects.keys.set(key, n, |p| listed.contains(p));
        }
        None => {
            s.ov.projects.keys.remove(key);
        }
    }
}

pub fn go_to_shortcut(s: &mut App, slot: u8) -> bool {
    let Some(key) = s.ov.projects.keys.project(slot).filter(|k| s.ov.d.project(k).is_some()).map(str::to_string) else { return false };
    crate::over::go(s, crate::Screen::Project(key));
    true
}

pub fn toggle_pin(s: &mut App, key: &str) {
    if s.ov.d.project(key).is_none() {
        return;
    }
    let on = !s.ov.projects.tiles.arrangement.pinned.contains(key);
    change_tiles(s, TileChange::Pin(key.to_string(), on));
    s.ov.notice = Some(format!("{} {}", if on { "Pinned" } else { "Unpinned" }, s.ov.d.project_name(key)));
}

fn keep_recent(s: &mut App) -> bool {
    let at = s.ov.d.shown;
    let day = at.to_offset(crate::ui::session_ops::offset(at)).date();
    let listed: Vec<feed::shelf::Shelved> = s.ov.d.projects.iter().map(|p| feed::shelf::Shelved { key: &p.key, last_active: &p.last_active }).collect();
    let before = s.ov.projects.recent.clone();
    s.ov.projects.recent.keep_up(day, &listed, crate::hotkey::any_focused());
    s.ov.projects.recent != before
}

pub fn shelf(s: &App, except: Option<&str>, always: impl Fn(&str) -> bool) -> feed::shelf::Shelf {
    let listed: Vec<feed::shelf::Shelved> = listed(s).into_iter().filter(|p| except != Some(p.key.as_str())).map(|p| feed::shelf::Shelved { key: &p.key, last_active: &p.last_active }).collect();
    feed::shelf::shelf(&listed, &s.ov.projects.tiles.arrangement.pinned, &s.ov.projects.recent, always)
}

pub fn archived(s: &App) -> Vec<&ProjectRecord> {
    let mut list: Vec<&ProjectRecord> = s.ov.d.records.iter().filter(|p| p.archived).collect();
    list.sort_by_key(|p| p.name().to_lowercase());
    list
}

fn more_menu(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let options: Vec<ComboboxOption> = s.ov.projects.more_keys.iter().filter_map(|key| s.ov.d.project(key)).map(|p| ComboboxOption::new(p.key.clone(), p.name.clone())).collect();
    let _ = Combobox::new("more-projects", &s.ov.projects.more, &options, |s: &mut App| &mut s.ov.projects.more)
        .label("More projects")
        .search_placeholder("Filter projects")
        .empty_message("No project matches")
        .width(k.text_size(260.0))
        .max_height(k.text_size(320.0))
        .on_choose(|s: &mut App, key: &str, _| crate::over::go(s, crate::Screen::Project(key.to_string())))
        .build(k, layer);
}

fn toggle_more(s: &mut App, keys: Vec<String>) {
    s.ov.projects.menu = None;
    s.ov.projects.archived_menu = false;
    if !s.ov.projects.more.is_open() {
        s.ov.projects.more_keys = keys;
    }
    s.ov.projects.more.step(ComboboxEvent::Toggle { current: None });
}

pub fn open_archived(s: &mut App) {
    s.ov.projects.menu = None;
    s.ov.projects.more.close();
    s.ov.projects.archived_menu = !s.ov.projects.archived_menu;
}

fn archived_menu(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let mut m = Menu::new("archived-projects").open(true).min_width(240.0).placement(Placement::BottomStart).group_label("Archived projects").on_close(|s: &mut App| s.ov.projects.archived_menu = false);
    for p in archived(s) {
        let (id, name) = (p.id.clone(), p.name().to_string());
        m = m.item(MenuItem::new(format!("Unarchive {name}")).on_select(move |s: &mut App| {
            s.ov.projects.archived_menu = false;
            run(s, Job::Archive { project: id.clone(), name: name.clone(), archived: false }, None);
        }));
    }
    let _ = m.build(k, layer);
}

pub fn sidebar_parts<'a>(s: &App, hidden: Vec<String>, k: &'a Kit) -> Vec<crate::over::rows::Part<'a>> {
    use crate::over::rows::Part;
    let mut rows = Vec::new();
    if !hidden.is_empty() {
        rows.push(Part::row("more-projects-trigger", crate::over::rows::hash(&hidden), move || {
            let count = hidden.len();
            rune_kit::SidebarRow::new("More projects")
                .icon(&crate::icons::MORE)
                .height(k.text_size(30.0))
                .detail(count.to_string())
                .on_select(move |s: &mut App, _| toggle_more(s, hidden.clone()))
                .build(k)
                .key("more-projects-trigger")
        }));
    }
    rows.push(Part::row("add-project", (), move || rune_kit::SidebarRow::new("Add project…").icon(&icons::PLUS).height(k.text_size(30.0)).on_select(|s: &mut App, _| add(s)).build(k).key("add-project")));
    let count = archived(s).len();
    if count > 0 {
        rows.push(Part::row("archived-projects-trigger", count, move || {
            rune_kit::SidebarRow::new("Archived projects")
                .icon(&crate::icons::INBOX)
                .height(k.text_size(30.0))
                .detail(count.to_string())
                .on_select(|s: &mut App, _| open_archived(s))
                .build(k)
                .key("archived-projects-trigger")
        }));
    }
    rows
}

fn line_input(edit: &TextEdit, key: &'static str, label: &str, pick: fn(&mut Sheet) -> Option<&mut TextEdit>, k: &Kit) -> El {
    text_input(edit, k.text(BODY))
        .single_line()
        .key(key)
        .label(label.to_string())
        .w_full()
        .px(10.0)
        .py(7.0)
        .radius(8.0)
        .fill(crate::theme::hover())
        .border(1.0, crate::theme::line())
        .color(strong(k))
        .placeholder(label.to_string(), weak(k))
        .on_edit(move |s: &mut App| match s.ov.projects.sheet.as_mut().and_then(pick) {
            Some(edit) => edit,
            None => &mut s.composer,
        })
        .on_submit(|s: &mut App, _: &mut Tx| save(s))
}

fn field(name: &str, control: El, k: &Kit) -> El {
    col().w_full().gap(5.0).child(text(name.to_string()).font(k.text(META)).color(weak(k))).child(control)
}

fn select(Picker { key, pick, placeholder, on }: Picker, choices: Vec<(String, String)>, current: &str, open: Option<Pick>, popups: &mut Vec<El>, k: &Kit) -> El {
    let labels: Vec<&str> = choices.iter().map(|(label, _)| label.as_str()).collect();
    let values = choices.clone();
    Select::new(key, &labels)
        .appearance(SelectAppearance::Field)
        .width(400.0)
        .current(choices.iter().find(|(_, v)| v == current).map(|(l, _)| l.as_str()))
        .placeholder(placeholder)
        .open(open == Some(pick))
        .on_toggle(move |s: &mut App| s.ov.projects.picking = if s.ov.projects.picking == Some(pick) { None } else { Some(pick) })
        .on_close(|s: &mut App| s.ov.projects.picking = None)
        .on_choose(move |s: &mut App, label: &str, _: &mut Tx| {
            s.ov.projects.picking = None;
            if let Some((_, v)) = values.iter().find(|(l, _)| l == label) {
                on(s, v.clone());
            }
        })
        .build(k, popups)
}

fn pick_host(s: &mut App, host: String) {
    if let Some(Sheet::Add { host: h, .. }) = s.ov.projects.sheet.as_mut() {
        *h = host.clone();
    }
    load_folders(s, &host);
}

fn pick_recent(s: &mut App, folder: String) {
    if let Some(Sheet::Add { folder: f, .. }) = s.ov.projects.sheet.as_mut() {
        *f = TextEdit::new(folder.as_str());
    }
}

fn pick_checkout(s: &mut App, id: String) {
    if let Some(Sheet::Lead { checkout, .. }) = s.ov.projects.sheet.as_mut() {
        *checkout = id;
    }
}

fn buttons(s: &App, label: &str, can_save: bool, k: &Kit) -> El {
    let saving = s.ov.projects.saving;
    row()
        .w_full()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).disabled(locked(s)).on_press(close_sheet).build(k).key("project-sheet-cancel"))
        .child(
            Button::new(if saving { if label == "Send" { "Sending…" } else { "Saving…" } } else { label })
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Small)
                .disabled(saving || !can_save)
                .on_press(save)
                .build(k)
                .key("project-sheet-save"),
        )
}

fn sheet_view(s: &App, sheet: &Sheet, layer: &mut Vec<El>, k: &Kit) {
    let mut popups = Vec::new();
    let can_save = sheet_job(s).is_some();
    let open = s.ov.projects.picking;
    let (title, note, mut body, save_label) = match sheet {
        Sheet::Broadcast { project, text, sent, unknown, .. } => {
            let name = s.ov.d.record(project).map(|p| p.name().to_string()).unwrap_or_default();
            let body = match sent {
                Some(summary) => col().w_full().child(rune::text(summary.clone()).font(k.text(META)).color(base(k)).wrap().w_full()),
                None if s.ov.projects.saving => col()
                    .w_full()
                    .min_h(100.0)
                    .px(10.0)
                    .py(7.0)
                    .radius(8.0)
                    .fill(crate::theme::hover())
                    .border(1.0, crate::theme::line())
                    .child(rune::text(text.text.clone()).font(k.text(BODY)).color(weak(k)).wrap().w_full()),
                None => col().w_full().child(
                    text_input(text, k.text(BODY))
                        .key("project-message-text")
                        .label("Message".to_string())
                        .w_full()
                        .min_h(100.0)
                        .px(10.0)
                        .py(7.0)
                        .radius(8.0)
                        .fill(crate::theme::hover())
                        .border(1.0, crate::theme::line())
                        .color(strong(k))
                        .placeholder("Message".to_string(), weak(k))
                        .on_edit(|s: &mut App| match s.ov.projects.sheet.as_mut() {
                            Some(Sheet::Broadcast { text, .. }) => text,
                            _ => &mut s.composer,
                        })
                        .on_input_change(|s: &mut App, _: &mut Tx| {
                            if let Some(Sheet::Broadcast { key, unknown, .. }) = s.ov.projects.sheet.as_mut() {
                                key.clear();
                                *unknown = false;
                            }
                        }),
                ),
            };
            (feed::project_message::prompt(&name), None, body, if sent.is_some() { "" } else if *unknown { "Send as new" } else { "Send" })
        }
        Sheet::Add { host, folder, title } => {
            let mut body = col().w_full().gap(12.0);
            if s.ov.projects.hosts.len() > 1 {
                let labels = projects::host_labels(s.ov.projects.hosts.iter().map(|h| (h.id.as_str(), h.name.as_str())));
                let choices = s.ov.projects.hosts.iter().map(|h| {
                    let name = labels.get(&h.id).cloned().unwrap_or_else(|| h.name.clone());
                    (if h.is_local() { format!("{name} · this computer") } else { name }, h.id.clone())
                }).collect();
                body = body.child(field("Computer", select(Picker { key: "project-host", pick: Pick::Host, placeholder: "This computer", on: pick_host }, choices, host, open, &mut popups, k), k));
            }
            body = body.child(field("Folder", line_input(folder, "project-folder", "Folder", |sh| if let Sheet::Add { folder, .. } = sh { Some(folder) } else { None }, k), k));
            let recent = s.ov.projects.folders.get(host).cloned().unwrap_or_default();
            if !recent.is_empty() {
                let choices = recent.into_iter().map(|f| (f.clone(), f)).collect();
                body = body.child(field("Recent", select(Picker { key: "project-recent", pick: Pick::Recent, placeholder: "Pick a recent folder…", on: pick_recent }, choices, "", open, &mut popups, k), k));
            }
            body = body.child(field("Name (optional)", line_input(title, "project-title", "Name", |sh| if let Sheet::Add { title, .. } = sh { Some(&mut **title) } else { None }, k), k));
            ("Add Project".to_string(), None, body, "Add")
        }
        Sheet::Rename { project, name } => {
            let current = record(s, project).map(|p| p.name().to_string()).unwrap_or_default();
            let mut body = col().w_full().gap(12.0).child(line_input(name, "project-name", "Name", |sh| if let Sheet::Rename { name, .. } = sh { Some(name) } else { None }, k));
            if let Some(problem) = projects::rename_problem(&name.text, &current).filter(|p| !p.is_empty()) {
                body = body.child(text(problem.to_string()).font(k.text(META)).color(crate::theme::fail()));
            }
            (format!("Rename {current}"), Some("The name applies on every computer where this project was added.".to_string()), body, "Save")
        }
        Sheet::Lead { project, checkout, surface, name } => {
            let Some(p) = record(s, project) else { return };
            let places = p.lead_places();
            let mut body = col().w_full().gap(12.0);
            if let [only] = places.as_slice() {
                body = body.child(field("Starts on", text(format!("{}: {}", only.host.name, only.root_path)).font(k.text(META)).color(base(k)).wrap().w_full(), k));
            }
            if places.len() > 1 {
                let labels = projects::host_labels(p.checkouts.iter().map(|c| (c.host.id.as_str(), c.host.name.as_str())));
                let choices = places.iter().map(|c| (format!("{}: {}", labels.get(&c.host.id).cloned().unwrap_or_else(|| c.host.name.clone()), c.root_path), c.key())).collect();
                body = body.child(field("Checkout", select(Picker { key: "lead-checkout", pick: Pick::Checkout, placeholder: "Choose…", on: pick_checkout }, choices, checkout, open, &mut popups, k), k));
            }
            let at = SURFACES.iter().position(|(id, _)| id == surface);
            let agents = SegmentedControl::new(&SURFACES.map(|(_, l)| l), at)
                .label("Agent")
                .fit()
                .on_pick(|s: &mut App, i, _| {
                    if let Some(Sheet::Lead { surface, .. }) = s.ov.projects.sheet.as_mut() {
                        *surface = SURFACES[i].0;
                    }
                })
                .build(k);
            body = body.child(field("Agent", agents, k)).child(field("Name (optional)", line_input(name, "lead-name", "Name", |sh| if let Sheet::Lead { name, .. } = sh { Some(name) } else { None }, k), k));
            if places.is_empty() {
                body = body.child(text("No computer with this project is connected.".to_string()).font(k.text(META)).color(crate::theme::fail()).wrap().w_full());
            }
            (format!("Lead of {}", p.name()), Some(p.lead_note()), body, "Start Lead")
        }
    };
    if let Some(error) = &s.ov.projects.error {
        body = body.child(text(error.clone()).font(k.text(META)).color(crate::theme::fail()).wrap().w_full());
    }
    let mut dialog = Dialog::new("project-sheet", title).open(true).fit().width(440.0).on_close(|s: &mut App| {
        if !locked(s) {
            close_sheet(s);
        }
    });
    if let Some(note) = note {
        dialog = dialog.description(note);
    }
    let actions = if save_label.is_empty() {
        row().w_full().child(el().grow(1.0)).child(Button::new("Done").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).on_press(close_sheet).build(k).key("project-sheet-done"))
    } else {
        buttons(s, save_label, can_save, k)
    };
    dialog.child(col().w_full().gap(14.0).px(16.0).pb(16.0).child(body).child(actions)).build(k, layer);
    layer.extend(popups);
}

fn confirm_view(c: &Confirm, layer: &mut Vec<El>, k: &Kit) {
    let buttons = row()
        .w_full()
        .gap(8.0)
        .px(16.0)
        .pb(16.0)
        .child(el().grow(1.0))
        .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut App| s.ov.projects.confirm = None).build(k).key("project-confirm-cancel"))
        .child(
            Button::new(c.action)
                .variant(ButtonVariant::Danger)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| {
                    if let Some((_, job, from_sheet)) = s.ov.projects.confirm.take() {
                        run(s, job, from_sheet);
                    }
                })
                .build(k)
                .key("project-confirm-go"),
        );
    Dialog::new("project-confirm", format!("{}?", c.action)).description(c.message.clone()).open(true).fit().width(420.0).on_close(|s: &mut App| s.ov.projects.confirm = None).child(buttons).build(k, layer);
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    if let Some((key, at)) = &s.ov.projects.menu {
        project_menu(s, key, *at, layer, k);
    }
    if s.ov.projects.archived_menu {
        archived_menu(s, layer, k);
    }
    if s.ov.projects.more.is_open() {
        more_menu(s, layer, k);
    }
    if let Some(sheet) = &s.ov.projects.sheet {
        sheet_view(s, sheet, layer, k);
    }
    if let Some((c, ..)) = &s.ov.projects.confirm {
        confirm_view(c, layer, k);
    }
}

pub fn open(s: &App) -> bool {
    s.ov.projects.sheet.is_some() || s.ov.projects.confirm.is_some()
}

pub fn covering(s: &App) -> bool {
    let p = &s.ov.projects;
    open(s) || p.menu.is_some() || p.archived_menu || p.more.is_open()
}

fn locked(s: &App) -> bool {
    s.ov.projects.saving && matches!(s.ov.projects.sheet, Some(Sheet::Broadcast { .. }))
}

pub fn close_top(s: &mut App) {
    if s.ov.projects.picking.take().is_some() || s.ov.projects.confirm.take().is_some() || locked(s) {
        return;
    }
    close_sheet(s);
}

fn settled_row(s: &App, x: &feed::catalog::Session, w: &Worktree, k: &Kit) -> El {
    let id = x.id.clone();
    let cleaning = s.ov.projects.cleaning.contains(&id);
    let title = ui::short_title(&s.ov.d.title(x), 30);
    let ago = s.ov.d.ago(&x.last_active);
    let kept = s.ov.projects.kept.get(&id).cloned();
    let shows = (&id, cleaning, &title, &ago, &kept, format!("{w:?}"));
    crate::over::rows::memo(format!("worktree-{id}"), shows, || settled_card(id.clone(), cleaning, &title, &ago, kept.as_deref(), w, k))
}

fn settled_card(id: String, cleaning: bool, title: &str, ago: &str, kept: Option<&str>, w: &Worktree, k: &Kit) -> El {
    let mut c = col()
        .key(format!("worktree-{id}"))
        .w_full()
        .gap(6.0)
        .padding(10.0)
        .radius(10.0)
        .fill(k.c.surface_base)
        .border(1.0, ui::edge())
        .child(row().w_full().gap(8.0).items_center().child(text(title.to_string()).font(k.text(META)).color(strong(k)).truncate().shrink()).child(ui::spacer()).child(text(ago.to_string()).font(k.text(META)).color(weak(k))))
        .child(text(w.name().to_string()).font(k.text(META)).color(base(k)).truncate());
    let offer = w.offer();
    if let Some(h) = &w.hint {
        c = c.child(text(h.reason.clone()).font(k.text(META)).color(weak(k)).wrap());
        if !h.command.is_empty() {
            c = c.child(text(h.command.clone()).font(k.text(META)).color(base(k)).wrap());
        }
    }
    if offer == Offer::Remove {
        c = c.child(text("Remove deletes its folder and branch if nothing in them would be lost.".to_string()).font(k.text(META)).color(weak(k)).wrap());
    }
    if let Some(note) = kept {
        c = c.child(text(note.to_string()).font(k.text(META)).color(ui::needs_color(k)).wrap());
    }
    let button = |label: &str, key: String, job: Job, confirm: Confirm| {
        Button::new(if cleaning { "Removing…" } else { label })
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .disabled(cleaning)
            .on_press(move |s: &mut App| ask(s, confirm.clone(), job.clone(), None))
            .build(k)
            .key(key)
    };
    let clean = Job::Clean { session: id.clone(), ignored: Vec::new() };
    let mut actions = row().gap(6.0).items_center();
    actions = match &offer {
        Offer::Remove => actions.child(button("Remove…", format!("worktree-{id}-remove"), clean, projects::confirm_worktree(w))),
        Offer::Check | Offer::Ignored(_) => actions.child(button("Check again…", format!("worktree-{id}-check"), clean, projects::confirm_worktree(w))),
    };
    if let Offer::Ignored(paths) = &offer {
        actions = actions.child(button("Remove anyway…", format!("worktree-{id}-ignored"), Job::Clean { session: id.clone(), ignored: paths.clone() }, projects::confirm_ignored(w, paths)));
    }
    c.child(actions)
}

pub fn worktrees(s: &App, key: &str, k: &Kit) -> Option<El> {
    let rows = projects::settled_rows(&s.ov.d.sessions, crate::over::worktrees::archived(s, key), key);
    let failed = crate::over::worktrees::error(s, key);
    if rows.is_empty() && failed.is_none() {
        return None;
    }
    let mut c = col().w_full().gap(8.0).child(ui::section_head("Worktrees", Some(rows.len()), Some(ui::section_note("left behind", k)), k));
    if let Some(error) = failed {
        let again = Button::new("Try again").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(crate::over::worktrees::changed).build(k).key("worktrees-retry");
        c = c.child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(text(format!("Couldn't read the worktrees of archived sessions: {error}")).font(k.text(META)).color(ui::needs_color(k)).wrap().grow(1.0).min_w(0.0))
                .child(again),
        );
    }
    for (x, w) in &rows {
        c = c.child(settled_row(s, x, w, k));
    }
    Some(c)
}
