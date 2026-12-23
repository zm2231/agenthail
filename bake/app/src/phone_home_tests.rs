use agenthail_ui::form;

use super::super::phone::*;
use super::*;

fn on(dir: &Dir, screen: Screen, dark: bool, scene: Scene) -> Runtime<App> {
    let mut rt = opened(dir, screen.size(), dark, scene);
    screen.shape(&mut rt);
    rt.update(|s, _| crate::shell::narrow::launched(s));
    rt.update(|s, _| crate::over::nav::go(s, agenthail_ui::nav::Route::Home));
    for _ in 0..60 {
        rt.frame(DT);
    }
    rt
}


#[derive(Clone, Copy)]
enum State {
    Busy,
    Nothing,
    NoProjects,
    Loading,
    Failed,
    Offline,
}

fn state(dir: &Dir, screen: Screen, dark: bool, which: State) -> Runtime<App> {
    let scene = match which {
        State::Nothing => Scene { decisions: Some(Vec::new()), ..busy() },
        State::NoProjects => Scene { projects: Vec::new(), sessions: Vec::new(), ledgers: Vec::new(), decisions: Some(Vec::new()) },
        State::Loading | State::Failed => Scene { decisions: None, ..busy() },
        _ => busy(),
    };
    let mut rt = on(dir, screen, dark, scene);
    match which {
        State::Loading => rt.update(|s, _| {
            s.fixtures = None;
            s.hosts.connected(super::super::answering("{}"));
        }),
        State::Failed => rt.update(|s, _| s.ov.inbox.unreached = true),
        State::Offline => daemon_down(&mut rt),
        _ => {}
    }
    frames(&mut rt);
    rt
}

#[test]
fn phone_home_shot() {
    if std::env::var_os("AGENTHAIL_SHOT_DIR").is_none() || !isolated("home::phone::phone_home_shot") {
        return;
    }
    form::follow_width();
    let Some(mut shots) = Shots::new() else { return };
    let dir = Dir::new("phone-home-shot");
    let cases = [(State::Busy, "busy"), (State::Nothing, "nothing"), (State::NoProjects, "no-projects"), (State::Loading, "loading"), (State::Failed, "failed"), (State::Offline, "offline")];
    for (look, dark) in [("dark", true), ("light", false)] {
        for screen in Screen::ALL {
            for (which, tag) in cases {
                let mut rt = state(&dir, screen, dark, which);
                shots.take(&mut rt, screen.size(), &format!("home-{tag}-{}-{look}", screen.name()));
                if matches!(which, State::Busy) {
                    rt.update(|_, tx| tx.scroll_into_view("home-projects".to_string()));
                    frames(&mut rt);
                    shots.take(&mut rt, screen.size(), &format!("home-busy-projects-{}-{look}", screen.name()));
                }
            }
            crate::look::hold_text_scale(Some(1.6));
            let mut rt = state(&dir, screen, dark, State::Busy);
            shots.take(&mut rt, screen.size(), &format!("home-largest-text-{}-{look}", screen.name()));
            crate::look::hold_text_scale(Some(1.0));
            crate::look::release_text_scale();
        }
        for (from, to) in [(Screen::Upright, Screen::Cover), (Screen::Cover, Screen::Upright), (Screen::Upright, Screen::Sideways)] {
            let mut rt = state(&dir, from, dark, State::Busy);
            rt.update(|_, tx| tx.scroll_to_y("home-page", 400.0));
            frames(&mut rt);
            let tag = format!("home-fold-{}-to-{}", from.name(), to.name());
            shots.take(&mut rt, from.size(), &format!("{tag}-1-before-{look}"));
            rt.set_viewport(to.size(), 1.0);
            to.shape(&mut rt);
            frames(&mut rt);
            shots.take(&mut rt, to.size(), &format!("{tag}-2-after-{look}"));
        }
    }
}
