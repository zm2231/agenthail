use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use feed::attach::{self, FileKind, Prepared, Problem, State};
use feed::blocks::Kind;
use feed::item::{Attachment, AttachedFile, Item};
use rune::image::ImageCache;
use rune::{ClipboardContent, El, FileDialogOptions, Icon, PointerPress, SurfaceFit, Tx, Waker, col, el, icon, row, text};
use agenthail_ui::menu::{Menu, MenuItem};
use rune_kit::Kit;

use agenthail_ui::icons;
use agenthail_ui::theme::{self, META, CAPTION, fail, ink3, line, ink2, hover};
use crate::{App, Bg};

const CHIP_ROWS_SHOWN: f32 = 2.5;
const PICTURES_AT_ONCE: usize = 3;
const COPIED_FOR: Duration = Duration::from_secs(2);
const IMAGE_WIDTH: f32 = 520.0;
const IMAGE_HEIGHT: f32 = 360.0;
const PLACEHOLDER_RATIO: f32 = 220.0 / 140.0;

pub enum Done {
    Prepared(u64, Vec<Result<Prepared, Problem>>),
    Uploaded(u64, Result<attach::Upload, String>),
    Picture(String, Result<Vec<u8>, String>),
    Fetched(String, Then, Result<PathBuf, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Open,
    Reveal,
    Look,
}

pub enum Picture {
    Loading,
    Ready(rune::Image),
    Failed(String),
}

#[derive(Default)]
pub struct Sent {
    pub loading: bool,
    pub failure: Option<String>,
    pub copied: Option<Instant>,
}

#[derive(Clone)]
pub enum Target {
    Image { session: String, attachment: Attachment },
    File { session: String, item: Box<Item> },
    Path { key: String, path: String, reason: Option<String> },
}

pub struct Open {
    pub target: Target,
    pub at: PointerPress,
}

#[derive(Default)]
pub struct Attach {
    pub tray: attach::Tray,
    pub cache: Option<ImageCache>,
    pub pictures: HashMap<String, Picture>,
    pub sent: HashMap<String, Sent>,
    pub thumbs: HashMap<u64, rune::Image>,
    pub adding: HashMap<u64, (String, Vec<String>)>,
    pub stashed_jobs: HashSet<u64>,
    pub importing: Vec<feed::draft_import::File>,
    pub native_imported: bool,
    import_jobs: HashMap<u64, Vec<PathBuf>>,
    import_chips: HashMap<u64, PathBuf>,
    pub unsaved: Option<String>,
    next_job: u64,
    pub menu: Option<Open>,
    pub dropping: bool,
    pub rev: u64,
    wanted: VecDeque<(String, Attachment)>,
    fetching: usize,
    scanned: u64,
    rescan: bool,
}

thread_local! {
    static MADE: std::cell::RefCell<Option<ImageCache>> = const { std::cell::RefCell::new(None) };
}

pub fn setup(_: &mut App, waker: Waker) {
    MADE.set(Some(ImageCache::new(waker)));
}

pub fn adopt(s: &mut App) {
    if s.attach.cache.is_none() {
        s.attach.cache = MADE.take();
    }
}

fn cache_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Caches/Agenthail/SentFiles"))
}

fn cache_path(id: &str, name: &str) -> Option<PathBuf> {
    Some(cache_root()?.join(attach::folder(id)).join(attach::safe_name(name, "file")))
}

fn picture_name(a: &Attachment) -> String {
    a.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        let ext = match a.media_type.as_str() {
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => "png",
        };
        format!("image.{ext}")
    })
}

fn cached(id: &str, name: &str) -> Option<PathBuf> {
    cache_path(id, name).filter(|p| p.is_file())
}

fn keep(id: &str, name: &str, data: &[u8]) -> Result<PathBuf, String> {
    let target = cache_path(id, name).ok_or("HOME is not set")?;
    let folder = target.parent().ok_or("no cache folder")?.to_path_buf();
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let next = folder.join(format!(".{}.part", attach::safe_name(name, "file")));
    std::fs::write(&next, data).map_err(|e| e.to_string())?;
    std::fs::rename(&next, &target).map_err(|e| e.to_string())?;
    if !crate::device::mark_downloaded(&target) {
        let _ = std::fs::remove_dir_all(&folder);
        return Err("The file couldn't be marked as downloaded, so it wasn't kept.".into());
    }
    Ok(target)
}

pub fn can_attach(s: &App, id: &str) -> bool {
    crate::session(s, id).is_some_and(|x| x.capabilities.attach && !x.read_only)
}

fn target(s: &App) -> Option<String> {
    crate::over::composer_target(s).filter(|id| can_attach(s, id))
}

pub fn has(s: &App, id: &str) -> bool {
    s.attach.tray.has(id) || adding(s, id) > 0 || waiting(s, id, false) > 0
}

fn started(s: &App, path: &Path) -> bool {
    s.attach.import_jobs.values().flatten().chain(s.attach.import_chips.values()).any(|p| p == path)
}

fn waiting(s: &App, id: &str, stashed: bool) -> usize {
    s.attach.importing.iter().filter(|f| f.session == id && f.stashed == stashed && !started(s, &f.path)).count()
}

fn imported_done(s: &mut App, path: &Path) {
    s.attach.importing.retain(|f| f.path != path);
}

fn refused_import(s: &mut App, id: &str, path: &Path, error: &Problem) {
    if *error == Problem::TooMany {
        return;
    }
    s.attach.tray.add_failed(id, &file_name(path), error.message());
    imported_done(s, path);
}

pub fn adding(s: &App, id: &str) -> usize {
    s.attach.adding.iter().filter(|(job, (at, _))| at == id && !s.attach.stashed_jobs.contains(job)).count()
}

pub fn saved(s: &App) -> serde_json::Value {
    s.attach.tray.to_json_skipping(&adding_names(s, false), &importing_chips(s))
}

pub fn stashed_saved(s: &App) -> serde_json::Value {
    s.attach.tray.stashed_json_skipping(&adding_names(s, true), &importing_chips(s))
}

fn importing_chips(s: &App) -> HashSet<u64> {
    s.attach.import_chips.keys().copied().collect()
}

fn adding_names(s: &App, stashed: bool) -> Vec<(String, String)> {
    s.attach.adding.iter().filter(|(job, _)| s.attach.stashed_jobs.contains(job) == stashed && !s.attach.import_jobs.contains_key(job)).flat_map(|(_, (id, names))| names.iter().map(move |n| (id.clone(), n.clone()))).collect()
}

pub fn stashing(s: &App, id: &str) -> bool {
    s.attach.tray.has_stashed(id) || s.attach.adding.iter().any(|(job, (at, _))| at == id && s.attach.stashed_jobs.contains(job)) || waiting(s, id, true) > 0
}

pub fn swap_stash(s: &mut App, id: &str) {
    s.attach.tray.swap_stash(id);
    for file in s.attach.importing.iter_mut().filter(|f| f.session == id) {
        file.stashed = !file.stashed;
    }
    for (job, (at, _)) in &s.attach.adding {
        if at == id && !s.attach.stashed_jobs.remove(job) {
            s.attach.stashed_jobs.insert(*job);
        }
    }
}

pub fn rekey(s: &mut App, old: &str, new: &str) {
    for (id, _) in s.attach.adding.values_mut() {
        if id == old {
            *id = new.to_string();
        }
    }
    for file in s.attach.importing.iter_mut().filter(|f| f.session == old) {
        file.session = new.to_string();
    }
}

pub fn ready(s: &App, id: &str) -> Result<Vec<attach::Upload>, String> {
    if waiting(s, id, false) > 0 && !s.attach.tray.room(id, false) {
        return Err(attach::Hold::TooMany.note());
    }
    if adding(s, id) > 0 || waiting(s, id, false) > 0 {
        return Err(attach::Hold::Uploading.note());
    }
    s.attach.tray.ready(id).map_err(|hold| hold.note())
}

pub fn add_paths(s: &mut App, id: &str, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let names = paths.iter().map(|p| file_name(p)).collect();
    prepare(s, id, names, move || paths.iter().map(|p| attach::file(p)).collect());
}

fn add_picture(s: &mut App, id: &str, name: &str, png: Vec<u8>) {
    let name = name.to_string();
    prepare(s, id, vec![name.clone()], move || vec![attach::picture(&name, &png)]);
}

fn prepare(s: &mut App, id: &str, names: Vec<String>, work: impl FnOnce() -> Vec<Result<Prepared, Problem>> + Send + 'static) {
    let job = start_job(s, id, names);
    run_job(s, job, work);
}

fn start_job(s: &mut App, id: &str, names: Vec<String>) -> u64 {
    let id = feed::composer::current(&s.rekeyed, id).to_string();
    s.attach.next_job += 1;
    let job = s.attach.next_job;
    s.attach.adding.insert(job, (id, names));
    job
}

fn run_job(s: &mut App, job: u64, work: impl FnOnce() -> Vec<Result<Prepared, Problem>> + Send + 'static) {
    keep_draft(s);
    let out = s.outbox.clone();
    std::thread::spawn(move || {
        let _ = out.send(Bg::Attach(Done::Prepared(job, work())));
    });
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into())
}

fn add_imported(s: &mut App) {
    if (s.hosts.client().is_none() && s.fixtures.is_none()) || s.attach.importing.is_empty() {
        return;
    }
    let mut groups: Vec<(String, bool, Vec<PathBuf>)> = Vec::new();
    for file in s.attach.importing.iter().filter(|f| !started(s, &f.path) && s.attach.tray.room(&f.session, f.stashed)) {
        match groups.iter_mut().find(|(id, stashed, _)| *id == file.session && *stashed == file.stashed) {
            Some((_, _, paths)) => paths.push(file.path.clone()),
            None => groups.push((file.session.clone(), file.stashed, vec![file.path.clone()])),
        }
    }
    for (id, stashed, paths) in groups {
        let job = start_job(s, &id, paths.iter().map(|p| file_name(p)).collect());
        s.attach.import_jobs.insert(job, paths.clone());
        if stashed {
            s.attach.stashed_jobs.insert(job);
        }
        run_job(s, job, move || paths.iter().map(|p| attach::file(p)).collect());
    }
}

fn keep_draft(s: &mut App) {
    let _ = crate::over::layout::save_now(s);
    notice_saving(s);
}

fn notice_saving(s: &mut App) -> bool {
    let now = crate::over::layout::failure().map(|error| format!("Drafts couldn't be saved ({error}), so they and their attachments may not come back if the app closes."));
    let changed = now != s.attach.unsaved;
    s.attach.unsaved = now;
    changed
}

pub fn choose(s: &mut App, tx: &mut Tx) {
    let Some(id) = target(s) else { return };
    let options = FileDialogOptions { title: "Attach files or images".into(), ..Default::default() };
    tx.open_files(options, move |s: &mut App, result, _| match result {
        Ok(Some(paths)) => add_paths(s, &id, paths),
        Ok(None) => {}
        Err(error) => crate::note(s, &id, format!("Couldn't open the file picker: {error}")),
    });
}

pub fn dropped(s: &mut App, paths: &[PathBuf]) {
    s.attach.dropping = false;
    if let Some(id) = target(s) {
        add_paths(s, &id, paths.to_vec());
    }
}

pub fn drop_target(view: El) -> El {
    view.on_drop_files(|s: &mut App, paths, _: &mut Tx| dropped(s, paths))
        .accepts_drag(|s: &App, _| target(s).is_some())
        .on_drop_hover(|s: &mut App, over, _: &mut Tx| s.attach.dropping = over)
}

pub fn paste(s: &mut App, content: &ClipboardContent) -> bool {
    let Some(id) = target(s) else { return false };
    match attach::paste(content.files().len(), content.image().is_some(), content.text()) {
        attach::Paste::Files => add_paths(s, &id, content.files().to_vec()),
        attach::Paste::Image => match content.image() {
            Some(image) => add_picture(s, &id, "Pasted image.png", image.png().to_vec()),
            None => return false,
        },
        attach::Paste::Text => return false,
    }
    true
}

fn upload(s: &mut App, id: &str, local: u64, name: String, data: std::sync::Arc<[u8]>) {
    let Some(client) = s.hosts.client().cloned() else {
        s.attach.tray.uploaded(local, Err("Fixture mode: not uploaded".into()));
        return;
    };
    let (out, session) = (s.outbox.clone(), id.to_string());
    std::thread::spawn(move || {
        let result = client.upload(&session, &name, &data).map_err(|e| e.message);
        let _ = out.send(Bg::Attach(Done::Uploaded(local, result)));
    });
}

pub fn clear(s: &mut App, id: &str) {
    let locals: Vec<u64> = s.attach.tray.chips(id).iter().map(|c| c.local).collect();
    for local in locals {
        s.attach.thumbs.remove(&local);
        forget_import(s, local);
    }
    s.attach.tray.clear(id);
}

fn forget_import(s: &mut App, local: u64) {
    if let Some(path) = s.attach.import_chips.remove(&local) {
        imported_done(s, &path);
    }
}

pub fn restore(s: &mut App, id: &str, unsent: &feed::composer::Unsent) {
    s.attach.tray.restore(id, &unsent.attachments);
    if let Some(gone) = attach::missing_upload(&unsent.error) {
        s.attach.tray.expire(id, &gone);
    }
}

pub fn remove(s: &mut App, local: u64) {
    forget_import(s, local);
    s.attach.tray.remove(local);
    s.attach.thumbs.remove(&local);
}

pub fn retry_upload(s: &mut App, id: &str, local: u64) {
    if let Some((name, data)) = s.attach.tray.retry(local) {
        upload(s, id, local, name, data);
    }
}

pub fn done(s: &mut App, done: Done, tx: &mut Tx) {
    s.attach.rev += 1;
    match done {
        Done::Prepared(job, files) => {
            let Some((id, _)) = s.attach.adding.remove(&job) else { return };
            let id = feed::composer::current(&s.rekeyed, &id).to_string();
            let stashed = s.attach.stashed_jobs.remove(&job);
            if stashed {
                s.attach.tray.swap_stash(&id);
            }
            let mut problem = None;
            let mut imports = s.attach.import_jobs.remove(&job).map(Vec::into_iter);
            for file in files {
                let path = imports.as_mut().and_then(Iterator::next);
                let prepared = match file {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        if let Some(path) = &path {
                            refused_import(s, &id, path, &error);
                        }
                        problem.get_or_insert(error);
                        continue;
                    }
                };
                let (name, data, image) = (prepared.name.clone(), prepared.data.clone(), prepared.is_image());
                let added = s.attach.tray.add(&id, prepared);
                match (&added, path) {
                    (Ok(Some(local)), Some(path)) => {
                        s.attach.import_chips.insert(*local, path);
                    }
                    (Err(error), Some(path)) => refused_import(s, &id, &path, error),
                    (Ok(None), Some(path)) => imported_done(s, &path),
                    _ => {}
                }
                match added {
                    Ok(Some(local)) => {
                        if image && let Some(cache) = &s.attach.cache {
                            s.attach.thumbs.insert(local, cache.load_scaled(data.clone(), 18.0, 2.0));
                        }
                        upload(s, &id, local, name, data);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        problem.get_or_insert(error);
                    }
                }
            }
            if stashed {
                s.attach.tray.swap_stash(&id);
            }
            if let Some(problem) = problem {
                crate::note(s, &id, problem.message());
            }
            keep_draft(s);
        }
        Done::Uploaded(local, result) => {
            let uploaded = result.is_ok();
            s.attach.tray.uploaded(local, result);
            if uploaded && s.attach.import_chips.contains_key(&local) {
                forget_import(s, local);
                keep_draft(s);
            }
        }
        Done::Picture(id, result) => {
            let state = match (result, &s.attach.cache) {
                (Ok(data), Some(cache)) => Picture::Ready(cache.load_scaled(data, IMAGE_WIDTH, 2.0)),
                (Ok(_), None) => Picture::Failed("Couldn't load image".into()),
                (Err(error), _) => Picture::Failed(error),
            };
            s.attach.fetching = s.attach.fetching.saturating_sub(1);
            s.attach.pictures.insert(id, state);
        }
        Done::Fetched(key, then, result) => {
            let sent = s.attach.sent.entry(key).or_default();
            sent.loading = false;
            match result {
                Ok(path) => {
                    sent.failure = None;
                    act(tx, then, &path);
                }
                Err(error) => sent.failure = Some(error),
            }
        }
    }
}

fn act(tx: &mut Tx, then: Then, path: &Path) {
    let _ = match then {
        Then::Open => tx.open_path(path),
        Then::Reveal => tx.reveal_path(path),
        Then::Look => {
            quick_look(path);
            Ok(())
        }
    };
}

fn quick_look(path: &Path) {
    if let Ok(mut child) = std::process::Command::new("/usr/bin/qlmanage").arg("-p").arg(path).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

pub fn pump(s: &mut App) -> bool {
    add_imported(s);
    let mut changed = notice_saving(s);
    if s.attach.scanned != s.counter || s.attach.rescan {
        s.attach.scanned = s.counter;
        s.attach.rescan = false;
        let mut seen = HashSet::new();
        for (id, pane) in &s.panes {
            for block in pane.blocks.iter().rev() {
                if let Kind::Image(a) = &block.kind
                    && seen.insert(a.id.clone())
                    && !s.attach.pictures.contains_key(&a.id)
                {
                    s.attach.wanted.push_back((id.clone(), a.clone()));
                }
            }
        }
        s.attach.pictures.retain(|id, p| seen.contains(id) || matches!(p, Picture::Loading));
        for (_, a) in &s.attach.wanted {
            s.attach.pictures.insert(a.id.clone(), Picture::Loading);
        }
    }
    while s.attach.fetching < PICTURES_AT_ONCE
        && let Some((session, a)) = s.attach.wanted.pop_front()
    {
        changed = true;
        s.attach.rev += 1;
        let Some(client) = s.hosts.client().cloned() else {
            s.attach.pictures.insert(a.id.clone(), Picture::Failed("Couldn't load image".into()));
            continue;
        };
        s.attach.fetching += 1;
        let out = s.outbox.clone();
        std::thread::spawn(move || {
            let name = picture_name(&a);
            let result = match std::fs::read(cached(&a.id, &name).unwrap_or_default()) {
                Ok(data) => Ok(data),
                Err(_) => client.attachment(&session, &a.id).inspect(|data| {
                    let _ = keep(&a.id, &name, data);
                }),
            };
            let _ = out.send(Bg::Attach(Done::Picture(a.id, result)));
        });
    }
    let broken: Vec<String> = s.attach.pictures.iter().filter(|&(_, p)| matches!(p, Picture::Ready(image) if image.error().is_some())).map(|(id, _)| id.clone()).collect();
    for id in broken {
        s.attach.pictures.insert(id, Picture::Failed("Couldn't load image".into()));
        s.attach.rev += 1;
        changed = true;
    }
    for sent in s.attach.sent.values_mut() {
        if sent.copied.is_some_and(|at| agenthail_ui::wake::due_after(at, COPIED_FOR)) {
            sent.copied = None;
            s.attach.rev += 1;
            changed = true;
        }
    }
    changed
}

fn retry_picture(s: &mut App, id: &str) {
    if let Some(folder) = cache_root().map(|root| root.join(attach::folder(id))) {
        let _ = std::fs::remove_dir_all(folder);
    }
    s.attach.pictures.remove(id);
    s.attach.rescan = true;
    s.attach.rev += 1;
}

fn fetch_sent(s: &mut App, session: &str, item: &Item, then: Then, tx: &mut Tx) {
    if let Some(a) = &item.attachment {
        fetch(s, &item.id, session, &a.id, &attach::sent_name(item), then, tx);
    }
}

fn open_picture(s: &mut App, session: &str, a: &Attachment, then: Then, tx: &mut Tx) {
    fetch(s, &a.id, session, &a.id, &picture_name(a), then, tx);
}

fn fetch(s: &mut App, key: &str, session: &str, id: &str, name: &str, then: Then, tx: &mut Tx) {
    if let Some(path) = cached(id, name) {
        act(tx, then, &path);
        return;
    }
    let sent = s.attach.sent.entry(key.to_string()).or_default();
    if sent.loading {
        return;
    }
    let Some(client) = s.hosts.client().cloned() else {
        sent.failure = Some("Not available without the daemon".into());
        return;
    };
    sent.loading = true;
    s.attach.rev += 1;
    let (out, session, key, id, name) = (s.outbox.clone(), session.to_string(), key.to_string(), id.to_string(), name.to_string());
    std::thread::spawn(move || {
        let result = client.attachment(&session, &id).and_then(|data| keep(&id, &name, &data));
        let _ = out.send(Bg::Attach(Done::Fetched(key, then, result)));
    });
}

fn copy_path(s: &mut App, key: &str, path: &str, tx: &mut Tx) {
    tx.copy(path.to_string());
    s.attach.sent.entry(key.to_string()).or_default().copied = Some(Instant::now());
    s.attach.rev += 1;
}

fn run(s: &mut App, target: Target, act_: &'static str, tx: &mut Tx) {
    s.attach.menu = None;
    match (target, act_) {
        (Target::Image { session, attachment }, "open") => open_picture(s, &session, &attachment, Then::Open, tx),
        (Target::Image { session, attachment }, "look") => open_picture(s, &session, &attachment, Then::Look, tx),
        (Target::Image { session, attachment }, "reveal") => open_picture(s, &session, &attachment, Then::Reveal, tx),
        (Target::Image { attachment, .. }, "copy") => {
            if let Some(Picture::Ready(image)) = s.attach.pictures.get(&attachment.id) {
                tx.copy_image(image);
            }
        }
        (Target::File { session, item }, "open") => fetch_sent(s, &session, &item, Then::Open, tx),
        (Target::File { session, item }, "look") => fetch_sent(s, &session, &item, Then::Look, tx),
        (Target::File { session, item }, "reveal") => fetch_sent(s, &session, &item, Then::Reveal, tx),
        (Target::File { item, .. }, "copy") => {
            let path = item.files.first().map(|f| f.path.clone()).unwrap_or_default();
            copy_path(s, &item.id, &path, tx);
        }
        (Target::Path { path, reason: None, .. }, "open") => act(tx, Then::Open, Path::new(&path)),
        (Target::Path { path, reason: None, .. }, "look") => act(tx, Then::Look, Path::new(&path)),
        (Target::Path { path, reason: None, .. }, "reveal") => act(tx, Then::Reveal, Path::new(&path)),
        (Target::Path { key, path, .. }, "copy") => copy_path(s, &key, &path, tx),
        _ => {}
    }
}

pub fn overlays(s: &App, layer: &mut Vec<El>, k: &Kit) {
    let Some(open) = &s.attach.menu else { return };
    let mut m = Menu::new("attachment-menu").title("Attachment").open(true).min_width(200.0).at(open.at.x, open.at.y).on_close(|s: &mut App| s.attach.menu = None);
    let reason = match &open.target {
        Target::Path { reason, .. } => reason.clone(),
        _ => None,
    };
    let entries: Vec<(&str, &'static str, bool)> = match &open.target {
        Target::Image { attachment, .. } => {
            let ready = matches!(s.attach.pictures.get(&attachment.id), Some(Picture::Ready(_)));
            vec![("Quick Look", "look", ready), ("Open in Preview", "open", ready), ("Show in Finder", "reveal", ready), ("Copy Image", "copy", ready)]
        }
        Target::File { session, item } => {
            let host = crate::session(s, session).map(|x| x.host.name.clone());
            let opens = attach::sent_reason(item, host.as_deref()).is_none();
            let path = item.files.first().is_some_and(|f| !f.path.is_empty());
            vec![("Quick Look", "look", opens), ("Open", "open", opens), ("Show in Finder", "reveal", opens), ("Copy Path", "copy", path)]
        }
        Target::Path { path, reason, .. } => {
            let opens = reason.is_none();
            vec![("Quick Look", "look", opens), ("Open", "open", opens), ("Show in Finder", "reveal", opens), ("Copy Path", "copy", !path.is_empty())]
        }
    };
    for (label, act_, enabled) in entries {
        let target = open.target.clone();
        let mut item = MenuItem::new(label).disabled(!enabled);
        if let (false, Some(why)) = (enabled, &reason) {
            item = item.description(why.clone());
        }
        m = m.item(item.on_select_tx(move |s: &mut App, tx: &mut Tx| run(s, target.clone(), act_, tx)));
    }
    m.build(k, layer);
}

fn menu_at(target: Target) -> impl Fn(&mut App, PointerPress, &mut Tx) + 'static {
    move |s: &mut App, at, _: &mut Tx| s.attach.menu = Some(Open { target: target.clone(), at })
}

fn kind_icon(kind: FileKind) -> &'static Icon {
    match kind {
        FileKind::Pdf | FileKind::Text => &icons::FILE_TEXT,
        FileKind::Image => &icons::IMAGE,
        FileKind::Movie => &icons::FILM,
        FileKind::Audio => &icons::AUDIO,
        FileKind::Archive => &icons::ARCHIVE,
        FileKind::Other => &icons::FILE,
    }
}

pub fn button(s: &App, id: &str, k: &Kit) -> Option<El> {
    can_attach(s, id).then(|| {
        col()
            .key("attach")
            .size(agenthail_ui::form::target(30.0), agenthail_ui::form::target(30.0))
            .radius(9.0)
            .items_center()
            .justify_center()
            .hover(agenthail_ui::theme::tone(0.08))
            .label("Attach files or images")
            .help("Attach files or images")
            .on_press(choose)
            .child(icon(&icons::PAPERCLIP, k.text_size(15.0)).color(ink2()))
    })
}

pub fn chips(s: &App, id: &str, k: &Kit) -> Option<El> {
    let list = s.attach.tray.chips(id);
    let preparing = adding(s, id);
    if list.is_empty() && preparing == 0 && s.attach.unsaved.is_none() {
        return None;
    }
    let mut r = row().key("attachment-chips").w_full().flex_wrap().gap(6.0);
    for chip in list {
        let local = chip.local;
        let failed_ = matches!(chip.state, State::Failed(_) | State::Gone(_));
        let thumb = match s.attach.thumbs.get(&local).filter(|_| chip.image) {
            Some(image) => el().size(18.0, 18.0).radius(4.0).pixels_fit(image.pixels(), SurfaceFit::Fill),
            None => col().size(k.text_size(18.0), k.text_size(18.0)).items_center().justify_center().child(icon(if chip.image { &icons::IMAGE } else { &icons::FILE }, k.text_size(12.0)).color(ink3())),
        };
        let mut c = row()
            .key(format!("chip-{local}"))
            .gap(6.0)
            .items_center()
            .pl(3.0)
            .pr(5.0)
            .h(agenthail_ui::form::target(k.text_size(24.0)))
            .radius(6.0)
            .fill(hover())
            .border(1.0, if failed_ { fail().alpha(0.6) } else { line() })
            .help(chip.help())
            .child(thumb)
            .child(text(chip.name.clone()).font(k.text(META)).color(theme::ink()).truncate().max_w(220.0));
        match chip.state {
            State::Uploading => c = c.child(rune_kit::Loader::new().size(k.text_size(10.0)).color(ink3()).build(k)),
            State::Failed(_) if chip.data.is_some() => {
                let session = id.to_string();
                c = c.child(
                    col()
                        .key(format!("chip-retry-{local}"))
                        .size(agenthail_ui::form::target(k.text_size(16.0)), agenthail_ui::form::target(k.text_size(16.0)))
                        .items_center()
                        .justify_center()
                        .label(format!("Upload {} again", chip.name))
                        .on_press(move |s: &mut App| retry_upload(s, &session, local))
                        .child(icon(&icons::ROTATE, k.text_size(11.0)).color(fail())),
                )
            }
            State::Ready(_) | State::Failed(_) | State::Gone(_) => {}
        }
        c = c.child(
            col()
                .key(format!("chip-remove-{local}"))
                .size(agenthail_ui::form::target(k.text_size(16.0)), agenthail_ui::form::target(k.text_size(16.0)))
                .radius(4.0)
                .items_center()
                .justify_center()
                .hover(agenthail_ui::theme::tone(0.08))
                .label(format!("Remove {}", chip.name))
                .on_press(move |s: &mut App| remove(s, local))
                .child(icon(&icons::CLOSE, k.text_size(10.0)).color(ink2())),
        );
        r = r.child(c);
    }
    if let Some(warning) = &s.attach.unsaved {
        r = r.child(text(warning.clone()).font(k.text(META)).color(fail()).wrap().w_full());
    }
    if preparing > 0 {
        r = r.child(row().h(k.text_size(24.0)).gap(6.0).items_center().child(rune_kit::Loader::new().size(k.text_size(10.0)).color(ink3()).build(k)).child(text("Adding…").font(k.text(META)).color(ink3())));
    }
    Some(col().key("attachment-tray").w_full().max_h(CHIP_ROWS_SHOWN * 24.0 + (CHIP_ROWS_SHOWN - 1.0) * 6.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(r))
}

pub fn image_el(s: &App, session: &str, a: &Attachment, k: &Kit) -> El {
    let picture = s.attach.pictures.get(&a.id);
    let decoded = match picture {
        Some(Picture::Ready(image)) => image.size().filter(|[w, h]| *w > 0 && *h > 0).map(|[w, h]| w as f32 / h as f32),
        _ => None,
    };
    let ratio = a.ratio().or(decoded).unwrap_or(PLACEHOLDER_RATIO).clamp(0.5, 4.0);
    let width = IMAGE_WIDTH.min(IMAGE_HEIGHT * ratio).min(agenthail_ui::form::column() - 2.0 * super::chat_look::COLUMN_PAD);
    let frame = col().key(format!("image-{}", a.id)).size(width, width / ratio).radius(10.0).fill(hover()).border(1.0, line()).items_center().justify_center();
    let body = match picture {
        Some(Picture::Ready(image)) => {
            let (open, from, target) = (a.clone(), session.to_string(), Target::Image { session: session.to_string(), attachment: a.clone() });
            frame
                .pixels_fit(image.pixels(), SurfaceFit::Fit)
                .label("Image")
                .help("Double-click to open")
                .on_double_press(move |s: &mut App, tx: &mut Tx| open_picture(s, &from, &open, Then::Open, tx))
                .on_secondary_press(menu_at(target))
        }
        Some(Picture::Failed(_)) => {
            let id = a.id.clone();
            frame.child(
                col()
                    .gap(2.0)
                    .items_center()
                    .child(text("Couldn't load image").font(k.text(META)).color(ink2()))
                    .child(row().key(format!("image-retry-{}", a.id)).px(6.0).py(2.0).radius(5.0).hover(hover()).on_press(move |s: &mut App| retry_picture(s, &id)).child(text("Retry").font(k.text(CAPTION)).color(theme::ink()))),
            )
        }
        _ => frame.child(rune_kit::Loader::new().size(k.text_size(14.0)).color(ink3()).build(k)),
    };
    row().w_full().child(body)
}

pub fn file_el(s: &App, session: &str, item: &Item, k: &Kit) -> El {
    let name = attach::sent_name(item);
    let host = crate::session(s, session).map(|x| x.host.name.clone());
    let reason = attach::sent_reason(item, host.as_deref());
    let sent = s.attach.sent.get(&item.id);
    let media = item.attachment.as_ref().map(|a| a.media_type.as_str()).unwrap_or_default();
    let detail = if sent.is_some_and(|x| x.copied.is_some()) {
        "Path copied".to_string()
    } else {
        reason.clone().or_else(|| sent.and_then(|x| x.failure.clone())).unwrap_or_else(|| attach::sent_detail(item))
    };
    let mut card = row()
        .key(format!("sent-file-{}", item.id))
        .w_full()
        .max_w(420.0)
        .gap(10.0)
        .items_center()
        .px(12.0)
        .py(8.0)
        .radius(10.0)
        .fill(hover())
        .border(1.0, line())
        .label(if reason.is_none() { format!("Open {name}") } else { name.clone() })
        .child(col().w(28.0).items_center().child(icon(kind_icon(attach::file_kind(&name, media)), k.text_size(20.0)).color(ink2())))
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text(name.clone()).font(k.text(CAPTION)).color(theme::ink()).truncate()).child(text(detail).font(k.text(META)).color(ink3()).wrap().max_lines(2)));
    if sent.is_some_and(|x| x.loading) {
        card = card.child(rune_kit::Loader::new().size(k.text_size(12.0)).color(ink3()).build(k));
    }
    let target = Target::File { session: session.to_string(), item: Box::new(item.clone()) };
    card = card.on_secondary_press(menu_at(target));
    if reason.is_none() {
        let (session, item) = (session.to_string(), item.clone());
        card = card.hover(agenthail_ui::theme::tone(0.08)).help(format!("Preview {name}")).on_press(move |s: &mut App, tx: &mut Tx| fetch_sent(s, &session, &item, Then::Look, tx));
    } else if item.files.first().is_some_and(|f| !f.path.is_empty()) {
        let (key, path) = (item.id.clone(), item.files[0].path.clone());
        card = card.help(reason.unwrap_or_default()).child(row().key(format!("copy-path-{}", item.id)).px(6.0).py(2.0).radius(5.0).hover(agenthail_ui::theme::tone(0.08)).on_press(move |s: &mut App, tx: &mut Tx| copy_path(s, &key, &path, tx)).child(text("Copy Path").font(k.text(META)).color(theme::ink())));
    }
    row().w_full().child(card)
}

pub fn files_el(s: &App, block: &str, files: &[AttachedFile], k: &Kit) -> El {
    let mut r = row().w_full().flex_wrap().justify_end().gap(6.0);
    for (i, file) in files.iter().enumerate() {
        let key = format!("{block}-{i}");
        let copied = s.attach.sent.get(&key).is_some_and(|x| x.copied.is_some());
        let label = match (copied, file.bytes) {
            (true, _) => "Path copied".to_string(),
            (false, Some(bytes)) => attach::size_label(bytes),
            (false, None) => String::new(),
        };
        let mut chip = row()
            .key(format!("attached-{key}"))
            .gap(6.0)
            .items_center()
            .px(8.0)
            .h(agenthail_ui::form::target(k.text_size(26.0)))
            .radius(7.0)
            .fill(hover())
            .border(1.0, line())
            .help(file.path.clone())
            .child(icon(kind_icon(attach::file_kind(&file.name, "")), k.text_size(13.0)).color(ink2()))
            .child(text(file.name.clone()).font(k.text(META)).color(theme::ink()).truncate().max_w(240.0));
        if !label.is_empty() {
            chip = chip.child(text(label).font(k.text(META)).color(ink3()));
        }
        let (menu_key, menu_path) = (key.clone(), file.path.clone());
        chip = chip.on_secondary_press(move |s: &mut App, at, _: &mut Tx| {
            let reason = attach::local_reason(&menu_path);
            s.attach.menu = Some(Open { target: Target::Path { key: menu_key.clone(), path: menu_path.clone(), reason }, at });
        });
        if !file.path.is_empty() {
            let path = file.path.clone();
            chip = chip.hover(agenthail_ui::theme::tone(0.08)).on_press(move |s: &mut App, tx: &mut Tx| match attach::local_reason(&path) {
                None => act(tx, Then::Open, Path::new(&path)),
                Some(_) => copy_path(s, &key, &path, tx),
            });
        }
        r = r.child(chip);
    }
    r
}
