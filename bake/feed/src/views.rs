use serde::Deserialize;

pub const MAX_BYTES: u64 = 2 << 20;
pub const MIN_HEIGHT: f32 = 80.0;
pub const MAX_HEIGHT: f32 = 20_000.0;
pub const DEFAULT_HEIGHT: f32 = 320.0;
pub const MAX_FOLLOW_UP: usize = 8_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub name: String,
    pub title: String,
    pub version: u64,
    pub height: u32,
    pub html: String,
    pub state: String,
    pub rev: i64,
}

impl Page {
    pub fn new(name: &str, title: &str, version: u64, height: u32, html: String) -> Page {
        let title = serde_json::from_str::<String>(title).unwrap_or_else(|_| title.to_string());
        Page { name: name.to_string(), title: if title.trim().is_empty() { name.to_string() } else { title }, version, height, html, state: "null".into(), rev: 0 }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Listed {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub updated: String,
}

pub fn clamp_height(height: f32) -> f32 {
    if !height.is_finite() || height <= 0.0 { DEFAULT_HEIGHT } else { height.clamp(MIN_HEIGHT, MAX_HEIGHT) }
}

const CSP: &str = "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' https:; style-src 'unsafe-inline' https:; img-src https: data: blob:; font-src https: data:; connect-src https:; media-src https: data: blob:; worker-src blob:; frame-src 'none'; form-action 'none'; base-uri 'none'";

pub fn document(html: &str, style: &str, state: &str, generation: u64) -> String {
    let state = serde_json::from_str::<serde_json::Value>(state).unwrap_or(serde_json::Value::Null).to_string().replace('<', "\\u003c");
    let head = format!("<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\"><meta name=\"agenthail-generation\" content=\"{generation}\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><style id=\"agenthail-theme\">{style}</style><script type=\"application/json\" id=\"agenthail-state\">{state}</script>");
    let lower = html.to_ascii_lowercase();
    if let Some(at) = tag_end(&lower, "<head") {
        return format!("{}{head}{}", &html[..at], &html[at..]);
    }
    if let Some(at) = tag_end(&lower, "<html") {
        return format!("{}<head>{head}</head>{}", &html[..at], &html[at..]);
    }
    format!("<!doctype html><html><head>{head}</head><body>{html}</body></html>")
}

fn tag_end(lower: &str, tag: &str) -> Option<usize> {
    let start = lower.find(tag)?;
    let next = lower.as_bytes().get(start + tag.len())?;
    if !matches!(next, b'>' | b' ' | b'\t' | b'\n' | b'\r') {
        return None;
    }
    lower[start..].find('>').map(|end| start + end + 1)
}

pub enum Message {
    Height(f32),
    Call { id: u64, body: String },
    Link(String),
    FollowUp(String),
}

pub fn message(raw: &str, generation: u64) -> Option<Message> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("g").and_then(|g| g.as_str()).and_then(|g| g.parse::<u64>().ok()) != Some(generation) {
        return None;
    }
    match value.get("t")?.as_str()? {
        "height" => value.get("h")?.as_f64().map(|h| Message::Height(h as f32)),
        "call" => {
            let id = value.get("id")?.as_u64()?;
            let body = value.get("body")?;
            body.is_object().then(|| Message::Call { id, body: body.to_string() })
        }
        "followUp" => {
            let text = value.get("text")?.as_str()?.trim();
            (!text.is_empty()).then(|| Message::FollowUp(text.chars().take(MAX_FOLLOW_UP).collect()))
        }
        "link" => {
            let url = value.get("url")?.as_str()?;
            (url.starts_with("https://") || url.starts_with("http://")).then(|| Message::Link(url.to_string()))
        }
        _ => None,
    }
}

pub const EDGE_UP: u8 = 1;
pub const EDGE_DOWN: u8 = 2;
pub const EDGE_LEFT: u8 = 4;
pub const EDGE_RIGHT: u8 = 8;

pub fn edges(raw: &str, generation: u64) -> Option<Option<u8>> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("t")?.as_str()? != "edges" {
        return None;
    }
    if value.get("g").and_then(|g| g.as_str()).and_then(|g| g.parse::<u64>().ok()) != Some(generation) {
        return Some(None);
    }
    Some(value.get("e").and_then(|e| e.as_u64()).filter(|e| *e < 16).map(|e| e as u8))
}

pub fn reply_script(id: u64, result: &Result<String, String>) -> String {
    match result {
        Ok(body) => {
            let value = serde_json::from_str::<serde_json::Value>(body).unwrap_or(serde_json::Value::String(body.clone()));
            format!("window.__agenthailReply&&window.__agenthailReply({id},true,{value})")
        }
        Err(error) => format!("window.__agenthailReply&&window.__agenthailReply({id},false,{})", serde_json::json!({ "message": error })),
    }
}

pub fn theme_script(style: &str) -> String {
    format!("(()=>{{const s=document.getElementById('agenthail-theme');if(s)s.textContent={};}})()", serde_json::Value::String(style.to_string()))
}

pub const BRIDGE: &str = r#"(() => {
  const generation = () => {
    const meta = document.querySelector('meta[name="agenthail-generation"]');
    return meta ? meta.content : "";
  };
  const post = (message) => window.ipc.postMessage(JSON.stringify(Object.assign({ g: generation() }, message)));
  const pending = new Map();
  let next = 1;
  window.__agenthailReply = (id, ok, value) => {
    const waiting = pending.get(id);
    if (!waiting) return;
    pending.delete(id);
    if (ok) waiting.resolve(value);
    else waiting.reject(Object.assign(new Error((value && value.message) || "The call failed."), value || {}));
  };
  const call = (body) => new Promise((resolve, reject) => {
    const id = next++;
    pending.set(id, { resolve, reject });
    post({ t: "call", id, body });
  });
  let state = null;
  let stateRead = false;
  const readState = () => {
    if (!stateRead) {
      const saved = document.getElementById("agenthail-state");
      if (!saved) return null;
      stateRead = true;
      try { state = JSON.parse(saved.textContent); } catch (_) { state = null; }
    }
    return state;
  };
  const setState = (value) => {
    state = value === undefined ? null : value;
    stateRead = true;
    return call({ op: "setState", state }).then(() => undefined);
  };
  const followUp = (text) => {
    post({ t: "followUp", text: String(text) });
    return Promise.resolve();
  };
  const open = (url) => post({ t: "link", url: String(url) });
  window.agenthail = Object.freeze({
    read: (tool, args) => call({ op: "read", tool: String(tool), args: args || {} }),
    source: (extension, name) => call({ op: "source", extension: String(extension), source: String(name) }),
    open,
    get state() { return readState(); },
    setState,
    followUp,
  });
  window.openai = Object.freeze({
    get widgetState() { return readState(); },
    setWidgetState: setState,
    sendFollowUpMessage: (message) => followUp(message && typeof message === "object" ? message.prompt : message),
    openExternal: (target) => open(target && typeof target === "object" ? target.href : target),
    get theme() { return getComputedStyle(document.documentElement).colorScheme === "dark" ? "dark" : "light"; },
  });
  let last = 0;
  const report = () => {
    measure();
    const height = Math.ceil(document.documentElement.getBoundingClientRect().height);
    if (height && Math.abs(height - last) > 1) {
      last = height;
      post({ t: "height", h: height });
    }
  };
  const watch = () => {
    report();
    const observer = new ResizeObserver(report);
    observer.observe(document.documentElement);
    if (document.body) observer.observe(document.body);
  };
  let edges = -1;
  let pointer = null;
  const overflows = (element, axis) => {
    const key = axis === "y" ? "overflowY" : "overflowX";
    if (element === document.body && getComputedStyle(document.documentElement)[key] === "visible") return false;
    return /(auto|scroll|overlay)/.test(getComputedStyle(element)[key]);
  };
  const rootScrolls = (axis) => {
    const key = axis === "y" ? "overflowY" : "overflowX";
    return getComputedStyle(document.documentElement)[key] !== "hidden" && (!document.body || getComputedStyle(document.body)[key] !== "hidden");
  };
  const measure = () => {
    const root = document.scrollingElement || document.documentElement;
    let bits = 0;
    const add = (element, isRoot) => {
      const top = element.scrollTop, left = element.scrollLeft;
      const maxTop = element.scrollHeight - element.clientHeight, maxLeft = element.scrollWidth - element.clientWidth;
      if (isRoot ? rootScrolls("y") : overflows(element, "y")) {
        if (top > 0) bits |= 1;
        if (top < maxTop - 1) bits |= 2;
      }
      if (isRoot ? rootScrolls("x") : overflows(element, "x")) {
        if (left > 0) bits |= 4;
        if (left < maxLeft - 1) bits |= 8;
      }
    };
    let element = pointer ? document.elementFromPoint(pointer[0], pointer[1]) : null;
    for (; element; element = element.parentElement) if (element !== root) add(element, false);
    add(root, true);
    if (bits !== edges) {
      edges = bits;
      post({ t: "edges", e: bits });
    }
  };
  document.addEventListener("pointermove", (event) => { pointer = [event.clientX, event.clientY]; measure(); }, { capture: true, passive: true });
  document.addEventListener("scroll", measure, { capture: true, passive: true });
  window.addEventListener("resize", measure);
  window.addEventListener("load", measure);
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", watch);
  else watch();
  window.addEventListener("load", report);
  document.addEventListener("click", (event) => {
    const link = event.target && event.target.closest && event.target.closest("a[href]");
    if (!link) return;
    const url = link.href;
    if (/^https?:/i.test(url)) {
      event.preventDefault();
      post({ t: "link", url });
    }
  }, true);
})();"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_reports_which_ways_it_can_scroll() {
        assert_eq!(edges(r#"{"g":"3","t":"edges","e":5}"#, 3), Some(Some(EDGE_UP | EDGE_LEFT)));
        assert_eq!(edges(r#"{"g":"3","t":"edges","e":0}"#, 3), Some(Some(0)));
        assert_eq!(edges(r#"{"g":"2","t":"edges","e":5}"#, 3), Some(None));
        assert_eq!(edges(r#"{"g":"3","t":"edges","e":99}"#, 3), Some(None));
        assert_eq!(edges(r#"{"g":"3","t":"height","h":40}"#, 3), None);
        assert!(BRIDGE.contains(r#"t: "edges""#));
    }

    #[test]
    fn a_fragment_becomes_a_document_with_the_policy_and_theme_first() {
        let doc = document("<p>hi</p>", ":root{--ah-text:#fff}", "null", 1);
        assert!(doc.starts_with("<!doctype html><html><head><meta charset"), "{doc}");
        assert!(doc.contains("content=\"1\"") && doc.contains("Content-Security-Policy") && doc.contains("--ah-text:#fff") && doc.ends_with("<body><p>hi</p></body></html>"), "{doc}");
    }

    #[test]
    fn a_full_document_gets_the_policy_as_the_first_thing_in_its_head() {
        let doc = document("<!DOCTYPE html><html lang=en><HEAD><title>x</title></HEAD><body>b</body></html>", "", "null", 1);
        let policy = doc.find("Content-Security-Policy").unwrap();
        assert!(doc.find("<HEAD>").unwrap() < policy && policy < doc.find("<title>").unwrap(), "{doc}");
        let headless = document("<html><body>b</body></html>", "", "null", 1);
        assert!(headless.starts_with("<html><head><meta charset"), "{headless}");
        let header = document("<header>not a head</header>", "", "null", 1);
        assert!(header.starts_with("<!doctype html>"), "{header}");
    }

    #[test]
    fn only_known_messages_with_safe_links_are_taken() {
        assert!(matches!(message(r#"{"g":"4","t":"height","h":412.5}"#, 4), Some(Message::Height(h)) if h == 412.5));
        assert!(matches!(message(r#"{"g":"4","t":"call","id":3,"body":{"op":"read","tool":"agenthail_whoami"}}"#, 4), Some(Message::Call { id: 3, ref body }) if body.contains("agenthail_whoami")));
        assert!(message(r#"{"g":"4","t":"call","id":3,"body":"x"}"#, 4).is_none());
        assert!(message(r#"{"g":"4","t":"link","url":"javascript:alert(1)"}"#, 4).is_none());
        assert!(matches!(message(r#"{"g":"4","t":"link","url":"https://example.com"}"#, 4), Some(Message::Link(_))));
        assert!(message("not json", 4).is_none());
        assert!(message(r#"{"g":"3","t":"call","id":1,"body":{}}"#, 4).is_none(), "a message from the page before a reload is dropped");
        assert!(message(r#"{"t":"call","id":1,"body":{}}"#, 4).is_none(), "a message with no generation is dropped");
    }

    #[test]
    fn saved_state_is_data_in_the_head_and_cannot_close_its_script() {
        let doc = document("<p>x</p>", "", r#"{"privateContent":{"note":"</script><script>alert(1)</script>"}}"#, 1);
        assert!(doc.contains(r#"<script type="application/json" id="agenthail-state">{"privateContent":{"note":"\u003c/script>\u003cscript>alert(1)\u003c/script>"}}</script>"#), "{doc}");
        assert!(document("<p>x</p>", "", "not json", 1).contains(r#"id="agenthail-state">null</script>"#));
    }

    #[test]
    fn a_follow_up_is_taken_only_with_text_and_is_capped() {
        assert!(matches!(message(r#"{"g":"4","t":"followUp","text":"  Why did p95 jump?  "}"#, 4), Some(Message::FollowUp(ref t)) if t == "Why did p95 jump?"));
        assert!(message(r#"{"g":"4","t":"followUp","text":"   "}"#, 4).is_none());
        let long = format!(r#"{{"g":"4","t":"followUp","text":"{}"}}"#, "a".repeat(MAX_FOLLOW_UP + 50));
        assert!(matches!(message(&long, 4), Some(Message::FollowUp(ref t)) if t.chars().count() == MAX_FOLLOW_UP));
    }

    #[test]
    fn replies_reach_the_page_as_values_or_errors() {
        assert_eq!(reply_script(2, &Ok(r#"{"a":1}"#.into())), r#"window.__agenthailReply&&window.__agenthailReply(2,true,{"a":1})"#);
        assert!(reply_script(2, &Err("no \"view\"".into())).contains(r#"false,{"message":"no \"view\""}"#));
    }

    #[test]
    fn titles_from_the_header_are_unquoted_and_heights_clamped() {
        assert_eq!(Page::new("sales", "\"Sales \\\"Q3\\\"\"", 2, 200, String::new()).title, "Sales \"Q3\"");
        assert_eq!(Page::new("sales", "", 2, 200, String::new()).title, "sales");
        assert_eq!(clamp_height(0.0), DEFAULT_HEIGHT);
        assert_eq!(clamp_height(10.0), MIN_HEIGHT);
        assert_eq!(clamp_height(f32::NAN), DEFAULT_HEIGHT);
    }
}
