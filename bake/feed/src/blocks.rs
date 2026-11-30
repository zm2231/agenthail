use crate::focus::{self, AskRuns};
use crate::item::{AgentMessage, AttachedFile, Attachment, Item};
use crate::summary;

#[derive(Clone, Debug, PartialEq)]
pub struct AgentEntry {
    pub item: Item,
    pub agent: AgentMessage,
    pub result: Option<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub items: Vec<Item>,
    pub entries: Vec<summary::Entry>,
    pub line: String,
    pub label: String,
    pub folds: bool,
    pub live: bool,
    pub waiting: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    User(String),
    Assistant(String),
    Agent(AgentEntry),
    AgentFold { label: String, senders: String, members: Vec<AgentEntry> },
    Work(Work),
    Annotation(String),
    Notice(String),
    Instructions(String),
    Image(Attachment),
    File(Item),
    Files(Vec<AttachedFile>),
    Unknown { title: String, kind: String, text: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: String,
    pub kind: Kind,
    pub timestamp: Option<String>,
    pub finished: Option<String>,
}

pub const AGENT_PREVIEW: usize = 80;

const SUMMARY_CHARS: usize = 400;

fn agent_summary(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= SUMMARY_CHARS {
        return collapsed;
    }
    format!("{}…", collapsed.chars().take(SUMMARY_CHARS).collect::<String>().trim_end())
}

const SEND_VALUE_FLAGS: [&str; 7] = ["--from", "--model", "--timeout", "--effort", "--mode", "--service-tier", "--output-schema"];
const SEND_BOOL_FLAGS: [&str; 4] = ["--stream", "--reply", "--json", "--no-queue"];

enum Word {
    Literal(String),
    Expanded,
    Op(char),
}

fn shell_words(script: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut word: Option<String> = None;
    let mut expanded = false;
    let mut chars = script.chars().peekable();
    let end = |word: &mut Option<String>, expanded: &mut bool, words: &mut Vec<Word>| {
        if let Some(w) = word.take() {
            words.push(if *expanded { Word::Expanded } else { Word::Literal(w) });
        }
        *expanded = false;
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    w.push(q);
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' if matches!(chars.peek(), Some('"' | '\\' | '$' | '`')) => w.extend(chars.next()),
                        '$' | '`' => {
                            expanded = true;
                            w.push(q);
                        }
                        _ => w.push(q),
                    }
                }
            }
            '\\' => word.get_or_insert_with(String::new).extend(chars.next()),
            '$' | '`' | '*' | '?' | '~' | '(' | ')' | '{' | '[' => {
                expanded = true;
                word.get_or_insert_with(String::new).push(c);
            }
            ';' | '&' | '|' | '<' | '>' | '\n' => {
                end(&mut word, &mut expanded, &mut words);
                words.push(Word::Op(c));
            }
            c if c.is_whitespace() => end(&mut word, &mut expanded, &mut words),
            c => word.get_or_insert_with(String::new).push(c),
        }
    }
    end(&mut word, &mut expanded, &mut words);
    words
}

fn shell_send(script: &str, cut: bool) -> Option<(String, String)> {
    let words = shell_words(script);
    let literal = |at: usize| match words.get(at) {
        Some(Word::Literal(w)) => Some(w.as_str()),
        _ => None,
    };
    let op = |at: usize| match words.get(at) {
        Some(Word::Op(c)) => Some(*c),
        _ => None,
    };
    let mut at = 0;
    while literal(at) == Some("cd") && literal(at + 1).is_some() && op(at + 2) == Some('&') && op(at + 3) == Some('&') {
        at += 4;
    }
    if literal(at)?.rsplit('/').next() != Some("agenthail") || literal(at + 1) != Some("send") {
        return None;
    }
    let mut positional: Vec<&str> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    let mut only = false;
    let mut i = at + 2;
    while i < words.len() {
        match &words[i] {
            Word::Expanded => return None,
            Word::Op('>') => {
                i += 1;
                while op(i) == Some('>') || op(i) == Some('&') {
                    i += 1;
                }
                if i < words.len() && literal(i).is_none() {
                    return None;
                }
            }
            Word::Op(_) => return None,
            Word::Literal(w) if !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()) && op(i + 1) == Some('>') => {}
            Word::Literal(w) if only || !w.starts_with("--") => positional.push(w),
            Word::Literal(w) if w == "--" => only = true,
            Word::Literal(w) if seen.contains(&w.as_str()) => return None,
            Word::Literal(w) if SEND_VALUE_FLAGS.contains(&w.as_str()) => {
                seen.push(w);
                i += 1;
                match literal(i) {
                    Some(value) if !value.starts_with("--") => {}
                    None if cut && i >= words.len() => {}
                    _ => return None,
                }
            }
            Word::Literal(w) if SEND_BOOL_FLAGS.contains(&w.as_str()) => seen.push(w),
            Word::Literal(_) => return None,
        }
        i += 1;
    }
    let (target, message) = positional.split_first()?;
    let message = message.join(" ");
    (message != "-" && (cut || !message.is_empty())).then(|| (target.to_string(), message))
}

pub(crate) fn unmarked_send(item: &Item) -> Option<AgentMessage> {
    let tool = item.title.as_str();
    if matches!(tool, "Bash" | "exec_command" | "functions.exec_command" | "shell" | "local_shell") && summary::is_call(item) {
        let script = crate::tool_line::command_of(&item.text)?;
        let (peer, body) = shell_send(&script, item.truncated)?;
        let lead = body.trim().lines().next().unwrap_or_default().to_string();
        return Some(AgentMessage { direction: "out".into(), kind: "send".into(), peer: Some(peer), channel: None, summary: agent_summary(&lead), body: Some(body) });
    }
    let mcp_send = tool == "agenthail_send" || tool.starts_with("mcp__") && tool.ends_with("__agenthail_send");
    if !summary::is_call(item) || !(mcp_send || tool == "SendMessage") {
        return None;
    }
    let fields = match serde_json::from_str(&item.text) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => crate::tool_line::shortened(&item.text)?,
    };
    let field = |key: &str| fields.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let peer = if mcp_send { field("target").or_else(|| field("project").map(|p| format!("{p} coordinator"))) } else { field("to") };
    if peer.is_none() && !item.truncated {
        return None;
    }
    let body = fields.get("message").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let lead = field("summary").filter(|_| !mcp_send).unwrap_or_else(|| body.trim().lines().next().unwrap_or_default().to_string());
    Some(AgentMessage { direction: "out".into(), kind: "send".into(), peer, channel: None, summary: agent_summary(&lead), body: Some(body) })
}

impl AgentEntry {
    pub fn full_text(&self) -> String {
        let text = if self.agent.is_send() {
            let sent = serde_json::from_str::<serde_json::Value>(&self.item.text).ok().and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_string));
            sent.filter(|m| !m.trim().is_empty() && !self.item.truncated).or_else(|| self.agent.body.clone()).unwrap_or_default()
        } else {
            self.item.text.clone()
        };
        if text.trim().is_empty() { self.agent.summary.clone() } else { text }
    }

    pub fn opens(&self) -> bool {
        !self.full_text().trim().is_empty() || self.item.truncated
    }

    pub fn failed(&self) -> bool {
        summary::is_failure(&self.item) || self.result.as_ref().is_some_and(summary::is_failure)
    }

    pub fn long(&self) -> bool {
        let full = self.full_text();
        let full = full.trim();
        self.item.truncated || full != self.agent.summary.trim() || full.contains('\n') || full.chars().count() > AGENT_PREVIEW
    }
}

impl Block {
    fn new(id: String, kind: Kind, timestamp: Option<String>) -> Self {
        Self { id, kind, timestamp, finished: None }
    }

    pub fn is_message_in(&self) -> bool {
        match &self.kind {
            Kind::User(_) | Kind::Files(_) | Kind::AgentFold { .. } => true,
            Kind::Agent(entry) => entry.agent.is_incoming(),
            _ => false,
        }
    }

    pub fn holds(&self, item: &str) -> bool {
        self.id.strip_prefix("item:") == Some(item)
            || match &self.kind {
                Kind::Work(w) => w.items.iter().any(|i| i.id == item),
                Kind::AgentFold { members, .. } => members.iter().any(|m| m.item.id == item),
                _ => false,
            }
    }

    pub fn incoming_agent(&self) -> Option<&AgentEntry> {
        match &self.kind {
            Kind::Agent(entry) if entry.agent.is_incoming() => Some(entry),
            _ => None,
        }
    }
}

pub struct Options {
    pub focus: bool,
    pub fold_agents: bool,
    pub turn_open: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { focus: true, fold_agents: true, turn_open: false }
    }
}

pub fn strip_image_markers(text: &str) -> (String, usize) {
    let mut images = 0;
    let kept: Vec<&str> = text
        .split('\n')
        .filter(|line| {
            let t = line.trim();
            let marker = (t.starts_with("[Image: ") || t.starts_with("[Image attachment: ")) && t.ends_with(']') && !t[1..].contains('[');
            if marker {
                images += 1;
            }
            !marker
        })
        .collect();
    (kept.join("\n").trim().to_string(), images)
}

fn caption(item: &Item) -> Option<String> {
    let text = item.text.trim();
    (!text.is_empty() && text != "Image attachment").then(|| text.to_string())
}

fn work_block(tools: Vec<Item>, focus: bool) -> Block {
    let entries = summary::entries(&tools);
    let folds = summary::folds(&entries, focus);
    let line = if focus { summary::focus_line(&tools) } else { summary::worked(&tools) };
    let label = summary::label(&tools);
    let id = format!("tools:{}", tools[0].id);
    let timestamp = tools.last().and_then(|t| t.timestamp.clone());
    Block::new(id, Kind::Work(Work { items: tools, entries, line, label, folds, live: false, waiting: Vec::new() }), timestamp)
}

pub fn build(items: &[Item], options: &Options) -> Vec<Block> {
    let unmarked: Vec<(usize, AgentMessage)> = items.iter().enumerate().filter(|(_, i)| i.agent.is_none() && i.truncated).filter_map(|(at, i)| unmarked_send(i).map(|a| (at, a))).collect();
    let marked: std::borrow::Cow<[Item]> = if unmarked.is_empty() {
        std::borrow::Cow::Borrowed(items)
    } else {
        let mut owned = items.to_vec();
        for (at, agent) in unmarked {
            owned[at].agent = Some(agent);
        }
        std::borrow::Cow::Owned(owned)
    };
    let shown = focus::shown(&marked);
    let ordered = if options.focus { focus::focused(&shown) } else { shown };
    let mut blocks: Vec<Block> = Vec::new();
    let mut tools: Vec<Item> = Vec::new();
    let mut sends: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut asks = AskRuns::default();
    let mut turn_start = 0;
    let mut turn: Option<&str> = None;
    let focus = options.focus;
    macro_rules! flush {
        () => {
            if !tools.is_empty() {
                blocks.push(work_block(std::mem::take(&mut tools), focus));
            }
        };
    }
    for item in &ordered {
        let mid_turn = item.agent.as_ref().is_some_and(|a| a.is_incoming()) && item.turn_id.is_some() && item.turn_id.as_deref() == turn;
        if focus::starts_turn(item) && !mid_turn {
            flush!();
            turn_start = blocks.len();
        }
        if item.turn_id.is_some() {
            turn = item.turn_id.as_deref();
        }
        if let Some(agent) = item.agent.as_ref().filter(|a| a.is_incoming() || a.is_send()) {
            flush!();
            if agent.is_send() {
                if let Some(call) = &item.call_id {
                    sends.insert(call.clone(), blocks.len());
                }
            }
            blocks.push(Block::new(format!("item:{}", item.id), Kind::Agent(AgentEntry { item: item.clone(), agent: agent.clone(), result: None }), item.timestamp.clone()));
            continue;
        }
        if item.kind == "toolResult" {
            if let Some(at) = item.call_id.as_ref().and_then(|c| sends.get(c)).copied() {
                if let Kind::Agent(entry) = &mut blocks[at].kind {
                    entry.result = Some(item.clone());
                    continue;
                }
            }
        }
        if item.is_instructions() {
            flush!();
            if !item.text.trim().is_empty() {
                blocks.push(Block::new(format!("item:{}", item.id), Kind::Instructions(item.text.clone()), None));
            }
            continue;
        }
        match item.kind.as_str() {
            "message" | "text" => {
                flush!();
                if item.text.trim().is_empty() && item.files.is_empty() {
                    continue;
                }
                if item.role_is("user") {
                    let (text, images) = strip_image_markers(&item.text);
                    if !text.is_empty() {
                        blocks.push(Block::new(format!("item:{}", item.id), Kind::User(text), item.timestamp.clone()));
                    }
                    if !item.files.is_empty() {
                        blocks.push(Block::new(format!("files:{}", item.id), Kind::Files(item.files.clone()), item.timestamp.clone()));
                    }
                    if images > 0 {
                        let note = if images == 1 { "Image attached".to_string() } else { format!("{images} images attached") };
                        blocks.push(Block::new(format!("images:{}", item.id), Kind::Annotation(note), None));
                    }
                } else {
                    blocks.push(Block::new(format!("item:{}", item.id), Kind::Assistant(item.text.clone()), item.timestamp.clone()));
                }
            }
            "file" => {
                flush!();
                if !item.role_is("user") {
                    if let Some(caption) = caption(item) {
                        blocks.push(Block::new(format!("caption:{}", item.id), Kind::Assistant(caption), item.timestamp.clone()));
                    }
                }
                blocks.push(Block::new(format!("item:{}", item.id), Kind::File(item.clone()), item.timestamp.clone()));
            }
            "attachment" => {
                flush!();
                if item.role_is("assistant") {
                    if let Some(caption) = caption(item) {
                        blocks.push(Block::new(format!("caption:{}", item.id), Kind::Assistant(caption), item.timestamp.clone()));
                    }
                }
                let kind = match item.attachment.as_ref().filter(|a| a.is_image()) {
                    Some(attachment) => Kind::Image(attachment.clone()),
                    None => Kind::Annotation("Image attached".into()),
                };
                blocks.push(Block::new(format!("item:{}", item.id), kind, None));
            }
            "notice" => {
                flush!();
                if !item.text.trim().is_empty() {
                    blocks.push(Block::new(format!("item:{}", item.id), Kind::Notice(item.text.trim().into()), None));
                }
            }
            "event" if item.title == "Turn duration" => {
                flush!();
                match blocks.last_mut() {
                    Some(last) if matches!(last.kind, Kind::Assistant(_)) && last.finished.is_none() => {
                        last.finished = Some(item.text.clone());
                    }
                    _ => blocks.push(Block::new(format!("item:{}", item.id), Kind::Annotation(format!("Took {}", item.text)), None)),
                }
            }
            "event" => {
                flush!();
                let text = item.text.trim();
                let kind = if text.is_empty() { Kind::Annotation(item.title.clone()) } else { Kind::Notice(format!("{}: {}", item.title, text)) };
                blocks.push(Block::new(format!("item:{}", item.id), kind, None));
            }
            "context" | "goal" | "done" | "phase" => {}
            kind if focus::is_work(kind) => {
                if asks.breaks(item) && focus {
                    flush!();
                }
                tools.push(item.clone());
            }
            kind => {
                flush!();
                let title = if item.title.trim().is_empty() { "Unknown timeline item".to_string() } else { item.title.trim().to_string() };
                blocks.push(Block::new(format!("item:{}", item.id), Kind::Unknown { title, kind: kind.to_string(), text: item.text.clone() }, item.timestamp.clone()));
            }
        }
    }
    flush!();
    if options.turn_open {
        let answered: std::collections::HashSet<&str> = items.iter().filter(|i| i.kind == "toolResult").filter_map(|i| i.call_id.as_deref()).collect();
        for block in &mut blocks[turn_start..] {
            if let Kind::Work(work) = &mut block.kind {
                work.live = true;
                work.folds = true;
                work.waiting = summary::waiting(&work.entries).into_iter().filter(|e| matches!(e, summary::Entry::Call { call, .. } if call.call_id.as_deref().is_none_or(|c| !answered.contains(c)))).map(|e| e.id().to_string()).collect();
            }
        }
    }
    if options.fold_agents { fold_agents(blocks) } else { blocks }
}

pub fn fold_label(agents: &[&AgentMessage]) -> String {
    let count = agents.len();
    if agents.iter().all(|a| a.kind == "peer") {
        let mut senders: Vec<String> = agents.iter().map(|a| a.chip()).collect();
        senders.dedup();
        if senders.len() == 1 {
            return format!("{count} messages from {}", senders[0]);
        }
        return format!("{count} messages from agents");
    }
    format!("{count} updates")
}

fn fold_agents(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut run: Vec<Block> = Vec::new();
    fn close(out: &mut Vec<Block>, run: &mut Vec<Block>) {
        if run.len() >= 2 {
            let members: Vec<AgentEntry> = run.iter().filter_map(|b| b.incoming_agent().cloned()).collect();
            let agents: Vec<&AgentMessage> = members.iter().map(|m| &m.agent).collect();
            let label = fold_label(&agents);
            let mut senders: Vec<String> = Vec::new();
            for chip in agents.iter().map(|a| a.chip()) {
                if !senders.contains(&chip) {
                    senders.push(chip);
                }
            }
            let id = format!("fold:{}", run[0].id);
            let timestamp = run.last().and_then(|b| b.timestamp.clone());
            out.push(Block::new(id, Kind::AgentFold { label, senders: senders.join(", "), members }, timestamp));
            run.clear();
        } else {
            out.append(run);
        }
    }
    for block in blocks {
        if block.incoming_agent().is_some() {
            run.push(block);
        } else {
            close(&mut out, &mut run);
            out.push(block);
        }
    }
    close(&mut out, &mut run);
    out
}
