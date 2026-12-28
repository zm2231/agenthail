use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::App;
use agenthail_ui::wake::to_thread;

static LAST: Mutex<String> = Mutex::new(String::new());
static FAILED: Mutex<Option<String>> = Mutex::new(None);
static FAILED_AT: Mutex<Option<Instant>> = Mutex::new(None);
const COMPUTER: &str = "computer";
const WRITE_RETRY: Duration = Duration::from_secs(2);
const APART: Duration = Duration::from_millis(250);
static ENCODED_AT: Mutex<Option<Instant>> = Mutex::new(None);
static MOVED: AtomicU64 = AtomicU64::new(0);
static SEEN: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static ENCODES: AtomicU64 = AtomicU64::new(0);

/// The view runs after the poll that follows an input, so only another poll can save what it changed.
pub fn touched() {
    if MOVED.fetch_add(1, Ordering::Relaxed) == SEEN.load(Ordering::Relaxed) {
        agenthail_ui::wake::poke();
    }
}

#[cfg(test)]
pub fn encodes() -> u64 {
    ENCODES.load(Ordering::Relaxed)
}

pub fn failure() -> Option<String> {
    FAILED.lock().expect("layout lock").clone()
}

#[cfg(test)]
pub fn failed_at() -> Option<Instant> {
    *FAILED_AT.lock().expect("layout lock")
}

fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Agenthail/layout.json"))
}

fn unsent(s: &App) -> Value {
    let mut all = feed::composer::Unconfirmed::default();
    for (id, pending) in s.in_flight.iter().flat_map(|(id, list)| list.iter().map(move |p| (id, p))) {
        all.add(id, pending.clone());
    }
    for (id, unsent) in s.unsent.iter() {
        all.add(id, unsent.clone());
    }
    all.to_json()
}

fn drafts(s: &App) -> feed::composer::Drafts {
    s.drafts.clone()
}

fn pasted(s: &App, drafts: &feed::composer::Drafts) -> Value {
    let unsent: Vec<&str> = s.unsent.iter().map(|(_, u)| u).chain(s.in_flight.values().flatten()).filter_map(|u| u.draft.as_deref()).collect();
    Value::Object(feed::paste::shared().saved(drafts.texts().chain(s.complete.keys.texts()).chain(unsent)))
}

pub(crate) fn encode(s: &App) -> String {
    #[cfg(test)]
    ENCODES.fetch_add(1, Ordering::Relaxed);
    let drafts = drafts(s);
    let mut layout = json!({
        "transcriptFocus": crate::transcript::focused(),
        "sidebarGroups": s.ov.groups.iter().map(|(k, v)| (k.clone(), Value::Bool(*v))).collect::<serde_json::Map<String, Value>>(),
        "looked": { "now": s.ov.looked_now, "projects": s.ov.looked },
        "newChat": crate::ui::new_session::saved(s),
        "drafts": drafts.to_json(),
        "pasted": pasted(s, &drafts),
        "attachments": crate::ui::attach::saved(s),
        "stashes": s.complete.keys.to_json(),
        "stashedAttachments": crate::ui::attach::stashed_saved(s),
        "unsent": unsent(s),
        "queueTaking": feed::queue::Taking::to_json(&s.queue_taking),
        "backgroundDock": s.dock.to_json(),
        "turnNotice": feed::notice::shared().to_json(),
        "extensionPins": s.ov.ext.pins.iter().collect::<Vec<_>>(),
        "panelExtensions": s.panel.extensions,
        "paneWidths": crate::shell::panes::saved(s),
        "chatPanels": s.panel.chats.to_json(),
        "projectTiles": serde_json::to_value(s.ov.projects.tiles.saved()).unwrap_or(Value::Null),
        "projectKeys": s.ov.projects.keys.to_json(),
        "navTabs": crate::ui::tabs::saved(s),
        "windows": feed::windows::write(&crate::ui::window::saved(s)),
        "nativeDraftsImported": s.attach.native_imported,
        "importingFiles": feed::draft_import::File::list_json(&s.attach.importing),
        "leadDrafts": s.ov.projects.lead_drafts.iter().filter(|(_, d)| !d.text.trim().is_empty()).map(|(k, d)| (k.clone(), Value::String(d.text.clone()))).collect::<serde_json::Map<String, Value>>(),
    });
    if let Some(at) = &s.pair.at {
        layout[COMPUTER] = at.as_str().into();
    }
    layout.to_string()
}

pub fn computer() -> Option<String> {
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(path()?).ok()?).ok()?;
    kept[COMPUTER].as_str().map(str::to_string)
}

pub fn load(s: &mut App) {
    let Some(p) = path() else { return };
    let raw = match std::fs::read_to_string(p) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if import_native(s) {
                let _ = save_now(s);
            }
            return;
        }
        Err(_) => return,
    };
    let Ok(mut v) = serde_json::from_str::<Value>(&raw) else { return };
    match (v[COMPUTER].as_str().map(str::to_string), s.pair.at.clone()) {
        (Some(from), Some(to)) if from != to => v = feed::moved::Move { from: &from, to: &to }.layout(v),
        (Some(from), None) => s.pair.at = Some(from),
        _ => {}
    }
    crate::shell::panes::restore(s, &v["paneWidths"]);
    apply(s, &v);
}

pub fn apply(s: &mut App, v: &Value) {
    crate::transcript::restore_focus(v["transcriptFocus"].as_bool().unwrap_or(false));
    if let Some(m) = v["sidebarGroups"].as_object() {
        s.ov.groups = m.iter().filter_map(|(k, b)| b.as_bool().map(|b| (k.clone(), b))).collect::<std::collections::HashMap<_, _>>();
    }
    s.ov.looked_now = v["looked"]["now"].as_str().map(str::to_string);
    if let Some(m) = v["looked"]["projects"].as_object() {
        s.ov.looked = m.iter().filter_map(|(k, t)| t.as_str().map(|t| (k.clone(), t.to_string()))).collect();
    }
    if let Some(pasted) = v["pasted"].as_object() {
        let mut store = feed::paste::shared();
        for (marker, text) in pasted {
            store.restore(marker, text.as_str().unwrap_or_default());
        }
    }
    s.drafts = feed::composer::Drafts::from_json(&v["drafts"]);
    s.unsent = feed::composer::Unconfirmed::from_json(&v["unsent"]);
    feed::composer::saw_stamp(s.unsent.newest_stamp());
    s.attach.tray = feed::attach::Tray::from_json(&v["attachments"]);
    s.attach.tray.load_stashed(&v["stashedAttachments"]);
    s.complete.keys = crate::ui::composer_keys::State::from_json(&v["stashes"]);
    s.attach.importing = feed::draft_import::File::list_from_json(&v["importingFiles"]);
    s.attach.native_imported = v["nativeDraftsImported"] == true;
    let imported = !s.attach.native_imported && import_native(s);
    let now = feed::composer::now_ms();
    let held: Vec<(String, feed::composer::Unsent)> = s.unsent.iter().filter(|(_, u)| !u.redelivering(now)).map(|(id, u)| (id.clone(), u.clone())).collect();
    for (id, unsent) in held {
        if s.drafts.get(&id).trim().is_empty() && !crate::ui::attach::has(s, &id) {
            s.drafts.set(&id, &crate::ui::paste::unsent_draft(&unsent));
            crate::ui::attach::restore(s, &id, &unsent);
        }
    }
    s.queue_taking = feed::queue::Taking::from_json(&v["queueTaking"]);
    s.dock = feed::background::DockChoices::from_json(&v["backgroundDock"]);
    *feed::notice::shared() = feed::notice::TurnNotice::from_json(&v["turnNotice"]);
    if let Some(tabs) = v["panelExtensions"].as_array() {
        s.panel.extensions = tabs.iter().filter_map(|p| p.as_str().map(str::to_string)).collect();
    }
    s.panel.chats = crate::ui::panel_views::Memory::from_json(&v["chatPanels"]);
    if let Some(pins) = v["extensionPins"].as_array() {
        s.ov.ext.pins = pins.iter().filter_map(|p| p.as_str().map(str::to_string)).collect();
    }
    if let Ok(saved) = feed::reply::parse(v["projectTiles"].clone()) {
        s.ov.projects.tiles = feed::projects::Tiles::restore(saved);
    }
    s.ov.projects.keys = feed::shelf::Keys::from_json(&v["projectKeys"]);
    if let Some(m) = v["leadDrafts"].as_object() {
        s.ov.projects.lead_drafts = m.iter().filter_map(|(k, t)| t.as_str().map(|t| (k.clone(), rune::TextEdit::new(t)))).collect();
    }
    crate::ui::queue::recover(s);
    crate::ui::new_session::restore(s, &v["newChat"]);
    crate::ui::tabs::load(s, &v["navTabs"], &v["tabs"]);
    crate::ui::window::restore(s, &feed::windows::read(&v["windows"]));
    s.ov.arrange();
    *LAST.lock().expect("layout lock") = encode(s);
    if imported {
        let _ = save_now(s);
    }
}

fn import_native(s: &mut App) -> bool {
    let Some(dir) = path().and_then(|p| p.parent().map(std::path::Path::to_path_buf)) else { return false };
    let imported = match feed::draft_import::run(&dir, &dir.join(feed::draft_import::COPIES)) {
        feed::draft_import::Outcome::Done(imported) => imported,
        feed::draft_import::Outcome::Later(_) => return false,
    };
    for (id, text) in &imported.drafts {
        let text = feed::draft_import::merged(s.drafts.get(id), text);
        s.drafts.set(id, &text);
    }
    for (id, text) in &imported.stashes {
        s.complete.keys.import(id, text);
    }
    s.attach.tray.load_drafts(&imported.attachments);
    s.attach.tray.load_stashed(&imported.stashed_attachments);
    s.attach.importing.extend(imported.files);
    for (id, unsent) in imported.unsent {
        let only_lost = s.attach.tray.chips(&id).iter().all(|c| matches!(c.state, feed::attach::State::Failed(_))) && !s.attach.importing.iter().any(|f| f.session == id && !f.stashed);
        if s.drafts.get(&id).trim().is_empty() && only_lost {
            s.drafts.set(&id, &crate::ui::paste::unsent_draft(&unsent));
            crate::ui::attach::restore(s, &id, &unsent);
        }
        s.unsent.add(&id, unsent);
    }
    s.attach.native_imported = true;
    if imported.note.is_some() {
        s.ov.notice = imported.note;
    }
    true
}

type Write = (String, Option<Sender<Result<(), String>>>);

fn writer() -> &'static Sender<Write> {
    static WRITER: OnceLock<Sender<Write>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = to_thread::<Write>();
        std::thread::spawn(move || {
            for (text, done) in rx {
                let Some(p) = path() else { continue };
                let next = p.with_extension("json.next");
                let written = p
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::write(&next, &text))
                    .and_then(|()| std::fs::rename(&next, &p))
                    .map_err(|e| e.to_string());
                *FAILED_AT.lock().expect("layout lock") = written.is_err().then(Instant::now);
                if written.is_err() {
                    let mut last = LAST.lock().expect("layout lock");
                    if *last == text {
                        last.clear();
                    }
                }
                let failed = written.clone().err();
                let moved = std::mem::replace(&mut *FAILED.lock().expect("layout lock"), failed.clone()) != failed;
                if moved || failed.is_some() {
                    agenthail_ui::wake::poke();
                }
                if let Some(done) = done {
                    let _ = done.send(written);
                }
            }
        });
        tx
    })
}

pub fn save(s: &App) {
    if !s.ov.persist {
        return;
    }
    if path().is_none() {
        *FAILED.lock().expect("layout lock") = Some("HOME is not set".into());
        return;
    }
    if FAILED_AT.lock().expect("layout lock").is_some_and(|at| !agenthail_ui::wake::due_after(at, WRITE_RETRY)) {
        return;
    }
    let now = encode(s);
    *ENCODED_AT.lock().expect("layout lock") = Some(Instant::now());
    let mut last = LAST.lock().expect("layout lock");
    if *last != now {
        let _ = writer().send((now.clone(), None));
        *last = now;
    }
}

pub fn save_if_touched(s: &App, changed: bool) {
    let moved = MOVED.fetch_add(u64::from(changed), Ordering::Relaxed) + u64::from(changed);
    if moved == SEEN.load(Ordering::Relaxed) && FAILED_AT.lock().expect("layout lock").is_none() {
        return;
    }
    let last = *ENCODED_AT.lock().expect("layout lock");
    if last.is_none_or(|at| agenthail_ui::wake::due_after(at, APART)) {
        SEEN.store(moved, Ordering::Relaxed);
        save(s);
    }
}

/// What a save says when nobody waits for it any longer. What it was saving may still be saved.
pub const SLOW: &str = "saving took too long";

/// A save on its way to the disk, for a thread other than the app's to wait for.
pub struct Saving(Result<Option<std::sync::mpsc::Receiver<Result<(), String>>>, String>);

impl Saving {
    pub fn wait(self) -> Result<(), String> {
        let result = match self.0 {
            Ok(Some(written)) => written.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| Err(SLOW.into())),
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = &result {
            *FAILED.lock().expect("layout lock") = Some(error.clone());
        }
        result
    }
}

pub fn save_now(s: &App) -> Result<(), String> {
    saving(s).wait()
}

pub fn saving(s: &App) -> Saving {
    if !s.ov.persist {
        return Saving(Ok(None));
    }
    if path().is_none() {
        return Saving(Err("HOME is not set".into()));
    }
    let now = encode(s);
    let (done, written) = to_thread();
    *LAST.lock().expect("layout lock") = now.clone();
    Saving(writer().send((now, Some(done))).map(|()| Some(written)).map_err(|_| "the layout writer stopped".into()))
}
