use agenthail_ui::nav::{ProjectView, Route};
use agenthail_ui::theme::{self, META, radius, space};
use feed::catalog::Session;
use feed::derive::sessions::{listed_need, live};
use rune::{El, col, icon, row, text};
use rune_kit::Kit;
use rune_theme_opencode::icons;

use crate::App;

const TO_CHECK_SHOWN: usize = 5;

pub(crate) fn sections(s: &App, x: &Session, k: &Kit) -> Vec<El> {
    let Some(key) = crate::over::lead::project_led_by(s, &x.id) else { return Vec::new() };
    let lead = feed::composer::current(&s.rekeyed, &x.id);
    let mut out = vec![crew(s, key, lead, k)];
    out.extend(to_check(s, key, k));
    out.push(counts(s, key, k));
    out
}

fn line(key: String, k: &Kit) -> El {
    row().key(key).w_full().min_h(agenthail_ui::form::target(k.text_size(24.0))).gap(space::S8).items_center().px(space::S8).ml(-space::S8).radius(radius::CONTROL).hover(theme::hover())
}

fn crew(s: &App, key: &str, lead: &str, k: &Kit) -> El {
    let (active, done) = s.ov.d.crew_fold(lead, &s.ov.needs);
    if active.is_empty() && done.is_empty() {
        return super::rail::rail_section("Crew", text("No crew running today").font(k.text(META)).color(theme::ink3()), k);
    }
    let fold = format!("{key}/crew-done");
    let open = s.ov.open_lanes.contains(&fold);
    let mut list = col().key("lead-crew").w_full().gap(space::S2).children(active.iter().map(|c| crew_row(s, c, k)));
    if !done.is_empty() {
        let label = format!("{} done", done.len());
        list = list.child(
            line("lead-crew-done".into(), k)
                .role("button")
                .label(if open { format!("Hide {label}") } else { format!("Show {label}") })
                .on_press(move |s: &mut App| {
                    if !s.ov.open_lanes.remove(&fold) {
                        s.ov.open_lanes.insert(fold.clone());
                    }
                })
                .child(icon(if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }, k.text_size(12.0)).color(theme::ink3()))
                .child(text(label).font(k.text(META)).color(theme::ink3())),
        );
    }
    if open {
        list = list.children(done.iter().map(|c| crew_row(s, c, k)));
    }
    super::rail::rail_section("Crew", list, k)
}

fn crew_row(s: &App, c: &Session, k: &Kit) -> El {
    let asks = !s.ov.d.asks(&c.id).iter().all(|a| a.answer.is_some()) || listed_need(c, &s.ov.needs);
    let end = feed::derive::turn_end::turn_end(c, asks);
    let mark = if live(c, &s.ov.needs) { crate::marks::glyph(crate::marks::Mark::Working, k) } else { icon(&icons::CIRCLE_CHECK, k.text_size(12.0)).color(theme::ink3()) };
    let id = c.id.clone();
    let title = s.ov.d.title(c);
    line(format!("lead-crew-{}", c.id), k)
        .role("link")
        .label(format!("Open {title}"))
        .on_press(move |s: &mut App| crate::over::nav::go(s, Route::session(id.clone())))
        .child(mark)
        .child(text(title).font(k.text(META)).color(theme::ink()).truncate().shrink().min_w(0.0))
        .child(text(end.label).font(k.text(META)).color(if end.needs_you { theme::you() } else { theme::ink3() }).truncate().grow(1.0).min_w(0.0))
        .child(text(s.ov.d.ago(&c.last_active)).font(k.text(META)).color(theme::ink3()))
}

fn to_check(s: &App, key: &str, k: &Kit) -> Option<El> {
    let board = s.ov.d.board(key);
    let items = &board.lanes[0];
    if items.is_empty() {
        return None;
    }
    let rows = items.iter().take(TO_CHECK_SHOWN).map(|w| {
        let open = w.key();
        line(format!("lead-check-{}-{}", w.ledger_key(), w.id), k)
            .role("link")
            .label(w.text.clone())
            .on_press(move |s: &mut App| crate::over::nav::go(s, Route::Work { key: open.clone() }))
            .child(text(feed::derive::text::short_id(&w.id)).font(k.text(META)).color(theme::ink3()))
            .child(text(w.text.clone()).font(k.text(META)).color(theme::ink()).truncate().grow(1.0).min_w(0.0))
    });
    let more = items.len().saturating_sub(TO_CHECK_SHOWN);
    let list = col().key("lead-to-check").w_full().gap(space::S2).children(rows).children((more > 0).then(|| work_link(key, "lead-check-more", format!("{more} more to check"), k)));
    Some(super::rail::rail_section("To check", list, k))
}

fn counts(s: &App, key: &str, k: &Kit) -> El {
    let n = s.ov.d.counts(key);
    let left = feed::projects::settled_rows(&s.ov.d.sessions, crate::over::worktrees::archived(s, key), key).len();
    let words: Vec<String> = [(n.in_review, "in review"), (n.in_build, "in build"), (left, "worktrees left")].iter().filter(|(c, _)| *c > 0).map(|(c, w)| format!("{c} {w}")).collect();
    let label = if words.is_empty() { "Open Work".to_string() } else { words.join(" · ") };
    col().w_full().pt(space::S16).child(work_link(key, "lead-counts", label, k))
}

fn work_link(key: &str, id: &str, label: String, k: &Kit) -> El {
    let to = key.to_string();
    line(id.to_string(), k)
        .role("link")
        .label(label.clone())
        .on_press(move |s: &mut App| crate::over::nav::go(s, Route::Project { key: to.clone().into(), view: ProjectView::Work }))
        .child(text(label).font(k.text(META)).color(theme::ink2()).truncate().grow(1.0).min_w(0.0))
        .child(icon(&icons::ARROW_RIGHT, k.text_size(12.0)).color(theme::ink3()))
}
