use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub verb: String,
    pub object: String,
    pub code: bool,
}

enum Content {
    Command(String),
    Edit(String),
    Plan,
    Raw,
}

const SUMMARY_KEYS: [&str; 11] = ["description", "file_path", "path", "pattern", "query", "url", "prompt", "subject", "message", "title", "name"];

const AGENTHAIL: [(&str, &str); 32] = [
    ("alias", "Name session"),
    ("answer", "Answer request"),
    ("archive", "Archive session"),
    ("ask", "Ask"),
    ("brief", "Catch up"),
    ("browser", "Use browser"),
    ("capabilities", "Check capabilities"),
    ("channel", "Read channel"),
    ("channel_send", "Post to channel"),
    ("coordinator", "Find coordinator"),
    ("create", "Start session"),
    ("end_turn", "End turn"),
    ("goal", "Set goal"),
    ("history", "Read history"),
    ("interrupt", "Interrupt session"),
    ("ledger_read", "Read ledger"),
    ("ledger_write", "Update ledger"),
    ("pr", "Link pull request"),
    ("projects", "List projects"),
    ("queue", "Check queue"),
    ("read", "Read session"),
    ("relay", "Relay"),
    ("report", "Report"),
    ("requests", "List requests"),
    ("result", "Read result"),
    ("send", "Message"),
    ("session_settings", "Session settings"),
    ("sessions", "List sessions"),
    ("simulator", "Use simulator"),
    ("steer", "Steer session"),
    ("wait", "Wait"),
    ("whoami", "Check identity"),
];

fn input(text: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str(text) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    }
}

fn decode(inner: &str) -> String {
    let mut raw = inner.replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t");
    for _ in 0..6 {
        if let Ok(value) = serde_json::from_str::<String>(&format!("\"{raw}\"")) {
            return value;
        }
        raw.pop();
    }
    String::new()
}

fn quoted_at(text: &str, start: usize) -> (String, usize) {
    let rest = &text[start + 1..];
    let mut escaped = false;
    for (at, c) in rest.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return (decode(&rest[..at]), start + 1 + at + 1),
            _ => {}
        }
    }
    (decode(rest), text.len())
}

pub(crate) fn shortened(text: &str) -> Option<Map<String, Value>> {
    let lead = text.len() - text.trim_start().len();
    if !text[lead..].starts_with('{') {
        return None;
    }
    let mut out = Map::new();
    let (mut depth, mut at) = (0usize, lead);
    let (mut key, mut value_next): (Option<String>, bool) = (None, false);
    let mut list: Option<(String, Vec<Value>)> = None;
    while let Some(c) = text[at..].chars().next() {
        match c {
            '"' => {
                let (found, next) = quoted_at(text, at);
                if let (2, Some((_, items))) = (depth, list.as_mut()) {
                    items.push(Value::String(found));
                } else if depth == 1 {
                    match key.take() {
                        Some(k) if value_next => {
                            out.entry(k).or_insert(Value::String(found));
                            value_next = false;
                        }
                        _ => key = Some(found),
                    }
                }
                at = next;
                continue;
            }
            ':' if depth == 1 && key.is_some() => value_next = true,
            '{' | '[' => {
                depth += 1;
                if depth == 2 && c == '[' && value_next {
                    list = key.take().map(|k| (k, Vec::new()));
                } else if depth > 2 {
                    list = None;
                }
                if depth > 1 && value_next {
                    key = None;
                    value_next = false;
                }
            }
            '}' | ']' => {
                if depth == 2 {
                    if let Some((k, items)) = list.take() {
                        out.entry(k).or_insert(Value::Array(items));
                    }
                }
                depth = depth.saturating_sub(1);
            }
            ',' if depth == 1 => {
                key = None;
                value_next = false;
            }
            _ => {}
        }
        at += c.len_utf8();
    }
    if let Some((k, items)) = list {
        out.entry(k).or_insert(Value::Array(items));
    }
    Some(out)
}

fn string<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

fn filled<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    string(input, key).filter(|s| !s.trim().is_empty())
}

fn first_line(text: &str) -> String {
    text.split(['\n', '\r']).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

fn base(path: &str) -> String {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_string()
}

fn argv(value: &Value) -> Option<String> {
    let parts: Vec<&str> = value.as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?;
    match parts.as_slice() {
        [] => None,
        [shell, flag, script] if matches!(*flag, "-c" | "-lc") && ["sh", "bash", "zsh"].contains(&base(shell).as_str()) => Some(script.to_string()),
        _ => Some(parts.join(" ")),
    }
}

fn command(input: &Map<String, Value>) -> Option<String> {
    string(input, "command").or_else(|| string(input, "cmd")).map(str::to_string).or_else(|| input.get("command").and_then(argv))
}

pub(crate) fn command_of(text: &str) -> Option<String> {
    command(&input(text).or_else(|| shortened(text))?)
}

fn content(name: &str, input: &Map<String, Value>) -> Content {
    if let Some(command) = command(input) {
        return Content::Command(command);
    }
    let path = string(input, "file_path").or_else(|| string(input, "path"));
    let before = string(input, "old_string").or_else(|| string(input, "oldText"));
    let after = string(input, "new_string").or_else(|| string(input, "newText"));
    if let (Some(path), Some(_), Some(_)) = (path, before, after) {
        return Content::Edit(path.to_string());
    }
    if (name == "TodoWrite" || name.ends_with("update_plan")) && (input.get("todos").is_some_and(Value::is_array) || input.get("plan").is_some_and(Value::is_array)) {
        return Content::Plan;
    }
    Content::Raw
}

fn agenthail_tool(name: &str) -> Option<&'static str> {
    let tool = name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")).map(|(_, tool)| tool).unwrap_or(name);
    let tool = tool.strip_prefix("agenthail_")?;
    AGENTHAIL.iter().find(|(id, _)| *id == tool).map(|(_, plain)| *plain)
}

pub fn title(name: &str) -> String {
    if let Some(plain) = agenthail_tool(name) {
        return plain.to_string();
    }
    match name {
        "Read" | "read_file" => "Read file".into(),
        "Write" | "write_file" => "Write file".into(),
        "Grep" | "Glob" => "Search files".into(),
        "WebSearch" => "Search the web".into(),
        "WebFetch" => "Open webpage".into(),
        "Agent" | "Task" => "Delegate to agent".into(),
        "TaskCreate" => "Add task".into(),
        "TaskUpdate" => "Update task".into(),
        "AskUserQuestion" | "request_user_input" => "Ask you".into(),
        _ => name.replace("functions.", "").replace("mcp__", "").replace("__", " · ").replace('_', " "),
    }
}

fn verb(name: &str) -> String {
    match name {
        "Read" | "read_file" | "NotebookRead" | "view_image" => "Read".into(),
        "Write" | "write_file" => "Write".into(),
        "MultiEdit" | "NotebookEdit" | "apply_patch" => "Edit".into(),
        "Grep" | "Glob" | "LS" | "ToolSearch" => "Search".into(),
        "WebSearch" | "web_search" => "Search the web".into(),
        "WebFetch" => "Open".into(),
        "Agent" | "Task" | "spawn_agent" => "Delegate".into(),
        _ => title(name),
    }
}

fn questions(input: &Map<String, Value>) -> Vec<&Map<String, Value>> {
    input.get("questions").and_then(Value::as_array).map(|qs| qs.iter().filter_map(Value::as_object).filter(|q| filled(q, "question").is_some()).collect()).unwrap_or_default()
}

const ASKS: [&str; 2] = ["AskUserQuestion", "request_user_input"];

fn first_question(text: &str) -> Option<String> {
    let at = text.find("\"question\"")?;
    let rest = &text[at + "\"question\"".len()..];
    let colon = rest.find(':').filter(|c| rest[..*c].trim().is_empty())?;
    let after = &rest[colon + 1..];
    let lead = after.len() - after.trim_start().len();
    let start = text.len() - after.len() + lead;
    text[start..].starts_with('"').then(|| quoted_at(text, start).0).filter(|q| !q.trim().is_empty())
}

fn summary(name: &str, parsed: Option<&Map<String, Value>>, text: &str) -> String {
    let Some(input) = parsed.cloned() else {
        return if text.is_empty() { "No input parameters".into() } else { text.to_string() };
    };
    if name == "TaskUpdate" {
        if let Some(id) = string(&input, "taskId") {
            let status = string(&input, "status").map(|s| s.replace('_', " "));
            return std::iter::once(format!("Task {id}")).chain(status).collect::<Vec<_>>().join(" · ");
        }
    }
    if name == "TaskCreate" {
        if let Some(subject) = string(&input, "subject").filter(|s| !s.is_empty()) {
            return subject.to_string();
        }
    }
    if ASKS.contains(&name) {
        if let Some(q) = questions(&input).first().and_then(|q| string(q, "question")).map(str::to_string).or_else(|| first_question(text)) {
            return q;
        }
    }
    if name == "SendUserFile" {
        if let Some(caption) = filled(&input, "caption") {
            return caption.to_string();
        }
        let files: Vec<String> = input.get("files").and_then(Value::as_array).map(|f| f.iter().filter_map(Value::as_str).map(base).collect()).unwrap_or_default();
        return if files.is_empty() { "Sent a file".into() } else { files.join(", ") };
    }
    let mut keys: Vec<&str> = input.keys().map(String::as_str).collect();
    keys.sort_unstable();
    if let Some(value) = SUMMARY_KEYS.iter().copied().chain(keys).find_map(|k| filled(&input, k)) {
        return value.to_string();
    }
    match input.len() {
        0 => "No input parameters".into(),
        1 => "1 field".into(),
        n => format!("{n} fields"),
    }
}

fn patched_files(input: Option<&Map<String, Value>>, text: &str) -> Vec<String> {
    let patch = input.and_then(|i| string(i, "input").or_else(|| string(i, "patch"))).unwrap_or(text);
    patch
        .lines()
        .filter_map(|l| ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|p| l.strip_prefix(p)))
        .map(|p| base(p.trim()))
        .collect()
}

pub fn line(name: &str, text: &str) -> Line {
    let parsed = input(text).or_else(|| shortened(text));
    let content = parsed.as_ref().map(|i| content(name, i)).unwrap_or(Content::Raw);
    match content {
        Content::Command(command) => {
            let intent = parsed.as_ref().filter(|_| !matches!(name, "TaskCreate" | "TaskUpdate")).and_then(|i| filled(i, "description"));
            match intent {
                Some(intent) => Line { verb: "Run".into(), object: intent.to_string(), code: false },
                None => Line { verb: "Run".into(), object: first_line(&command), code: true },
            }
        }
        Content::Edit(path) => Line { verb: "Edit".into(), object: base(&path), code: true },
        Content::Plan => Line { verb: "Update plan".into(), object: String::new(), code: false },
        Content::Raw => {
            let verb = verb(name);
            if name == "apply_patch" {
                return Line { verb, object: patched_files(parsed.as_ref(), text).join(", "), code: true };
            }
            if let Some(i) = &parsed {
                if let Some(pattern) = string(i, "pattern") {
                    return Line { verb, object: pattern.to_string(), code: true };
                }
                if let Some(path) = ["file_path", "path", "notebook_path"].iter().find_map(|k| string(i, k)) {
                    return Line { verb, object: base(path), code: true };
                }
            }
            let structured = parsed.is_none() && (serde_json::from_str::<Value>(text).is_ok() || text.trim_start().starts_with('['));
            let object = if structured { String::new() } else { first_line(&summary(name, parsed.as_ref(), text)) };
            Line { verb, object: if object == "No input parameters" { String::new() } else { object }, code: false }
        }
    }
}

fn quoted(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn json(value: &Value, indent: &str) -> String {
    let inner = format!("{indent}  ");
    match value {
        Value::String(s) => quoted(s),
        Value::Array(a) if a.is_empty() => "[]".into(),
        Value::Array(a) => format!("[\n{}\n{indent}]", a.iter().map(|v| format!("{inner}{}", json(v, &inner))).collect::<Vec<_>>().join(",\n")),
        Value::Object(o) if o.is_empty() => "{}".into(),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            format!("{{\n{}\n{indent}}}", keys.iter().map(|k| format!("{inner}{}: {}", quoted(k), json(&o[*k], &inner))).collect::<Vec<_>>().join(",\n"))
        }
        other => other.to_string(),
    }
}

pub fn readable_input(name: &str, text: &str) -> String {
    let Some(input) = input(text).filter(|i| !i.is_empty()) else {
        return text.to_string();
    };
    if ASKS.contains(&name) {
        let asked = questions(&input);
        if !asked.is_empty() {
            return asked
                .iter()
                .map(|q| {
                    let multi = q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false);
                    let head = format!("{}{}", string(q, "question").unwrap_or_default(), if multi { " (choose any)" } else { "" });
                    let options = q.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).filter_map(|o| {
                        let label = string(o, "label")?;
                        Some(match filled(o, "description") {
                            Some(d) => format!("• {label}: {d}"),
                            None => format!("• {label}"),
                        })
                    });
                    std::iter::once(head).chain(options).collect::<Vec<_>>().join("\n")
                })
                .collect::<Vec<_>>()
                .join("\n\n");
        }
    }
    let command_key = ["command", "cmd"].into_iter().find(|k| input.get(*k).is_some_and(Value::is_string)).or_else(|| input.get("command").and_then(argv).map(|_| "command"));
    let mut lines: Vec<String> = command_key.and_then(|_| command(&input)).map(|c| format!("$ {c}")).into_iter().collect();
    let mut keys: Vec<&String> = input.keys().filter(|k| Some(k.as_str()) != command_key).collect();
    keys.sort();
    for key in keys {
        let value = &input[key];
        lines.push(format!("{key}: {}", value.as_str().map(str::to_string).unwrap_or_else(|| json(value, ""))));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(verb: &str, object: &str, code: bool) -> Line {
        Line { verb: verb.into(), object: object.into(), code }
    }

    #[test]
    fn a_command_reads_as_its_description_or_its_first_line() {
        assert_eq!(line("Bash", r#"{"command":"swift test --filter ReconnectTests","description":"Run the reconnect tests"}"#), l("Run", "Run the reconnect tests", false));
        assert_eq!(line("Bash", r#"{"command":"swift build\n--target Reconnect","timeout":120000}"#), l("Run", "swift build", true));
        assert_eq!(line("Bash", r#"{"command":"ls","description":"   "}"#), l("Run", "ls", true));
        assert_eq!(line("functions.exec_command", r#"{"command":["bash","-lc","ls"],"cmd":"ls -la"}"#), l("Run", "ls -la", true));
        assert_eq!(line("shell", r#"{"command":["/bin/bash","-lc","go test ./...\necho done"],"workdir":"/w"}"#), l("Run", "go test ./...", true));
        assert_eq!(line("shell", r#"{"command":["git","status"]}"#), l("Run", "git status", true));
        assert_eq!(readable_input("shell", r#"{"command":["bash","-lc","ls"],"workdir":"/w"}"#), "$ ls\nworkdir: /w");
    }

    #[test]
    fn agenthail_tools_read_by_their_plain_names() {
        assert_eq!(line("mcp__agenthail__agenthail_read", r#"{"sessionId":"@lead"}"#), l("Read session", "@lead", false));
        assert_eq!(line("mcp__agenthail__agenthail_ledger_write", r#"{"op":"work"}"#), l("Update ledger", "work", false));
        assert_eq!(line("agenthail_whoami", "{}"), l("Check identity", "", false));
        assert_eq!(line("mcp__agenthail__agenthail_unknown", "{}").verb, "agenthail · agenthail unknown");
    }

    #[test]
    fn other_tools_match_the_mac_app() {
        assert_eq!(line("Edit", r#"{"file_path":"/work/Sources/App.swift","old_string":"a","new_string":"b"}"#), l("Edit", "App.swift", true));
        assert_eq!(line("Read", r#"{"file_path":"/work/README.md","limit":40}"#), l("Read", "README.md", true));
        assert_eq!(line("Grep", r#"{"pattern":"Collapse activity","path":"/work/native"}"#), l("Search", "Collapse activity", true));
        assert_eq!(line("WebSearch", r#"{"query":"swiftui scroll position"}"#), l("Search the web", "swiftui scroll position", false));
        assert_eq!(line("Agent", r#"{"description":"Find the callers","prompt":"Look"}"#), l("Delegate", "Find the callers", false));
        assert_eq!(line("TodoWrite", r#"{"todos":[{"content":"Verify","status":"in_progress"}]}"#), l("Update plan", "", false));
        assert_eq!(line("request_user_input", r#"{"questions":[{"question":"Which branch?","header":"Branch"}]}"#), l("Ask you", "Which branch?", false));
        assert_eq!(line("AskUserQuestion", "{\"questions\":[{\"question\":\"Which col"), l("Ask you", "Which col", false));
        assert_eq!(line("TaskUpdate", r#"{"taskId":"2","status":"in_progress"}"#), l("Update task", "Task 2 · in progress", false));
        assert_eq!(line("apply_patch", "*** Begin Patch\n*** Update File: a/b.swift\n*** Add File: c.md\n*** End Patch"), l("Edit", "b.swift, c.md", true));
        assert_eq!(line("mcp__xcode__build_sim", r#"{"count":3,"flag":true}"#), l("xcode · build sim", "2 fields", false));
        assert_eq!(line("custom", "a custom payload\nsecond line"), l("custom", "a custom payload", false));
        assert_eq!(line("custom", ""), l("custom", "", false));
    }

    #[test]
    fn no_label_is_a_raw_brace() {
        for (name, text) in [("Bash", "{\n  \"command\": \"ls\"\n}"), ("mcp__agenthail__agenthail_read", "{\n  \"sessionId\": \"x\"\n}"), ("mcp__s__t", "{}")] {
            let shown = line(name, text);
            assert!(!shown.verb.contains('{') && !shown.object.contains('{'), "{name}: {shown:?}");
        }
    }

    #[test]
    fn shortened_input_reads_by_the_fields_that_arrived() {
        assert_eq!(line("Bash", "{\n  \"command\": \"cargo test -q\",\n  \"description\": \"Run the feed tests\",\n  \"timeout\": 6"), l("Run", "Run the feed tests", false));
        assert_eq!(line("Bash", "{\n  \"command\": \"echo \\\"hi\\\" && ls -la /very/long/pa"), l("Run", "echo \"hi\" && ls -la /very/long/pa", true));
        assert_eq!(line("Bash", "{\"command\": \"tab\\"), l("Run", "tab", true));
        assert_eq!(line("mcp__agenthail__agenthail_read", "{\n  \"sessionId\": \"@lead\",\n  \"bef"), l("Read session", "@lead", false));
        assert_eq!(line("mcp__agenthail__agenthail_send", "{\n  \"message\": \"Audit é done and the rest was cut"), l("Message", "Audit é done and the rest was cut", false));
        assert_eq!(line("mcp__s__t", "{\n  \"nested\": {\"a\": 1"), l("s · t", "", false));
        assert_eq!(line("mcp__s__t", "{"), l("s · t", "", false));
        assert_eq!(line("shell", "{\"command\":[\"bash\",\"-lc\",\"agenthail send @collab 'long rep"), l("Run", "agenthail send @collab 'long rep", true));
        assert_eq!(line("shell", "{\"command\":[\"git\",\"status\"],\"workdir\":\"/w"), l("Run", "git status", true));
        assert_eq!(line("shell", "{\"command\":[[\"x\"]],\"description\":\"Nested"), l("shell", "Nested", false));
        assert_eq!(line("mcp__agenthail__agenthail_send", "{\"metadata\":{\"target\":\"@other\",\"command\":\"rm\"},\"message\":\"Hi"), l("Message", "Hi", false));
        assert_eq!(shortened("{\"metadata\":{\"target\":\"@other\"},\"list\":[\"a\",\"b\"],\"message\":\"Hi").map(|m| m.keys().cloned().collect::<Vec<_>>()), Some(vec!["list".to_string(), "message".to_string()]), "top-level strings and string lists, nothing nested");
        assert_eq!(line("Bash", "{\"description\": \"two\nlines\", \"command\": \"ls -la /tm"), l("Run", "two\nlines", false));
        assert_eq!(line("Bash", "{\"note\": \"a\tb\", \"command\": \"ls -la /tm"), l("Run", "ls -la /tm", true));
    }

    #[test]
    fn json_that_is_not_an_object_reads_as_no_detail() {
        assert_eq!(line("custom", r#"[{"command":"ls"}]"#), l("custom", "", false));
        assert_eq!(line("custom", "[{\"command\":\"l"), l("custom", "", false));
        assert_eq!(line("custom", "42"), l("custom", "", false));
    }

    #[test]
    fn the_input_reads_as_command_then_fields() {
        assert_eq!(readable_input("Bash", r#"{"description":"List","command":"ls -la","timeout":5}"#), "$ ls -la\ndescription: List\ntimeout: 5");
        assert_eq!(readable_input("custom", r#"{"nested":{"b":[1,"x"],"a":{}}}"#), "nested: {\n  \"a\": {},\n  \"b\": [\n    1,\n    \"x\"\n  ]\n}");
        assert_eq!(readable_input("custom", "plain"), "plain");
        assert_eq!(
            readable_input("AskUserQuestion", r#"{"questions":[{"question":"Which?","multiSelect":true,"options":[{"label":"Red","description":"Warm"},{"label":"Blue"}]}]}"#),
            "Which? (choose any)\n• Red: Warm\n• Blue"
        );
    }
}
