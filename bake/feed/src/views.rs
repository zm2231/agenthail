use serde::Deserialize;

pub const MAX_BYTES: u64 = 2 << 20;
pub const MIN_HEIGHT: f32 = 80.0;
pub const MAX_HEIGHT: f32 = 20_000.0;
pub const DEFAULT_HEIGHT: f32 = 320.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub name: String,
    pub title: String,
    pub version: u64,
    pub height: u32,
    pub html: String,
}

impl Page {
    pub fn new(name: &str, title: &str, version: u64, height: u32, html: String) -> Page {
        let title = serde_json::from_str::<String>(title).unwrap_or_else(|_| title.to_string());
        Page { name: name.to_string(), title: if title.trim().is_empty() { name.to_string() } else { title }, version, height, html }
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

pub fn document(html: &str, style: &str, generation: u64) -> String {
    let head = format!("<meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\"><meta name=\"agenthail-generation\" content=\"{generation}\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><style id=\"agenthail-theme\">{style}</style>");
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
        "link" => {
            let url = value.get("url")?.as_str()?;
            (url.starts_with("https://") || url.starts_with("http://")).then(|| Message::Link(url.to_string()))
        }
        _ => None,
    }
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
  window.agenthail = Object.freeze({
    read: (tool, args) => call({ op: "read", tool: String(tool), args: args || {} }),
    source: (extension, name) => call({ op: "source", extension: String(extension), source: name ? String(name) : "" }),
    open: (url) => post({ t: "link", url: String(url) }),
  });
  let last = 0;
  const report = () => {
    const root = document.documentElement;
    const height = Math.ceil(Math.max(root.scrollHeight, document.body ? document.body.scrollHeight : 0));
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
    fn a_fragment_becomes_a_document_with_the_policy_and_theme_first() {
        let doc = document("<p>hi</p>", ":root{--ah-text:#fff}", 1);
        assert!(doc.starts_with("<!doctype html><html><head><meta charset"), "{doc}");
        assert!(doc.contains("content=\"1\"") && doc.contains("Content-Security-Policy") && doc.contains("--ah-text:#fff") && doc.ends_with("<body><p>hi</p></body></html>"), "{doc}");
    }

    #[test]
    fn a_full_document_gets_the_policy_as_the_first_thing_in_its_head() {
        let doc = document("<!DOCTYPE html><html lang=en><HEAD><title>x</title></HEAD><body>b</body></html>", "", 1);
        let policy = doc.find("Content-Security-Policy").unwrap();
        assert!(doc.find("<HEAD>").unwrap() < policy && policy < doc.find("<title>").unwrap(), "{doc}");
        let headless = document("<html><body>b</body></html>", "", 1);
        assert!(headless.starts_with("<html><head><meta charset"), "{headless}");
        let header = document("<header>not a head</header>", "", 1);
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
