use agenthail_ui::nav::ProjectView;

use super::Feature;
use crate::kinds::*;
use crate::ui::keys;
use crate::commands::{Command, Group};

pub struct Project;

pub const FEATURE: Feature = Feature { pages: &[&Project], commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("addProject", "Add a project", |s, _| {
        crate::over::projects::add(s);
        true
    }),
    Command::new("showDecisions", "Decisions for this project", |s, _| crate::over::open_decisions(s)).fixed_keys("shift+mod+e"),
    Command::new("togglePin", "Pin or unpin the current project", |s, _| {
        if let Some(key) = keys::current_project(s) {
            crate::over::projects::toggle_pin(s, &key);
        }
        true
    })
    .keys("shift+mod+p")
    .group(Group::View)
    .menu("View", "Pin or Unpin Project"),
];

fn parts(at: &Route) -> Option<(&str, ProjectView)> {
    Some((at.project_key()?, at.view()?))
}

pub(super) fn name(s: &App, key: &str) -> String {
    s.ov.d.project(key).map(|p| p.name.clone()).unwrap_or_else(|| key.rsplit('/').next().unwrap_or(key).to_string())
}

impl Kind for Project {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::PROJECT
    }

    fn opens(&self, at: &Route) -> bool {
        parts(at).is_some()
    }

    fn title(&self, s: &App, at: &Route) -> String {
        let Some((key, view)) = parts(at) else { return String::new() };
        let name = name(s, key);
        match view {
            ProjectView::Overview => name,
            ProjectView::Decisions => format!("{name} · Decisions"),
            ProjectView::Work => format!("{name} · Work"),
            ProjectView::Page(slot) => format!("{name} · {}", super::app_page::name(s, &slot)),
        }
    }

    fn mark(&self, s: &App, at: &Route) -> Mark {
        match parts(at) {
            Some((key, view)) if !matches!(view, ProjectView::Page(_)) => Mark::Avatar(name(s, key)),
            _ => super::app_page::MARK,
        }
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, at: &Route, d: &mut Drawing) -> El {
        let Some((key, view)) = parts(at) else { return rune::col() };
        let k = rune_kit::KitCx::kit(cx);
        rune_kit::KitCx::with_kit(cx, d.chrome, |cx| match view {
            ProjectView::Overview => crate::over::overview::page(s, cx, key, &k),
            ProjectView::Decisions => crate::over::decisions_page::view(s, cx, key, &k),
            ProjectView::Work => crate::over::lanes::shown(s).map_or_else(rune::col, |l| crate::over::lanes::view(s, cx, &l, &k)),
            ProjectView::Page(slot) => crate::over::extension_page::page(s, cx, &crate::over::nav::entry_of(&slot), &k),
        })
    }

    fn arrive(&self, s: &mut App, at: &Route) {
        let Some((key, view)) = parts(at) else { return };
        crate::fetch_ledger(s, key);
        if let Some(lead) = crate::over::lead_of(s, key) {
            let lead = feed::composer::current(&s.rekeyed, &lead).to_string();
            crate::load_pane(s, &lead);
            crate::fetch_requests(s, &lead);
        }
        if matches!(view, ProjectView::Page(_)) {
            crate::over::extensions::arrived(s);
        }
    }

    fn leave(&self, s: &mut App, at: &Route) {
        if let (Some((key, _)), Some(now)) = (parts(at), crate::quiet::stamp(s)) {
            s.ov.looked.insert(key.to_string(), now);
        }
    }

    fn refresh(&self, s: &mut App, at: &Route) {
        self.arrive(s, at);
    }

    fn project(&self, _: &App, at: &Route) -> Option<String> {
        parts(at).map(|(key, _)| key.to_string())
    }

    fn row(&self, _: &App, at: &Route) -> Option<String> {
        parts(at).map(|(key, _)| crate::shell::rows::project_key(key))
    }

    fn scrolls(&self, s: &App, at: &Route) -> Option<Under> {
        match parts(at)?.1 {
            ProjectView::Overview => Under::list("board"),
            ProjectView::Decisions => Under::list("decisions-page"),
            ProjectView::Work => Under::list("lanes"),
            ProjectView::Page(_) => super::app_page::AppPage.scrolls(s, at),
        }
    }

    fn put_down(&self, s: &mut App) {
        for draft in s.ov.projects.lead_drafts.values_mut() {
            draft.focused = false;
        }
    }
}
