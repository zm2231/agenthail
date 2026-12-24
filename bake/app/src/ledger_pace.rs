use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};


use crate::App;

#[cfg(not(test))]
pub const OFF_SCREEN_EVERY: Duration = Duration::from_secs(15);
#[cfg(test)]
pub const OFF_SCREEN_EVERY: Duration = Duration::from_millis(600);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnScreen {
    all: bool,
    projects: HashSet<String>,
}

impl OnScreen {
    #[cfg(test)]
    pub fn of(projects: &[&str]) -> OnScreen {
        OnScreen { all: false, projects: projects.iter().map(|p| p.to_string()).collect() }
    }

    #[cfg(test)]
    pub fn every(&self) -> bool {
        self.all
    }

    fn has(&self, id: &str, key: &str) -> bool {
        self.all || self.projects.contains(id) || self.projects.contains(key)
    }
}

pub fn on_screen(s: &App) -> OnScreen {
    let mut screen = OnScreen::default();
    for at in s.chats.iter().filter(|p| crate::shell::splits::shows(s, p.id)).filter_map(|p| p.nav.route()) {
        let kind = crate::kinds::of(at);
        screen.all |= kind.shows_every_project();
        screen.projects.extend(kind.ledger(s, at));
    }
    for id in crate::ui::window::shown_sessions(s) {
        if let Some(project) = crate::session(s, &id).map(|x| x.project_key()).filter(|p| !p.is_empty()) {
            screen.projects.insert(project);
        }
    }
    screen
}

pub fn follow(s: &mut App) {
    let screen = on_screen(s);
    if screen != s.ledger_screen {
        s.ledger_screen = screen.clone();
        crate::ask_overview(s, crate::Ask::Shown(screen));
    }
}

#[derive(Default)]
pub struct Pace {
    screen: OnScreen,
    dirty: HashMap<String, (String, Instant)>,
    read: HashMap<String, Instant>,
}

impl Pace {
    pub fn changed(&mut self, id: String, key: String, now: Instant) -> bool {
        if self.screen.has(&id, &key) {
            return true;
        }
        self.dirty.entry(id).or_insert((key, now));
        false
    }

    pub fn show(&mut self, screen: OnScreen) -> Vec<String> {
        self.screen = screen;
        let shown: Vec<String> = self.dirty.iter().filter(|(id, (key, _))| self.screen.has(id, key)).map(|(id, _)| id.clone()).collect();
        for id in &shown {
            self.dirty.remove(id);
        }
        shown
    }

    fn due_at(&self, id: &str, since: Instant) -> Instant {
        self.read.get(id).map_or(since, |at| since.max(*at)) + OFF_SCREEN_EVERY
    }

    pub fn due(&mut self, now: Instant) -> Vec<String> {
        let due: Vec<String> = self.dirty.iter().filter(|(id, (_, since))| self.due_at(id, *since) <= now).map(|(id, _)| id.clone()).collect();
        for id in &due {
            self.dirty.remove(id);
        }
        due
    }

    pub fn next(&self) -> Option<Instant> {
        self.dirty.iter().map(|(id, (_, since))| self.due_at(id, *since)).min()
    }

    pub fn read(&mut self, id: &str, at: Instant) {
        self.dirty.remove(id);
        self.read.insert(id.to_string(), at);
    }
}
