use super::*;

pub struct Chat;

pub const KIND: &dyn Kind = &Chat;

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
