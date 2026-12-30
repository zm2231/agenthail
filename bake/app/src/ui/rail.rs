use agenthail_ui::theme::{space, radius};
use rune_kit::Kit;
use super::*;
use super::chat_look as look;
use super::spot::Spot;

pub(crate) fn rail_section(title: &str, body: El, k: &Kit) -> El {
    rail_section_with(title, Vec::new(), body, k)
}

pub(crate) fn rail_section_with(title: &str, trailing: Vec<El>, body: El, k: &Kit) -> El {
    let head = row().w_full().min_h(k.text_size(20.0)).gap(space::S8).items_center().child(text(title.to_string()).font(k.text(agenthail_ui::theme::TITLE)).color(agenthail_ui::theme::ink())).child(spacer()).children(trailing);
    col().key(format!("section-{title}")).w_full().gap(space::S12).pt(space::S24).child(head).child(col().w_full().child(body))
}

const BAR: &str = "phase-stepper";

pub(crate) fn phase_stepper(s: &App, (phase, state, labels): (&str, &str, &[String]), steps: &feed::derive::phase::Steps, step: &crate::over::ui::Step, k: &Kit) -> El {
    let Some(current) = feed::derive::phase::shown_step(phase, state, labels, steps) else {
        return row().w_full().child(text(feed::derive::phase::step_word(phase, state, labels, steps)).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()));
    };
    let steps = &steps.for_labels(labels);
    let now = step.color();
    let mut nodes = row().w_full().items_center();
    for i in 0..steps.count() {
        let size = if i == current { 10.0 } else { 6.0 };
        let fill = match i.cmp(&current) {
            std::cmp::Ordering::Less => agenthail_ui::theme::ink2(),
            std::cmp::Ordering::Equal => now,
            std::cmp::Ordering::Greater => agenthail_ui::theme::line(),
        };
        nodes = nodes.child(col().size(10.0, 10.0).items_center().justify_center().child(el().size(size, size).radius(size / 2.0).fill(fill)));
        if i + 1 < steps.count() {
            nodes = nodes.child(el().grow(1.0).h(1.0).fill(if i < current { agenthail_ui::theme::ink3() } else { agenthail_ui::theme::line() }));
        }
    }
    let bar = crate::over::ui::measured(s, col().key("phase-stepper").w_full().gap(space::S4).child(nodes), BAR.into());
    let fits = |width: f32| steps.names().map(|n| rune::text::advance(n, k.text(agenthail_ui::theme::CAPTION)) + space::S8).sum::<f32>() <= width;
    if !steps.is_default() && !crate::over::ui::fit_width(s, BAR).is_some_and(fits) {
        // Only the one it's on is named, with how far along that is.
        let name = text(steps.name(current).to_string()).font(k.text(agenthail_ui::theme::CAPTION)).color(agenthail_ui::theme::ink()).truncate().shrink().min_w(0.0);
        let far = text(format!("{} of {}", current + 1, steps.count())).font(k.text(agenthail_ui::theme::CAPTION)).color(agenthail_ui::theme::ink3());
        return bar.child(row().w_full().gap(space::S8).child(name).child(spacer()).child(far));
    }
    let names = row().w_full().children(steps.names().enumerate().map(|(i, name)| {
        let t = text(name.to_string()).font(k.text(agenthail_ui::theme::CAPTION)).color(if i == current { agenthail_ui::theme::ink() } else { agenthail_ui::theme::ink3() });
        let cell = col().grow(1.0);
        match i {
            0 => cell.items_start().child(t),
            n if n + 1 == steps.count() => cell.items_end().child(t),
            _ => cell.items_center().child(t),
        }
    }));
    bar.child(names)
}

pub(crate) fn note(title: &str, body: String, k: &Kit) -> El {
    row()
        .w_full()
        .gap(space::S12)
        .child(el().w(2.0).fill(agenthail_ui::theme::ink3()).self_stretch())
        .child(col().grow(1.0).min_w(0.0).gap(space::S2).child(text(title.to_string()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2())).child(text(body).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink()).wrap_anywhere().max_lines(6)))
}

fn link_text(key: String, words: String, k: &Kit) -> El {
    row().key(key).min_h(agenthail_ui::form::target(0.0)).items_center().radius(radius::PILL).role("link").label(words.clone()).hover(agenthail_ui::theme::hover()).child(text(words).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()))
}

fn on_this_work(s: &App, x: &Session, work: &feed::catalog::HeldWork, yours: bool, k: &Kit) -> Vec<El> {
    let key = work.key();
    let item = s.items.get(&key);
    let loaded = s.ov.d.work.get(&key);
    let state = item.map(|i| i.state.clone()).unwrap_or_else(|| work.state.clone());
    let phase = item.map(|i| i.phase.as_str()).or(loaded.map(|w| w.phase.as_str())).unwrap_or_default();
    let labels = item.map(|i| i.labels.as_slice()).or(loaded.map(|w| w.labels.as_slice())).unwrap_or_default();
    let steps = s.ov.d.steps_for(&work.project_key).or(item.map(|i| &i.steps)).cloned().unwrap_or_default();
    let mut facts = vec![feed::derive::text::short_id(&work.item_id)];
    if let Some(i) = item {
        facts.extend([i.priority.clone(), i.kind.clone()].into_iter().filter(|f| !f.is_empty()));
    }
    let mut meta = row().w_full().flex_wrap().gap(space::S8).items_center().child(text(facts.join(" · ")).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()));
    for p in x.prs.iter().take(2) {
        let url = p.url.clone();
        meta = meta.child(link_text(format!("work-pr-{}", p.number), format!("PR #{}", p.number), k).help(p.title.clone()).on_press(move |_: &mut App| open_link(&url)));
    }
    let open = key.clone();
    meta = meta.child(spacer()).child(link_text("open-work-page".into(), "Open work page".into(), k).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::work(open.clone()))));
    let mut body = col().w_full().gap(space::S12).child(text(work.text.clone()).font(k.text(agenthail_ui::theme::BODY_STRONG)).color(agenthail_ui::theme::ink()).wrap_anywhere().max_lines(3)).child(phase_stepper(s, (phase, &state, labels), &steps, &crate::over::ui::Step { yours, working: x.state(s.ov.d.shown) == State::Working, shipped: state == "done" }, k)).child(meta);
    if let Some(i) = item.filter(|i| !i.acceptance.is_empty()) {
        body = body.child(note("Expected", i.acceptance.clone(), k));
    }
    if let Some(latest) = item.and_then(|i| i.timeline.iter().rev().find(|e| e.kind == "log").and_then(|e| e.text.clone())) {
        body = body.child(note("Latest", latest, k));
    }
    let mut out = vec![rail_section("On this work", body, k)];
    let others: Vec<_> = x.held_work.iter().filter(|w| w.key() != key).collect();
    if !others.is_empty() {
        let rows = col().w_full().gap(space::S2).children(others.into_iter().take(6).map(|w| {
            let (chat, item) = (x.id.clone(), w.key());
            row()
                .key(format!("held-{}-{}", w.project_key, w.item_id))
                .gap(space::S8)
                .items_center()
                .px(space::S8)
                .py(space::S4)
                .mx(-space::S8)
                .radius(radius::CONTROL)
                .hover(agenthail_ui::theme::hover())
                .on_press(move |s: &mut App| pick_work(s, &chat, &item))
                .child(text(feed::derive::text::short_id(&w.item_id)).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()))
                .child(text(w.text.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink()).truncate().grow(1.0).min_w(0.0))
                .child(text(feed::derive::phase::state_name(&w.state)).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()))
        }));
        out.push(rail_section("Also holds", rows, k));
    }
    if let Some(i) = item {
        let renamed = feed::derive::timeline::latest_rename(i.timeline.iter().map(|e| (e.kind.as_str(), e.text.as_deref())));
        let back = feed::derive::timeline::moved_back(i.timeline.iter().map(|e| (e.kind.as_str(), e.state.as_deref())));
        let entries: Vec<_> = i.timeline.iter().enumerate().rev().filter(|(_, e)| feed::derive::timeline::listed(&e.kind)).take(6).collect();
        let list = col().key("timeline").w_full().gap(space::S8).children(entries.into_iter().map(|(at, e)| {
            let what = feed::derive::timeline::said(&e.kind, e.state.as_deref(), e.text.as_deref(), back[at], if Some(at) == renamed { &i.text } else { "" });
            row()
                .w_full()
                .gap(space::S8)
                .items_start()
                .child(col().size(6.0, k.text_size(16.0)).justify_center().child(el().size(6.0, 6.0).radius(3.0).fill(agenthail_ui::theme::ink3())))
                .child(text(what).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink()).wrap().max_lines(2).grow(1.0).min_w(0.0))
                .child(text(catalog::ago(&e.at, s.now)).font(k.text(agenthail_ui::theme::CAPTION)).color(agenthail_ui::theme::ink3()))
        }));
        out.push(rail_section("Timeline", list, k));
    }
    out
}

fn changes(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let files = file_totals(s, &x.id);
    if files.is_empty() {
        return None;
    }
    let total_add: usize = files.iter().map(|f| f.added).sum();
    let total_del: usize = files.iter().map(|f| f.removed).sum();
    let chat = x.id.clone();
    let count = |n: String| text(n).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2());
    let list = col()
        .w_full()
        .gap(space::S2)
        .child(row().w_full().pb(space::S4).gap(space::S8).items_center().child(text(format!("{} files", files.len())).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink())).child(spacer()).child(count(format!("+{total_add}"))).child(count(format!("−{total_del}"))))
        .children(files.iter().take(8).map(|f| {
            let chat = chat.clone();
            let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_string();
            row()
                .key(format!("file-{}", f.path))
                .gap(space::S8)
                .items_center()
                .px(space::S8)
                .py(space::S4)
                .mx(-space::S8)
                .radius(radius::CONTROL)
                .hover(agenthail_ui::theme::hover())
                .on_press(move |s: &mut App| if s.selected().is_some() { show_changes(s) } else { crate::over::nav::go(s, agenthail_ui::nav::Route::changes(chat.clone())) })
                .child(col().grow(1.0).min_w(0.0).child(text(name).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink()).truncate()).child(text(f.path.clone()).font(k.text(agenthail_ui::theme::CAPTION)).color(agenthail_ui::theme::ink3()).truncate()))
                .children((f.edits > 1).then(|| text(format!("×{}", f.edits)).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3())))
                .child(count(format!("+{}", f.added)))
                .child(count(format!("−{}", f.removed)))
        }))
        .children((files.len() > 8).then(|| text(format!("and {} more", files.len() - 8)).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()).pt(space::S4)));
    Some(rail_section("Changes", list, k))
}

fn session_facts(s: &App, x: &Session, k: &Kit) -> El {
    let mut facts: Vec<(&str, String, &str)> = vec![("Branch", x.checkout.branch.clone().unwrap_or_else(|| "none".into()), ""), ("Queued", x.queue_count.to_string(), "")];
    if let Some(computer) = super::peers::computer_name(&x.host) {
        facts.insert(0, ("Host", computer, ""));
    }
    if let Some((role, source)) = super::role::shown(s, &x.id) {
        let role = if super::role::writing(s, &x.id) { "Changing…".to_string() } else { role.to_string() };
        facts.insert(0, ("Role", role, source));
    }
    let at = Spot::drawn(s);
    let rows = col().w_full().gap(space::S4).children(super::chips::rows(s, x, k)).children(facts.into_iter().map(|(name, v, why)| {
        let picks = name == "Role";
        let fact = row()
            .w_full()
            .min_h(agenthail_ui::form::target(k.text_size(24.0)))
            .gap(space::S8)
            .items_center()
            .child(text(name.to_string()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()))
            .child(spacer())
            .child(text(v).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink()).truncate().max_w(180.0))
            .children(picks.then(|| icon(&icons::CHEVRON_DOWN, k.text_size(10.0)).color(agenthail_ui::theme::ink3())));
        let fact = if why.is_empty() { fact } else { fact.help(why.to_string()) };
        if !picks {
            return fact;
        }
        let id = x.id.clone();
        let fact = fact.key(format!("{}-trigger", at.key(super::role::MENU))).px(space::S8).mx(-space::S8).radius(radius::CONTROL).role("button").label("Change role");
        if super::role::busy(s) { fact.opacity(0.6) } else { fact.hover(agenthail_ui::theme::hover()).on_press(move |s: &mut App| super::role::open_menu_at(s, at, &id)) }
    }));
    rail_section("Chat", rows, k)
}

pub(crate) fn rail(s: &App, x: &Session, k: &Kit) -> El {
    let led = super::ready::led_by(s, &x.id).and_then(|p| super::ready::link(s, &p.key, k)).map(|link| row().w_full().pt(space::S16).gap(space::S8).items_center().child(look::lead_pill(k)).child(spacer()).child(link));
    let list = Spot::drawn(s).key("rail");
    let mut parts = vec![crate::shell::beside::head(&list, 0.0, col().w_full().children(led).child(session_facts(s, x, k)))];
    parts.extend(super::lead_rail::sections(s, x, k));
    if let Some(work) = x.primary_work(s.work_pick.get(&x.id)) {
        let yours = x.state(s.ov.d.shown) == State::NeedsYou;
        parts.extend(on_this_work(s, x, work, yours, k));
    }
    parts.extend(changes(s, x, k));
    if let Some(plan) = &x.plan {
        let total = plan.total.max(1) as f32;
        let bar = row().w_full().h(3.0).radius(2.0).fill(agenthail_ui::theme::line()).child(el().w(240.0 * plan.done as f32 / total).h(3.0).radius(2.0).fill(if x.state(s.ov.d.shown) == State::Working { agenthail_ui::theme::working() } else { agenthail_ui::theme::ink2() }).motion(SPRING));
        parts.push(rail_section("Progress", col().w_full().gap(space::S8).child(text(format!("{} of {} tasks done", plan.done, plan.total)).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink())).child(bar), k));
    }
    if !x.prs.is_empty() {
        let rows = col().w_full().gap(space::S2).children(x.prs.iter().map(|p| {
            let url = p.url.clone();
            row()
                .key(format!("pr-{}", p.number))
                .w_full()
                .gap(space::S8)
                .items_center()
                .px(space::S8)
                .py(space::S4)
                .ml(-space::S8)
                .radius(radius::CONTROL)
                .hover(agenthail_ui::theme::hover())
                .on_press(move |_: &mut App| open_link(&url))
                .child(icon(&icons::PULL, k.text_size(14.0)).color(agenthail_ui::theme::ink2()))
                .child(text(format!("#{}", p.number)).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()))
                .child(text(p.title.clone()).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink()).truncate().min_w(0.0))
        }));
        parts.push(rail_section("Pull requests", rows, k));
    }
    parts.extend(super::inspect::above(s, x, k));
    parts.extend(super::native_queue::section(s, x, k));
    parts.extend(super::subagents::section(s, x, k));
    parts.extend(super::inspect::below(s, x, k));
    parts.extend(super::delivery::section(s, x, k));
    let scroller = crate::shell::beside::scrolls_headed(&list, col().w_full().h_full().scroll(ScrollSpec { stick_bottom: false }), 0.0);
    Spot::drawn(s).column(s, "rail", &x.id, scroller, col().w_full().px(space::S16).pb(space::S24).children(parts))
}
