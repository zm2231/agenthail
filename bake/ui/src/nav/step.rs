use super::facts::Resolution;
use super::{Attempt, Effect, Effects, Event, Facts, GoneWhy, Link, Nav, Route, State, Want};

pub const LINK_WAIT: f64 = 10.0;

const KEEP: usize = 100;

pub fn step(nav: &mut Nav, facts: &Facts, ev: Event) -> Effects<Effect> {
    let mut fx = Effects::none();
    match ev {
        Event::Go(route) => go(nav, facts, route, &mut fx),
        Event::ProjectRow(key) => go(nav, facts, Route::project(key), &mut fx),
        Event::Back => walk(nav, facts, Walk::Back, &mut fx),
        Event::Forward => walk(nav, facts, Walk::Forward, &mut fx),
        Event::NewTab(route) => new_tab(nav, facts, route, &mut fx),
        Event::CloseTab(i) => close_tab(nav, facts, i, &mut fx),
        Event::ActivateTab(i) => activate(nav, facts, i, &mut fx),
        Event::MoveTab(from, to) => move_tab(nav, from, to, &mut fx),
        Event::Link { link, now } => follow(nav, facts, link, now, &mut fx),
        Event::Rekeyed { from, to } => rekey(nav, &from, &to, &mut fx),
        Event::Catalog => catalog(nav, facts, &mut fx),
        Event::Due { attempt, now } => due(nav, attempt, now, &mut fx),
    }
    fx
}

fn switch(from: Option<&Route>, to: Option<&Route>, facts: &Facts, fx: &mut Effects<Effect>) {
    if from == to {
        return;
    }
    if let Some(r) = from {
        fx.push(Effect::Leave(r.clone()));
        if let Some(slot) = r.page() {
            fx.push(Effect::UnmountPage(slot.clone()));
        }
    }
    let (was, now) = (from.and_then(|r| r.composer_target(facts)), to.and_then(|r| r.composer_target(facts)));
    if was != now {
        fx.push(Effect::SwitchComposer { from: was, to: now });
    }
    if let Some(r) = to {
        if let Some(slot) = r.page() {
            fx.push(Effect::MountPage(slot.clone()));
        }
        fx.push(Effect::Arrive(r.clone()));
    }
}

fn take(tab: &mut State) -> (Option<Route>, Vec<Route>, Vec<Route>) {
    match std::mem::replace(tab, State::showing(Route::Home)) {
        State::Showing { route, back, fwd } | State::Gone { route, back, fwd, .. } => (Some(route), back, fwd),
        State::Resolving { back, fwd, .. } => (None, back, fwd),
    }
}

fn shown(tab: &State) -> Option<&Route> {
    match tab {
        State::Showing { route, .. } | State::Gone { route, .. } => Some(route),
        State::Resolving { .. } => None,
    }
}

fn remember(back: &mut Vec<Route>, route: Option<Route>) {
    if let Some(route) = route {
        back.push(route);
    }
    if back.len() > KEEP {
        back.drain(..back.len() - KEEP);
    }
}

fn arrive_at(route: Route, back: Vec<Route>, fwd: Vec<Route>, facts: &Facts) -> State {
    match facts.gone(&route) {
        Some(why) => State::Gone { route, why, back, fwd },
        None => State::Showing { route, back, fwd },
    }
}

fn go(nav: &mut Nav, facts: &Facts, to: Route, fx: &mut Effects<Effect>) {
    let tab = &mut nav.tabs[nav.active];
    if shown(tab) == Some(&to) {
        return;
    }
    let before = tab.route().cloned();
    let (here, mut back, _) = take(tab);
    remember(&mut back, here);
    *tab = arrive_at(to, back, Vec::new(), facts);
    switch(before.as_ref(), tab.route(), facts, fx);
    fx.push(Effect::Persist);
}

#[derive(Clone, Copy)]
enum Walk {
    Back,
    Forward,
}

fn walk(nav: &mut Nav, facts: &Facts, way: Walk, fx: &mut Effects<Effect>) {
    let tab = &mut nav.tabs[nav.active];
    let from = match way {
        Walk::Back => tab.back(),
        Walk::Forward => tab.fwd(),
    };
    let Some(i) = from.iter().rposition(|r| facts.gone(r).is_none()) else { return };
    let before = tab.route().cloned();
    let (here, mut back, mut fwd) = take(tab);
    let (from, onto) = match way {
        Walk::Back => (&mut back, &mut fwd),
        Walk::Forward => (&mut fwd, &mut back),
    };
    let skipped = from.split_off(i + 1);
    let to = from.pop().expect("the route found above");
    onto.extend(here);
    onto.extend(skipped.into_iter().rev());
    remember(&mut back, None);
    *tab = State::Showing { route: to, back, fwd };
    switch(before.as_ref(), tab.route(), facts, fx);
    fx.push(Effect::Persist);
}

fn new_tab(nav: &mut Nav, facts: &Facts, route: Route, fx: &mut Effects<Effect>) {
    let before = nav.route().cloned();
    nav.tabs.push(arrive_at(route, Vec::new(), Vec::new(), facts));
    nav.active = nav.tabs.len() - 1;
    switch(before.as_ref(), nav.route(), facts, fx);
    fx.push(Effect::Persist);
}

fn close_tab(nav: &mut Nav, facts: &Facts, i: usize, fx: &mut Effects<Effect>) {
    if i >= nav.tabs.len() {
        return;
    }
    let before = nav.route().cloned();
    if nav.tabs.len() == 1 {
        nav.tabs[0] = State::showing(Route::Home);
    } else {
        nav.tabs.remove(i);
        if i < nav.active || nav.active == nav.tabs.len() {
            nav.active -= 1;
        }
    }
    switch(before.as_ref(), nav.route(), facts, fx);
    fx.push(Effect::Persist);
}

fn activate(nav: &mut Nav, facts: &Facts, i: usize, fx: &mut Effects<Effect>) {
    if i >= nav.tabs.len() || i == nav.active {
        return;
    }
    let before = nav.route().cloned();
    nav.active = i;
    switch(before.as_ref(), nav.route(), facts, fx);
    fx.push(Effect::Persist);
}

fn move_tab(nav: &mut Nav, from: usize, to: usize, fx: &mut Effects<Effect>) {
    let len = nav.tabs.len();
    if from >= len || to >= len || from == to {
        return;
    }
    let tab = nav.tabs.remove(from);
    nav.tabs.insert(to, tab);
    let a = nav.active;
    nav.active = if a == from {
        to
    } else if from < a && a <= to {
        a - 1
    } else if to <= a && a < from {
        a + 1
    } else {
        a
    };
    fx.push(Effect::Persist);
}

fn follow(nav: &mut Nav, facts: &Facts, link: Link, now: f64, fx: &mut Effects<Effect>) {
    let want = match link {
        Link::Route(route) => return go(nav, facts, route, fx),
        Link::Lead(project) => Want::Lead { project },
        Link::Session { reference, panel } => Want::Session { reference, panel },
    };
    match facts.resolve(&want) {
        Resolution::Landed(route) => {
            go(nav, facts, route.clone(), fx);
            select_panel(&want, &route, fx);
        }
        Resolution::Missing(route, why) => {
            let tab = &mut nav.tabs[nav.active];
            let before = tab.route().cloned();
            let (here, mut back, _) = take(tab);
            remember(&mut back, here);
            *tab = State::Gone { route, why, back, fwd: Vec::new() };
            switch(before.as_ref(), None, facts, fx);
            fx.push(Effect::Persist);
        }
        Resolution::Pending => {
            let (attempt, due) = (nav.seq.next(), now + LINK_WAIT);
            let tab = &mut nav.tabs[nav.active];
            let before = tab.route().cloned();
            let (here, mut back, fwd) = take(tab);
            remember(&mut back, here);
            *tab = State::Resolving { want: want.clone(), attempt, due, back, fwd };
            switch(before.as_ref(), None, facts, fx);
            fx.push(Effect::Resolve(want));
            fx.push(Effect::WakeAt(due));
            fx.push(Effect::Persist);
        }
    }
}

fn select_panel(want: &Want, route: &Route, fx: &mut Effects<Effect>) {
    if let (Want::Session { panel: Some(panel), .. }, Route::Session { id }) = (want, route) {
        fx.push(Effect::SelectPanel { session: id.clone(), panel: *panel });
    }
}

fn rekey(nav: &mut Nav, from: &str, to: &str, fx: &mut Effects<Effect>) {
    if from == to {
        return;
    }
    let before = nav.tabs.clone();
    for tab in &mut nav.tabs {
        match tab {
            State::Showing { route, back, fwd } | State::Gone { route, back, fwd, .. } => {
                route.rekey(from, to);
                back.iter_mut().chain(fwd.iter_mut()).for_each(|r| r.rekey(from, to));
                tidy(Some(route), back, fwd);
            }
            State::Resolving { want, back, fwd, .. } => {
                if let Want::Session { reference, .. } = want
                    && reference == from
                {
                    *reference = to.to_string();
                }
                back.iter_mut().chain(fwd.iter_mut()).for_each(|r| r.rekey(from, to));
                tidy(None, back, fwd);
            }
        }
    }
    if nav.tabs != before {
        fx.push(Effect::Persist);
    }
}

fn tidy(here: Option<&Route>, back: &mut Vec<Route>, fwd: &mut Vec<Route>) {
    back.dedup();
    fwd.dedup();
    if let Some(here) = here {
        while back.last() == Some(here) {
            back.pop();
        }
        while fwd.last() == Some(here) {
            fwd.pop();
        }
    }
}

fn catalog(nav: &mut Nav, facts: &Facts, fx: &mut Effects<Effect>) {
    let mut changed = false;
    for (i, tab) in nav.tabs.iter_mut().enumerate() {
        let live = i == nav.active;
        let next = match tab.clone() {
            State::Resolving { want, back, .. } => match facts.resolve(&want) {
                Resolution::Pending => None,
                Resolution::Landed(route) => {
                    let next = arrive_at(route.clone(), back, Vec::new(), facts);
                    if live {
                        switch(None, next.route(), facts, fx);
                        select_panel(&want, &route, fx);
                    }
                    Some(next)
                }
                Resolution::Missing(route, why) => Some(State::Gone { route, why, back, fwd: Vec::new() }),
            },
            State::Showing { route, back, fwd } => facts.gone(&route).map(|why| {
                if live {
                    switch(Some(&route), None, facts, fx);
                }
                State::Gone { route, why, back, fwd }
            }),
            State::Gone { route, why, back, fwd } if why.of_subject() => match facts.gone(&route) {
                None => {
                    let next = State::Showing { route, back, fwd };
                    if live {
                        switch(None, next.route(), facts, fx);
                    }
                    Some(next)
                }
                Some(now) if now != why => Some(State::Gone { route, why: now, back, fwd }),
                Some(_) => None,
            },
            State::Gone { .. } => None,
        };
        if let Some(next) = next {
            *tab = next;
            changed = true;
        }
    }
    if changed {
        fx.push(Effect::Persist);
    }
}

fn due(nav: &mut Nav, attempt: Attempt, now: f64, fx: &mut Effects<Effect>) {
    let Some(tab) = nav.tabs.iter_mut().find(|t| matches!(t, State::Resolving { attempt: a, due, .. } if *a == attempt && now >= *due)) else {
        return;
    };
    let State::Resolving { want, back, .. } = std::mem::replace(tab, State::showing(Route::Home)) else { unreachable!() };
    *tab = State::Gone { route: want.route(), why: GoneWhy::NotFound, back, fwd: Vec::new() };
    fx.push(Effect::Persist);
}
