use super::Feature;
use crate::kinds::*;
use agenthail_ui::{form, icons};
use crate::over::search;
use crate::ui::{keys, window};
use crate::commands::{Command, Group, Menu};

pub struct Chat;

pub const FEATURE: Feature = Feature { pages: &[&Chat], commands: COMMANDS, ..Feature::NONE };

const COMMANDS: &[Command] = &[
    Command::new("goToSession", "Go to chat", |s, tx| {
        if s.windows.current() != window::MAIN || s.ov.jump.take().is_none() {
            crate::over::open_jump(s, tx);
        }
        true
    })
    .keys("mod+k")
    .group(Group::Sessions)
    .menu("Chat", "Go to Chat…"),
    Command::new("previousSession", "Previous chat", |s, _| keys::step(s, -1)).keys("mod+up").group(Group::Sessions).while_typing(),
    Command::new("nextSession", "Next chat", |s, _| keys::step(s, 1)).keys("mod+down").group(Group::Sessions).while_typing(),
    Command::new("stop", "Stop", |s, _| {
        crate::over::close_palette(s);
        if let Some(id) = stoppable(s) {
            crate::stop(s, &id);
        }
        true
    })
    .keys("mod+period")
    .group(Group::Composer)
    .full_menu(Menu { enabled: Some(|s| stoppable(s).is_some()), ..Menu::new("Chat", "Stop") })
    .row(&icons::STOP, |s| Some(format!("Stop {}", named(s, stoppable(s)?)))),
    Command::new("talk", "Talk to orchestrator", |_, _| {
        crate::voice::open("", "");
        true
    })
    .keys("alt+mod+t")
    .group(Group::Sessions)
    .menu("Chat", "Talk to Orchestrator…"),
    Command::new("renameChat", "Rename chat", |s, _| {
        if let Some(id) = search::selected(s) {
            crate::ui::session_menu::run(s, &id, feed::menu::Act::Rename);
        }
        true
    })
    .row(&icons::PENCIL, |s| Some(format!("Rename {}", named(s, search::selected(s)?)))),
    Command::new("openInNewWindow", "Open chat in new window", |s, _| {
        if let Some(id) = search::selected(s) {
            window::show(s, &id);
        }
        true
    })
    .group(Group::Sessions)
    .menu("Chat", "Open in New Window")
    .row(&icons::LAYERS, |s| (!form::touch()).then(|| Some(format!("Open {} in new window", named(s, search::selected(s)?))))?),
    Command::new("jumpToLatest", "Jump to latest", |s, tx| {
        if let Some(id) = search::selected(s) {
            crate::transcript::to_latest(s, &id, tx);
        }
        true
    })
    .keys("mod+l")
    .group(Group::View),
    Command::new("focusWork", "Focus", |s, _| {
        crate::transcript::set_focus(s, !crate::transcript::focused());
        true
    })
    .full_menu(Menu { checked: Some(|_| crate::transcript::focused()), ..Menu::new("View", "Focus") }),
];

fn stoppable(s: &App) -> Option<String> {
    search::selected(s).filter(|id| search::can_stop(s, id))
}

fn named(s: &App, id: String) -> String {
    feed::search::one_line(&search::selected_title(s, &id))
}

fn id(at: &Route) -> &str {
    at.session_id().unwrap_or_default()
}

impl Kind for Chat {
    fn name(&self) -> &'static str {
        agenthail_ui::nav::SESSION
    }

    fn opens(&self, at: &Route) -> bool {
        at.parts().len() == 1
    }

    fn title(&self, s: &App, at: &Route) -> String {
        crate::ui::tabs::session_title(s, id(at))
    }

    fn mark(&self, s: &App, at: &Route) -> Mark {
        Mark::Agent(crate::session(s, id(at)).map(|x| x.surface.clone()).unwrap_or_default())
    }

    fn draw(&self, s: &App, cx: &mut Cx<App>, _: &Route, d: &mut Drawing) -> El {
        crate::ui::session_body(s, cx, d.chrome, true)
    }

    fn status(&self, s: &App, at: &Route) -> Status {
        let id = id(at);
        if s.ov.needs.iter().any(|n| matches!(&n.target, feed::derive::needs::Target::Session(t) if t == id)) {
            Status::NeedsYou
        } else if s.ov.d.session(id).is_some_and(feed::derive::sessions::busy) {
            Status::Working
        } else {
            Status::Quiet
        }
    }

    fn arrive(&self, s: &mut App, at: &Route) {
        if !s.windows.is_unasked() {
            crate::ui::chat_pane::activate(s, s.chat().id);
        }
        crate::select(s, id(at));
    }

    fn refresh(&self, s: &mut App, at: &Route) {
        crate::load_pane(s, id(at));
    }

    fn project(&self, s: &App, at: &Route) -> Option<String> {
        crate::session(s, id(at)).filter(|x| x.project.is_some()).map(feed::catalog::Session::project_key)
    }

    fn row(&self, s: &App, at: &Route) -> Option<String> {
        let id = id(at);
        (s.ov.d.session(id).is_some() || crate::ui::gone::shown(s, id).is_some()).then(|| crate::shell::rows::chat_key(id))
    }

    fn scrolls(&self, s: &App, at: &Route) -> Option<Under> {
        let id = id(at);
        match crate::session(s, id).filter(|x| !x.archived) {
            Some(_) => Under::list(crate::transcript::list(s, id)),
            None => crate::ui::gone::list(s, id).and_then(Under::list),
        }
    }
}
