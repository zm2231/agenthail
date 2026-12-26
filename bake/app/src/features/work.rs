use agenthail_ui::nav::WorkKey;
use rune::Key;

use super::Feature;
use crate::kinds::*;

pub struct Work;

pub const FEATURE: Feature = Feature { pages: &[&Work], ..Feature::NONE };

fn item(at: &Route) -> Option<WorkKey> {
    at.work_key()
}

impl Kind for Work {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::WORK
    }

    fn opens(&self, at: &Route) -> bool {
        item(at).is_some()
    }

    fn title(&self, s: &App, at: &Route) -> String {
        let Some(key) = item(at) else { return String::new() };
        s.ov.d.work.get(&key).map(|w| crate::over::ui::short_title(&crate::over::plain(&w.text), 40)).unwrap_or_else(|| key.id.clone())
    }

    fn mark(&self, _: &App, _: &Route) -> Mark {
        Mark::Glyph(Glyph(&rune_theme_opencode::icons::CHECKLIST))
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
        let Some(key) = item(at) else { return rune::col() };
        let k = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| crate::over::work::view(s, cx, &key, d.layer, &k))
    }

    fn arrive(&self, s: &mut App, at: &Route) {
        if let Some(key) = item(at) {
            crate::over::worksearch::reread(s, &key);
        }
    }

    fn project(&self, s: &App, at: &Route) -> Option<String> {
        s.ov.d.work.get(&item(at)?).map(|w| w.project.clone())
    }

    fn ledger(&self, _: &App, at: &Route) -> Option<String> {
        item(at).map(|key| key.ledger)
    }

    fn scrolls(&self, _: &App, at: &Route) -> Option<Under> {
        let key = item(at)?;
        Under::list(format!("work-{}-{}", key.ledger, key.id))
    }

    fn key(&self, s: &mut App, at: &Route, ev: &KeyEvent, _: &mut Tx) -> bool {
        use feed::derive::phase;
        let Key::Text(t) = &ev.key else { return false };
        let verdict = match t.to_lowercase().as_str() {
            "a" => feed::review::Verdict::Approve,
            "c" => feed::review::Verdict::Reject,
            _ => return false,
        };
        if let Some(key) = item(at).filter(|key| s.ov.d.work.get(key).is_some_and(|w| phase(w) == phase::CHECK)) {
            crate::over::review_key(s, &key, verdict);
        }
        true
    }
}
