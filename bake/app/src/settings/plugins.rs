//! Which plugins there are, what each one does, and whether it's on.
use std::time::{Duration, Instant};

use rune::{El, text};
use rune_kit::Kit;

use super::Prefs;
use super::parts::{self, line, section, switch};
use crate::plugins::{self, Installed};

const LOOK_EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Form {
    list: Vec<Installed>,
    looked: Option<Instant>,
    trouble: Option<String>,
}

#[cfg(test)]
pub static HIDDEN_FOR_TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a person can see the list. It's read again as soon as they can.
fn seen(s: &Prefs) -> bool {
    #[cfg(test)]
    let open = !HIDDEN_FOR_TEST.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(test))]
    let open = super::visible() || std::env::args().any(|a| a == "--window");
    open && s.tab == super::GENERAL_TAB
}

pub fn poll(s: &mut Prefs) -> bool {
    if !seen(s) {
        s.plugins.looked = None;
        return false;
    }
    if s.plugins.looked.is_some_and(|at| !agenthail_ui::wake::due(at + LOOK_EVERY)) {
        return false;
    }
    s.plugins.looked = Some(Instant::now());
    agenthail_ui::wake::due(Instant::now() + LOOK_EVERY);
    let list = plugins::dir().map(|dir| plugins::installed(&dir)).unwrap_or_default();
    let changed = list != s.plugins.list;
    s.plugins.list = list;
    changed
}

fn flip(s: &mut Prefs, name: &str, on: bool) {
    let done = plugins::dir().ok_or("there's no home folder".to_string()).and_then(|dir| plugins::turn(&dir, name, on));
    s.plugins.trouble = done.err().map(|why| format!("Nothing was changed: {why}."));
    s.plugins.looked = None;
    poll(s);
}

pub fn page(s: &Prefs, k: &Kit) -> El {
    let rows = s.plugins.list.iter().map(|p| {
        let (name, on) = (p.name.clone(), p.on);
        let control = switch(&format!("plugin-{}", p.name), &p.title, on, false, move |s: &mut Prefs| flip(s, &name, !on), k);
        line(&p.title, Some(p.about()), control, k)
    });
    let mut rows: Vec<El> = rows.collect();
    if rows.is_empty() {
        rows.push(line("No plugins yet", None, rune::el(), k));
    }
    let footer = "Each is a folder in ~/.agenthail/plugins. One that's off keeps its files, and the app's own page comes back.";
    let mut out = parts::page().child(section("Plugins", rows, Some(footer.into()), k));
    if let Some(trouble) = &s.plugins.trouble {
        out = out.child(text(trouble.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::fail()).wrap().px(4.0));
    }
    out
}
