use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::attach::{Upload, safe_name};
use crate::composer::Unsent;

pub const FILE: &str = "composer.json";
pub const SPOOL: &str = "composer-attachments";
pub const COPIES: &str = "imported-attachments";
pub const UNREADABLE: &str = "Drafts from the previous Agenthail app couldn't be read, so none were brought over.";
pub const UNCONFIRMED: &str = "Sent from the previous Agenthail app, which closed before it was confirmed.";
pub const UNKEPT: &str = "Attachments of an unsent message";
const SWIFT_EPOCH_SECS: f64 = 978_307_200.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub session: String,
    pub stashed: bool,
    pub path: PathBuf,
}

impl File {
    pub fn to_json(&self) -> Value {
        json!({"session": self.session, "stashed": self.stashed, "path": self.path.to_string_lossy()})
    }

    pub fn from_json(value: &Value) -> Option<File> {
        let session = value["session"].as_str().filter(|s| !s.is_empty())?.to_string();
        let path = PathBuf::from(value["path"].as_str().filter(|p| !p.is_empty())?);
        Some(File { session, stashed: value["stashed"] == true, path })
    }

    pub fn list_json(files: &[File]) -> Value {
        Value::Array(files.iter().map(File::to_json).collect())
    }

    pub fn list_from_json(value: &Value) -> Vec<File> {
        value.as_array().into_iter().flatten().filter_map(File::from_json).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    pub drafts: Vec<(String, String)>,
    pub stashes: Vec<(String, String)>,
    pub attachments: Value,
    pub stashed_attachments: Value,
    pub unsent: Vec<(String, Unsent)>,
    pub files: Vec<File>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done(Imported),
    Later(String),
}

pub fn run(native: &Path, copies: &Path) -> Outcome {
    let raw = match std::fs::read(native.join(FILE)) {
        Ok(raw) => raw,
        Err(e) if e.kind() == ErrorKind::NotFound => return Outcome::Done(Imported::default()),
        Err(e) => return Outcome::Later(e.to_string()),
    };
    let saved = serde_json::from_slice::<Value>(&raw).ok().filter(well_formed);
    let Some(saved) = saved else {
        return Outcome::Done(Imported { note: Some(UNREADABLE.into()), ..Imported::default() });
    };
    let spool = native.join(SPOOL);
    let mut failed = None;
    let imported = convert(&saved, |id, name| {
        copy(&spool, copies, id, name).unwrap_or_else(|e| {
            failed.get_or_insert(e.to_string());
            None
        })
    });
    match failed {
        Some(error) => Outcome::Later(error),
        None => Outcome::Done(imported),
    }
}

fn copy(spool: &Path, copies: &Path, id: &str, name: &str) -> std::io::Result<Option<PathBuf>> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Ok(None);
    }
    let source = spool.join(id);
    match std::fs::metadata(&source) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let folder = copies.join(id);
    let target = folder.join(safe_name(name, "attachment"));
    std::fs::create_dir_all(&folder)?;
    std::fs::copy(&source, &target)?;
    Ok(Some(target))
}

fn optional(value: &Value, kind: fn(&Value) -> bool) -> bool {
    value.is_null() || kind(value)
}

fn map_of(value: &Value, item: fn(&Value) -> bool) -> bool {
    value.as_object().is_some_and(|m| m.values().all(item))
}

fn texts(value: &Value) -> bool {
    map_of(value, Value::is_string)
}

fn all(value: &Value, item: fn(&Value) -> bool) -> bool {
    value.as_array().is_some_and(|l| l.iter().all(item))
}

fn upload(value: &Value) -> bool {
    value["id"].is_string() && value["name"].is_string() && value["mediaType"].is_string() && value["bytes"].is_i64()
}

fn uuid(value: &Value) -> bool {
    value.as_str().is_some_and(|s| s.len() == 36 && s.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() }))
}

fn spooled(value: &Value) -> bool {
    uuid(&value["id"]) && value["name"].is_string() && value["mediaType"].is_string() && optional(&value["uploaded"], upload)
}

fn spooled_lists(value: &Value) -> bool {
    map_of(value, |list| all(list, spooled))
}

fn upload_lists(value: &Value) -> bool {
    map_of(value, |list| all(list, upload))
}

fn wire(value: &Value) -> bool {
    use base64::Engine;
    value["body"].as_str().is_some_and(|b| base64::engine::general_purpose::STANDARD.decode(b).is_ok()) && value["key"].is_string()
}

fn send_record(value: &Value) -> bool {
    uuid(&value["id"])
        && ["sessionID", "message", "idempotencyKey"].iter().all(|k| value[k].is_string())
        && value["hadAttachments"].is_boolean()
        && optional(&value["uploaded"], |v| all(v, Value::is_string))
        && optional(&value["wire"], wire)
        && optional(&value["sentAt"], Value::is_number)
        && ["busyDelivery", "failure", "askID"].iter().all(|k| optional(&value[k], Value::is_string))
        && optional(&value["files"], |v| all(v, upload))
        && optional(&value["turnOptions"], |t| t.is_object() && optional(&t["serviceTier"], Value::is_string))
        && optional(&value["attachments"], |v| all(v, spooled))
}

fn refusal(value: &Value) -> bool {
    value["reason"].is_string() && value["message"].is_string() && optional(&value["askID"], Value::is_string) && optional(&value["attachments"], |v| all(v, spooled))
}

fn sends(value: &Value) -> bool {
    all(value, send_record)
}

fn well_formed(saved: &Value) -> bool {
    texts(&saved["drafts"])
        && texts(&saved["stashes"])
        && sends(&saved["sends"])
        && map_of(&saved["attachmentNames"], |l| all(l, Value::is_string))
        && optional(&saved["refused"], sends)
        && optional(&saved["refusals"], |v| map_of(v, refusal))
        && optional(&saved["uploadedAttachments"], upload_lists)
        && optional(&saved["stashedUploads"], upload_lists)
        && optional(&saved["spooledDrafts"], spooled_lists)
        && optional(&saved["spooledStashes"], spooled_lists)
}

#[derive(Default)]
struct Session {
    texts: Vec<String>,
    uploads: Vec<Value>,
}

#[derive(Default)]
struct Builder {
    order: Vec<String>,
    drafts: std::collections::HashMap<String, Session>,
    stash_order: Vec<String>,
    stashes: std::collections::HashMap<String, Session>,
    unsent: Vec<(String, Unsent)>,
    files: Vec<File>,
}

impl Builder {
    fn at(&mut self, id: &str, stashed: bool) -> &mut Session {
        let (order, map) = if stashed { (&mut self.stash_order, &mut self.stashes) } else { (&mut self.order, &mut self.drafts) };
        if !map.contains_key(id) {
            order.push(id.to_string());
        }
        map.entry(id.to_string()).or_default()
    }

    fn text(&mut self, id: &str, stashed: bool, text: &str) {
        if !text.trim().is_empty() {
            self.at(id, stashed).texts.push(text.to_string());
        }
    }

    fn lost(&mut self, id: &str, stashed: bool, name: &str) {
        self.at(id, stashed).uploads.push(json!({"lost": {"name": name, "bytes": 0, "image": false}}));
    }

    fn upload(&mut self, id: &str, stashed: bool, upload: &Upload) {
        let list = &mut self.at(id, stashed).uploads;
        if !list.iter().any(|u| u["id"].as_str() == Some(upload.id.as_str())) {
            list.push(upload.to_json());
        }
    }

    fn spooled(&mut self, id: &str, stashed: bool, record: &Value, copy: &mut impl FnMut(&str, &str) -> Option<PathBuf>) {
        let name = record["name"].as_str().unwrap_or("attachment");
        if let Some(upload) = Upload::from_json(&record["uploaded"]) {
            return self.upload(id, stashed, &upload);
        }
        match copy(record["id"].as_str().unwrap_or_default(), name) {
            Some(path) => self.files.push(File { session: id.to_string(), stashed, path }),
            None => self.lost(id, stashed, name),
        }
    }
}

fn finish(order: Vec<String>, mut map: std::collections::HashMap<String, Session>) -> (Vec<(String, String)>, Value) {
    let mut texts = Vec::new();
    let mut uploads = Map::new();
    for id in order {
        let Some(session) = map.remove(&id) else { continue };
        if !session.texts.is_empty() {
            texts.push((id.clone(), session.texts.join("\n\n")));
        }
        if !session.uploads.is_empty() {
            uploads.insert(id, Value::Array(session.uploads));
        }
    }
    (texts, Value::Object(uploads))
}

fn each(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn uploads(value: &Value) -> Vec<Upload> {
    list(value).filter_map(Upload::from_json).collect()
}

fn wire_body(wire: &Value) -> Value {
    use base64::Engine;
    wire["body"].as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn swift_ms(value: &Value) -> i64 {
    value.as_f64().map_or(0, |secs| ((secs + SWIFT_EPOCH_SECS) * 1000.0) as i64)
}

fn send(b: &mut Builder, record: &Value, copy: &mut impl FnMut(&str, &str) -> Option<PathBuf>) {
    let Some(id) = record["sessionID"].as_str().filter(|s| !s.is_empty()) else { return };
    if record["failure"].is_string() && record["askID"].is_string() {
        return;
    }
    let text = record["message"].as_str().unwrap_or_default();
    let files = uploads(&record["files"]);
    let ids: Vec<String> = list(&record["uploaded"]).filter_map(|u| u.as_str()).map(str::to_string).collect();
    let spooled = record["hadAttachments"] == true && record["uploaded"].is_null();
    let pinned = wire_body(&record["wire"]);
    let key = record["wire"]["key"].as_str().filter(|k| !k.is_empty()).or(record["idempotencyKey"].as_str()).unwrap_or_default();
    if spooled {
        b.text(id, false, text);
        for upload in &files {
            b.upload(id, false, upload);
        }
        for record in list(&record["attachments"]) {
            b.spooled(id, false, record, copy);
        }
        if list(&record["attachments"]).next().is_none() {
            b.lost(id, false, UNKEPT);
        }
        return;
    }
    let failure = record["failure"].as_str();
    let key = if key.is_empty() || failure.is_some() { record["id"].as_str().unwrap_or(key) } else { key };
    let attachments: Vec<Upload> = if ids.is_empty() {
        files
    } else {
        ids.iter().map(|u| files.iter().find(|f| &f.id == u).cloned().unwrap_or_else(|| Upload { id: u.clone(), name: "attachment".into(), ..Upload::default() })).collect()
    };
    if text.trim().is_empty() && attachments.is_empty() {
        return;
    }
    let sent_at = if failure.is_some() { 0 } else { swift_ms(&record["sentAt"]).max(1) };
    let delivered = failure.is_none();
    let mut raw = json!({"session": id, "text": text, "key": key, "busy": record["busyDelivery"], "maybeDelivered": delivered, "outcomeUnknown": delivered, "error": failure.unwrap_or(UNCONFIRMED), "order": sent_at, "attachments": attachments.iter().map(Upload::to_json).collect::<Vec<_>>()});
    raw["pid"] = pinned["pid"].clone();
    raw["pidStartedAt"] = pinned["pidStartedAt"].clone();
    if let Some(tier) = record["turnOptions"]["serviceTier"].as_str() {
        raw["serviceTier"] = Value::String(tier.to_string());
    }
    if record["turnOptions"]["outputSchema"].is_object() {
        raw["outputSchema"] = record["turnOptions"]["outputSchema"].clone();
    }
    if let Some(unsent) = Unsent::from_json(id, &raw) {
        b.unsent.push((id.to_string(), unsent));
    }
}

pub fn convert(saved: &Value, mut copy: impl FnMut(&str, &str) -> Option<PathBuf>) -> Imported {
    let mut b = Builder::default();
    for (id, text) in each(&saved["drafts"]) {
        b.text(id, false, text.as_str().unwrap_or_default());
    }
    for (id, text) in each(&saved["stashes"]) {
        b.text(id, true, text.as_str().unwrap_or_default());
    }
    for (id, ups) in each(&saved["uploadedAttachments"]) {
        for upload in uploads(ups) {
            b.upload(id, false, &upload);
        }
    }
    for (id, ups) in each(&saved["stashedUploads"]) {
        for upload in uploads(ups) {
            b.upload(id, true, &upload);
        }
    }
    for (id, records) in each(&saved["spooledDrafts"]) {
        for record in list(records) {
            b.spooled(id, false, record, &mut copy);
        }
    }
    for (id, records) in each(&saved["spooledStashes"]) {
        for record in list(records) {
            b.spooled(id, true, record, &mut copy);
        }
    }
    for (id, names) in each(&saved["attachmentNames"]) {
        for name in list(names).filter_map(Value::as_str) {
            b.lost(id, false, name);
        }
    }
    for record in list(&saved["sends"]).chain(list(&saved["refused"])) {
        send(&mut b, record, &mut copy);
    }
    for (id, refusal) in each(&saved["refusals"]).filter(|(_, r)| !r["askID"].is_string()) {
        b.text(id, false, refusal["message"].as_str().unwrap_or_default());
        for record in list(&refusal["attachments"]) {
            b.spooled(id, false, record, &mut copy);
        }
    }
    let (drafts, attachments) = finish(b.order, b.drafts);
    let (stashes, stashed_attachments) = finish(b.stash_order, b.stashes);
    Imported { drafts, stashes, attachments, stashed_attachments, unsent: b.unsent, files: b.files, note: None }
}

pub fn merged(existing: &str, imported: &str) -> String {
    if existing.trim().is_empty() || existing == imported {
        imported.to_string()
    } else if imported.trim().is_empty() {
        existing.to_string()
    } else {
        format!("{existing}\n\n{imported}")
    }
}

#[cfg(test)]
#[path = "draft_import_tests.rs"]
mod tests;
