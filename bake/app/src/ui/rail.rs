use feed::derive::PHASES;
use rune_kit::Kit;
use super::*;

pub(crate) fn rail_section(title: &str, glyph: &'static Icon, body: El, k: &Kit) -> El {
    rail_section_with(title, glyph, Vec::new(), body, k)
}

pub(crate) fn rail_section_with(title: &str, glyph: &'static Icon, trailing: Vec<El>, body: El, k: &Kit) -> El {
    let caption = row().gap(6.0).items_center().px(4.0).child(icon(glyph, k.text_size(12.0)).color(faint())).child(label(title, k));
    let caption = if trailing.is_empty() { caption } else { caption.w_full().h(k.text_size(16.0)).child(el().grow(1.0)).children(trailing) };
    col()
        .w_full()
        .gap(8.0)
        .pt(14.0)
        .child(caption)
        .child(col().w_full().px(12.0).py(12.0).radius(14.0).fill(if agenthail_ui::theme::paint().dark { Color::BLACK.alpha(0.20) } else { Color::BLACK.alpha(0.035) }).border(1.0, agenthail_ui::theme::ink(0.07)).child(body))
}

pub(crate) fn phase_stepper(phase: &str, state: &str, steps: &feed::derive::phase::Steps, k: &Kit) -> El {
    let Some(current) = feed::derive::phase::shown_step(phase, state) else {
        return row().w_full().child(text(feed::derive::phase::step_word(phase, state, steps)).font(k.text(META)).color(faint()));
    };
    let mut nodes = row().w_full().items_center();
    for i in 0..PHASES.len() {
        let reached = i <= current;
        let size = if i == current { 12.0 } else { 8.0 };
        let mut dot = el().size(size, size).radius(size / 2.0).fill(if reached { accent() } else { agenthail_ui::theme::ink(0.15) });
        if i == current {
            dot = dot.shadow(0.0, 10.0, accent().alpha(0.8)).border(2.0, if agenthail_ui::theme::paint().dark { Color::WHITE.alpha(0.9) } else { agenthail_ui::theme::card() });
        }
        nodes = nodes.child(dot);
        if i + 1 < PHASES.len() {
            nodes = nodes.child(el().grow(1.0).h(2.0).radius(1.0).fill(if i < current { accent().alpha(0.7) } else { agenthail_ui::theme::ink(0.10) }));
        }
    }
    let names = row().w_full().children(steps.names().enumerate().map(|(i, name)| {
        let t = text(name.to_string()).font(k.text(META)).color(if i == current { theme::text() } else { faint() });
        let cell = col().grow(1.0);
        match i {
            0 => cell.items_start().child(t),
            n if n + 1 == PHASES.len() => cell.items_end().child(t),
            _ => cell.items_center().child(t),
        }
    }));
    col().w_full().gap(6.0).child(nodes).child(names)
}

pub(crate) fn note(title: &str, color: Color, body: String, k: &Kit) -> El {
    row()
        .w_full()
        .gap(10.0)
        .child(el().w(3.0).radius(2.0).fill(color).self_stretch())
        .child(col().grow(1.0).min_w(0.0).gap(3.0).child(text(title.to_string()).font(k.text(META_BOLD)).color(color)).child(text(body).font(k.text(META)).color(muted()).wrap_anywhere().max_lines(6)))
}

pub(crate) fn priority(p: &str, k: &Kit) -> El {
    let color = match p {
        "P0" => failed(),
        "P1" => attention(),
        "P2" => accent(),
        _ => faint(),
    };
    row().px(6.0).py(2.0).radius(6.0).fill(color.alpha(0.15)).child(text(p.to_string()).font(k.text(META_BOLD)).color(color))
}

pub(crate) fn rail(s: &App, x: &Session, k: &Kit) -> El {
    let mut parts: Vec<El> = Vec::new();
    parts.extend(super::ready::led_by(s, &x.id).and_then(|p| super::ready::link(s, &p.key, k)).map(|link| row().w_full().pt(12.0).items_center().child(label("Lead", k)).child(spacer()).child(link)));
    if let Some(work) = x.primary_work(s.work_pick.get(&x.id)) {
        let item = s.items.get(&work.key());
        let loaded = s.ov.d.work.get(&work.key());
        let state = item.map(|i| i.state.clone()).unwrap_or_else(|| work.state.clone());
        let phase = item.map(|i| i.phase.as_str()).or(loaded.map(|w| w.phase.as_str())).unwrap_or_default();
        let steps = s.ov.d.steps_for(&work.project_key).or(item.map(|i| &i.steps)).cloned().unwrap_or_default();
        let mut tags = row().gap(6.0).items_center().child(row().px(7.0).py(2.0).radius(6.0).fill(wash()).child(text(feed::derive::text::short_id(&work.item_id)).font(k.text(META)).color(muted())));
        if let Some(i) = item {
            tags = tags.child(priority(&i.priority, k)).child(text(i.kind.clone()).font(k.text(META)).color(faint()));
        }
        let mut body = col().w_full().gap(12.0).child(tags).child(text(work.text.clone()).font(k.text(BODY_BOLD)).color(theme::text()).wrap_anywhere().max_lines(3)).child(phase_stepper(phase, &state, &steps, k));
        if let Some(i) = item.filter(|i| !i.acceptance.is_empty()) {
            body = body.child(note("Expected", done(), i.acceptance.clone(), k));
        }
        if let Some(latest) = item.and_then(|i| i.timeline.iter().rev().find(|e| e.kind == "log").and_then(|e| e.text.clone())) {
            body = body.child(note("Latest", accent(), latest, k));
        }
        let others: Vec<_> = x.held_work.iter().filter(|w| w.key() != work.key()).collect();
        if !others.is_empty() {
            body = body.child(
                col()
                    .w_full()
                    .gap(2.0)
                    .pt(2.0)
                    .child(text(format!("ALSO HOLDS {}", others.len())).font(k.text(LABEL)).color(faint()).pb(2.0))
                    .children(others.into_iter().take(6).map(|w| {
                        let item = w.key();
                        row()
                            .key(format!("held-{}-{}", w.project_key, w.item_id))
                            .w_full()
                            .gap(8.0)
                            .items_center()
                            .px(6.0)
                            .py(5.0)
                            .radius(7.0)
                            .hover(agenthail_ui::theme::ink(0.06))
                            .on_press(move |s: &mut App| pick_work(s, &item))
                            .child(text(feed::derive::text::short_id(&w.item_id)).font(k.text(META_BOLD)).color(muted()))
                            .child(text(w.text.clone()).font(k.text(META)).color(theme::text()).truncate().grow(1.0).min_w(0.0))
                            .child(text(feed::derive::phase::state_name(&w.state)).font(k.text(META)).color(faint()))
                    })),
            );
        }
        parts.push(rail_section("Work", &icons::TARGET, body, k));
        if let Some(i) = item {
            let renamed = feed::derive::timeline::latest_rename(i.timeline.iter().map(|e| (e.kind.as_str(), e.text.as_deref())));
            let back = feed::derive::timeline::moved_back(i.timeline.iter().map(|e| (e.kind.as_str(), e.state.as_deref())));
            let entries: Vec<_> = i.timeline.iter().enumerate().rev().filter(|(_, e)| feed::derive::timeline::listed(&e.kind)).take(6).collect();
            let count = entries.len();
            let list = col().w_full().children(entries.into_iter().enumerate().map(|(n, (at, e))| {
                let what = feed::derive::timeline::said(&e.kind, e.state.as_deref(), e.text.as_deref(), back[at], if Some(at) == renamed { &i.text } else { "" });
                let rail_line = col()
                    .w(10.0)
                    .items_center()
                    .self_stretch()
                    .child(el().size(8.0, 8.0).radius(4.0).mt(5.0).fill(if n == 0 { accent() } else { agenthail_ui::theme::ink(0.25) }))
                    .child(el().w(1.5).grow(1.0).fill(if n + 1 < count { agenthail_ui::theme::ink(0.10) } else { Color::TRANSPARENT }));
                row()
                    .w_full()
                    .gap(10.0)
                    .child(rail_line)
                    .child(col().grow(1.0).min_w(0.0).pb(10.0).gap(1.0).child(text(what).font(k.text(META)).color(theme::text()).wrap().max_lines(2)).child(text(catalog::ago(&e.at, s.now)).font(k.text(META)).color(faint())))
            }));
            parts.push(rail_section("Timeline", &icons::ACTIVITY, list, k));
        }
    }
    let files = file_totals(s, &x.id);
    if !files.is_empty() {
        let total_add: usize = files.iter().map(|f| f.added).sum();
        let total_del: usize = files.iter().map(|f| f.removed).sum();
        let list = col()
            .w_full()
            .gap(2.0)
            .child(row().w_full().pb(6.0).gap(8.0).items_center().child(text(format!("{} files", files.len())).font(k.text(META_BOLD)).color(theme::text())).child(spacer()).child(text(format!("+{total_add}")).font(k.text(META_BOLD)).color(done())).child(text(format!("−{total_del}")).font(k.text(META_BOLD)).color(failed())))
            .children(files.iter().take(8).map(|f| {
                let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_string();
                row()
                    .key(format!("file-{}", f.path))
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .px(6.0)
                    .py(5.0)
                    .radius(7.0)
                    .hover(agenthail_ui::theme::ink(0.06))
                    .on_press(show_changes)
                    .child(icon(&icons::LAYERS, k.text_size(12.0)).color(faint()))
                    .child(col().grow(1.0).min_w(0.0).child(text(name).font(k.text(META_BOLD)).color(theme::text()).truncate()).child(text(f.path.clone()).font(k.text(META)).color(faint()).truncate()))
                    .child(text(format!("+{}", f.added)).font(k.text(META)).color(done()))
                    .child(text(format!("−{}", f.removed)).font(k.text(META)).color(failed()))
                    .children((f.edits > 1).then(|| text(format!("×{}", f.edits)).font(k.text(META)).color(faint())))
            }))
            .children((files.len() > 8).then(|| text(format!("and {} more", files.len() - 8)).font(k.text(META)).color(faint()).pt(4.0)));
        parts.push(rail_section("Changes", &icons::BRANCH, list, k));
    }
    if let Some(plan) = &x.plan {
        let total = plan.total.max(1) as f32;
        let bar = row()
            .w_full()
            .h(6.0)
            .radius(3.0)
            .fill(agenthail_ui::theme::ink(0.10))
            .child(el().w(240.0 * plan.done as f32 / total).h(6.0).radius(3.0).linear_gradient(0.0, [(0.0, done()), (1.0, accent())]).motion(SPRING));
        parts.push(rail_section("Progress", &icons::LIST, col().w_full().gap(8.0).child(text(format!("{} of {} tasks done", plan.done, plan.total)).font(k.text(META)).color(theme::text())).child(bar), k));
    }
    if !x.prs.is_empty() {
        parts.push(rail_section(
            "Pull requests",
            &icons::PULL,
            col().w_full().gap(8.0).children(x.prs.iter().map(|p| {
                let url = p.url.clone();
                row().key(format!("pr-{}", p.number)).w_full().gap(8.0).items_center().radius(6.0).hover(agenthail_ui::theme::ink(0.06)).on_press(move |_: &mut App| open_link(&url)).child(icon(&icons::PULL, k.text_size(13.0)).color(done())).child(text(format!("#{}", p.number)).font(k.text(META_BOLD)).color(accent())).child(text(p.title.clone()).font(k.text(META)).color(theme::text()).truncate().min_w(0.0))
            })), k));
    }
    parts.extend(super::inspect::above(s, x, k));
    parts.extend(super::native_queue::section(s, x, k));
    parts.extend(super::subagents::section(s, x, k));
    parts.extend(super::inspect::below(s, x, k));
    parts.extend(super::delivery::section(s, x, k));
    let mut facts: Vec<(&'static Icon, &str, String, &str)> = vec![
        (&icons::SPARKLES, "Agent", x.surface.clone(), ""),
        (&icons::SERVER, "Host", x.host.name.clone(), ""),
        (&icons::BRANCH, "Branch", x.checkout.branch.clone().unwrap_or_else(|| "none".into()), ""),
        (&icons::INBOX, "Queued", x.queue_count.to_string(), ""),
    ];
    if let Some((role, source)) = super::role::shown(s, &x.id) {
        let role = if super::role::writing(s, &x.id) { "Changing…".to_string() } else { role.to_string() };
        facts.insert(1, (&icons::USERS, "Role", role, source));
    }
    parts.push(rail_section(
        "Session",
        &icons::LAYERS,
        col().w_full().gap(9.0).children(facts.into_iter().map(|(g, name, v, why)| {
            let picks = name == "Role";
            let fact = row().w_full().gap(8.0).items_center().child(icon(g, k.text_size(12.0)).color(faint())).child(text(name.to_string()).font(k.text(META)).color(muted())).child(spacer()).child(text(v).font(k.text(META_BOLD)).color(theme::text()).truncate().max_w(150.0)).children(picks.then(|| icon(&icons::CHEVRON_DOWN, k.text_size(10.0)).color(faint())));
            let fact = if why.is_empty() { fact } else { fact.help(why.to_string()) };
            if !picks {
                return fact;
            }
            let id = x.id.clone();
            let fact = fact.key(format!("{}-trigger", super::role::MENU)).radius(6.0).role("button").label("Change role");
            if super::role::busy(s) { fact.opacity(0.6) } else { fact.hover(agenthail_ui::theme::ink(0.06)).on_press(move |s: &mut App| super::role::open_menu(s, &id)) }
        })), k));
    col().key("rail").w_full().h_full().scroll(ScrollSpec { stick_bottom: false }).child(col().w_full().px(12.0).pb(16.0).children(parts))
}
