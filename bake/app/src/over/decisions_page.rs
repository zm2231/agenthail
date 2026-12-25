use rune::{Cx, El, ScrollSpec, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Kit, KitCx, SegmentedControl};

use feed::decisions::{Decision, LeadHandled, Own};

use crate::over::decision_card::{self, MAX_W};
use agenthail_ui::theme::{BODY, META, PAGE, TITLE};
use crate::over::{World, ui};
use agenthail_ui::page::Page;
use crate::App;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shown {
    #[default]
    NeedYou,
    Lead,
    All,
}

const FILTERS: [(Shown, &str, &str); 3] = [(Shown::NeedYou, "Need you", "You"), (Shown::Lead, "Handled by lead", "Lead"), (Shown::All, "All", "All")];
const PAGE_WIDTH: &str = "decisions-page-width";
const NARROW: f32 = 420.0;
const TOP: f32 = 24.0;
const NARROW_TOUCH: f32 = 455.0;

fn narrow(s: &App, k: &Kit) -> bool {
    let least = if agenthail_ui::form::touch() { k.text_size(NARROW_TOUCH) / agenthail_ui::form::text_scale() } else { NARROW };
    ui::fit_width(s, PAGE_WIDTH).is_some_and(|w| w - agenthail_ui::form::beside_clock() < least)
}

const ANSWERED_KEPT: usize = 64;

struct Settled {
    project: String,
    said: String,
    at: time::OffsetDateTime,
}

#[derive(Default)]
pub struct Answered(std::collections::VecDeque<Settled>);

impl Answered {
    pub fn note(&mut self, w: &World, d: &Decision, outcome: &str) {
        let said = format!("{outcome}: {}", decision_card::title_of(w, d));
        self.0.push_front(Settled { project: project_of(w, d), said, at: time::OffsetDateTime::now_utc() });
        self.0.truncate(ANSWERED_KEPT);
    }
}

pub fn project_of(w: &World, d: &Decision) -> String {
    w.decision_project(d)
}

fn handled_project(w: &World, h: &LeadHandled) -> String {
    w.session(&h.session_id).filter(|x| x.project.is_some()).map(feed::catalog::Session::project_key).unwrap_or_else(|| h.project_id.clone())
}

pub fn mine<'a>(s: &'a App, key: &str) -> Vec<&'a Decision> {
    let Some(inbox) = &s.ov.inbox.inbox else { return Vec::new() };
    let mut out: Vec<&Decision> = inbox.decisions.iter().filter(|d| project_of(&s.ov.d, d) == key).collect();
    out.sort_by(|a, b| a.rank().cmp(&b.rank()).then_with(|| a.since.cmp(&b.since)));
    out
}

pub fn shows_card(s: &App, key: &str, id: &str) -> bool {
    s.ov.inbox.shown != Shown::Lead && mine(s, key).iter().any(|d| d.id() == id)
}

pub fn handled<'a>(s: &'a App, key: &str) -> Vec<&'a LeadHandled> {
    let Some(inbox) = &s.ov.inbox.inbox else { return Vec::new() };
    inbox.lead_handling.iter().filter(|h| handled_project(&s.ov.d, h) == key).collect()
}

fn lead_name(s: &App, key: &str) -> Option<String> {
    s.ov.d.project(key).filter(|p| p.lead.is_some()).map(|p| p.lead_name.clone())
}

fn today(s: &App, key: &str) -> Vec<(String, String)> {
    let now = time::OffsetDateTime::now_utc();
    let offset = crate::ui::session_ops::offset(now);
    let day = now.to_offset(offset).date();
    s.ov.inbox.settled_log.0.iter().filter(|a| a.project == key && a.at.to_offset(offset).date() == day).map(|a| (a.said.clone(), ago(now - a.at))).collect()
}

fn ago(d: time::Duration) -> String {
    match d.whole_minutes() {
        m if m < 1 => "just now".into(),
        m if m < 60 => format!("{m}m"),
        m => format!("{}h", m / 60),
    }
}

pub fn summary(needs: usize, handled: usize, lead: Option<&str>) -> String {
    let mut parts = Vec::new();
    if needs > 0 {
        parts.push(if needs == 1 { "1 decision needs you".into() } else { format!("{needs} decisions need you") });
    }
    if handled > 0 {
        parts.push(format!("{handled} handled by {}", lead.unwrap_or("the lead")));
    }
    if parts.is_empty() { "No open decisions".into() } else { parts.join(" · ") }
}

pub fn empty_note(project: &str) -> String {
    let project = if project.is_empty() { "this project" } else { project };
    format!("No open decisions in {project}. Agents' questions and reviews for you land here and stay until you answer or dismiss them.")
}

fn group_head(title: &str, count: usize, color: rune::Color, k: &Kit) -> El {
    row().w_full().max_w(MAX_W).gap(8.0).items_center().pt(12.0).child(text(title.to_string()).font(k.text(TITLE)).color(color)).child(text(count.to_string()).font(k.text(META)).color(agenthail_ui::theme::ink3()))
}

fn handled_card(s: &App, h: &LeadHandled, k: &Kit) -> El {
    let held = if h.held_by.is_empty() { String::new() } else { s.ov.d.name_of(&h.held_by) };
    let who = s.ov.d.session(&h.session_id).map(|x| x.title()).unwrap_or_else(|| "A chat".into());
    let mut facts = row().gap(4.0).items_center().shrink().min_w(0.0).child(text(who).font(k.text(META)).color(agenthail_ui::theme::ink2()).truncate().shrink().min_w(0.0));
    let age = s.ov.d.ago(&h.since);
    if !age.is_empty() {
        facts = facts.child(text(format!("· {age}")).font(k.text(META)).color(agenthail_ui::theme::ink3()));
    }
    let glyph = crate::marks::glyph(crate::marks::Mark::OnAgent, k);
    let mut c = col()
        .key(format!("handled-{}", h.session_id))
        .w_full()
        .max_w(MAX_W)
        .gap(8.0)
        .padding(agenthail_ui::theme::space::S16)
        .radius(agenthail_ui::theme::radius::CARD)
        .fill(agenthail_ui::theme::raised())
        .child(row().w_full().gap(8.0).items_center().child(glyph).child(facts))
        .child(text(crate::over::plain(&h.reason)).font(k.text(TITLE)).color(agenthail_ui::theme::ink()).wrap());
    let mut meta: Vec<String> = Vec::new();
    if !h.work_item.is_empty() {
        meta.push(crate::over::short_id(&h.work_item));
    }
    if !held.is_empty() {
        meta.push(format!("Waiting on {held}"));
    }
    if !meta.is_empty() {
        c = c.child(text(meta.join(" · ")).font(k.text(META)).color(agenthail_ui::theme::ink2()).truncate());
    }
    let session = h.session_id.clone();
    let open = Button::new("Open chat").variant(ButtonVariant::Neutral).on_press(move |s: &mut App| crate::over::nav::go(s, agenthail_ui::nav::Route::session(session.clone()))).build(k).key(format!("handled-open-{}", h.session_id));
    c.child(row().w_full().justify_end().child(open))
}

pub(crate) fn skeleton(k: &Kit) -> El {
    let bar = |w: f32, h: f32| el().w(w).h(k.text_size(h)).radius(agenthail_ui::theme::radius::PILL).fill(agenthail_ui::theme::selected());
    col().w_full().max_w(MAX_W).gap(10.0).padding(agenthail_ui::theme::space::S16).radius(agenthail_ui::theme::radius::CARD).fill(agenthail_ui::theme::raised()).child(bar(180.0, 10.0)).child(bar(420.0, 14.0)).child(bar(260.0, 10.0))
}

fn retry(s: &mut App) {
    if let Some(client) = s.hosts.client().cloned() {
        crate::over::inbox::refresh(&client, &s.ov.inbox);
    }
}

pub(crate) fn problem(said: String, k: &Kit) -> El {
    let again = Button::new("Retry").variant(ButtonVariant::Neutral).on_press(retry).build(k).key("decisions-retry");
    row().key("decisions-error").w_full().max_w(MAX_W).gap(12.0).items_center().child(text(said).font(k.text(BODY)).color(agenthail_ui::theme::fail()).wrap().grow(1.0).min_w(0.0)).child(again)
}

fn filter(s: &App, k: &Kit) -> El {
    let at = FILTERS.iter().position(|(f, ..)| *f == s.ov.inbox.shown).unwrap_or(0);
    let short = narrow(s, k);
    let labels: Vec<&str> = FILTERS.iter().map(|(_, long, brief)| if short { *brief } else { *long }).collect();
    let control = SegmentedControl::new(&labels, Some(at)).label("Show decisions").fit().on_pick(|s: &mut App, i, _| s.ov.inbox.shown = FILTERS[i].0).build(k);
    row().key("decisions-filter").child(control)
}

fn body(s: &App, key: &str, name: &str, k: &Kit, main_kit: &Kit) -> El {
    let mut c = col().key("decisions-body").w_full().max_w(MAX_W).gap(12.0);
    let Some(found) = &s.ov.inbox.inbox else {
        if s.hosts.client().is_none() {
            return c.child(problem("Couldn't read decisions: the app isn't connected to the daemon.".into(), k));
        }
        return c.child(skeleton(k)).child(skeleton(k));
    };
    let shown = s.ov.inbox.shown;
    let (mine, handled, done) = (mine(s, key), handled(s, key), today(s, key));
    if s.ov.own() == Own::Looking && mine.is_empty() && handled.is_empty() {
        return c.child(skeleton(k)).child(skeleton(k));
    }
    if found.failed && mine.is_empty() && handled.is_empty() {
        let why = found.notes.first().cloned().unwrap_or_else(|| "the daemon didn't answer".into());
        c = c.child(problem(format!("Couldn't read decisions: {why}"), k));
    }
    let lead = lead_name(s, key).unwrap_or_else(|| "the lead".into());
    let mut any = false;
    if shown != Shown::Lead && !mine.is_empty() {
        any = true;
        c = c.child(group_head("Need you", mine.len(), agenthail_ui::theme::ink(), k));
        for d in mine {
            c = c.child(decision_card::card(s, d, Some(crate::ui::waiting::QUESTIONS_MAX), k, main_kit));
        }
    }
    if shown != Shown::NeedYou && !handled.is_empty() {
        any = true;
        c = c.child(group_head(&format!("Handled by {lead}"), handled.len(), agenthail_ui::theme::ink2(), k));
        for h in handled {
            c = c.child(handled_card(s, h, k));
        }
    }
    if !any && s.ov.own() == Own::Heard {
        let said = match shown {
            Shown::Lead => format!("{lead} isn't handling anything in {name} for you right now."),
            _ => empty_note(name),
        };
        c = c.child(text(said).key("decisions-empty").font(k.text(BODY)).color(agenthail_ui::theme::ink2()).wrap().max_w(560.0).pt(12.0));
    }
    if !done.is_empty() {
        c = c.child(group_head("Answered today", done.len(), agenthail_ui::theme::ink2(), k));
        for (said, age) in &done {
            c = c.child(decision_card::answered_line(said, age, k));
        }
    }
    c
}

pub fn view(s: &App, cx: &mut Cx<App>, key: &str, main_kit: &Kit) -> El {
    let k = cx.kit();
    let name = s.ov.d.project_name(key);
    let lead = lead_name(s, key);
    let line = match (s.ov.own(), mine(s, key).len(), handled(s, key).len()) {
        (Own::Looking, 0, 0) => "Looking for decisions".into(),
        (Own::Failed, 0, 0) => "Couldn't read decisions".into(),
        (_, needs, handled) => summary(needs, handled, lead.as_deref()),
    };
    let one_page = agenthail_ui::form::one_page();
    let heading = row()
        .w_full()
        .max_w(MAX_W)
        .flex_wrap()
        .gap(12.0)
        .items_center()
        .children((!one_page).then(|| ui::avatar(&name, &k)))
        .child(col().gap(2.0).grow(1.0).min_w(k.text_size(160.0)).child(text("Decisions".to_string()).font(k.text(PAGE)).color(agenthail_ui::theme::ink())).child(text(line).key("decisions-summary").font(k.text(META)).color(agenthail_ui::theme::ink2()).wrap().w_full()))
        .child(filter(s, &k));
    let gutter = agenthail_ui::form::gutter(if narrow(s, &k) { 16.0 } else { 32.0 });
    let page = col().w_full().items_center().gap(12.0).px(gutter).pt(TOP).pb(48.0).child(crate::shell::beside::head("decisions-page", TOP, heading)).child(body(s, key, &name, &k, main_kit)).on_layout({
        let pane = s.chat().id;
        move |s: &mut App, r: [f32; 4]| {
            ui::keep_width(s, pane, PAGE_WIDTH, r[2]);
        }
    });
    let main = crate::shell::beside::scrolls_headed("decisions-page", col().w_full().h_full().scroll(ScrollSpec { stick_bottom: false }), 0.0).child(page);
    let project = key.to_string();
    let short = narrow(s, &k);
    let named = (one_page || !short) && !name.is_empty();
    let page_named = !one_page && !short;
    let crumb = row()
        .gap(8.0)
        .items_center()
        .shrink()
        .min_w(0.0)
        .children((short || one_page).then(|| ui::avatar(&name, &k)))
        .children(named.then(|| text(name.clone()).font(k.text(BODY)).color(agenthail_ui::theme::ink2()).truncate().max_w(240.0).shrink().min_w(0.0).on_press(move |s: &mut App| crate::over::nav::send(s, agenthail_ui::nav::Event::ProjectRow(project.clone())))))
        .children(page_named.then(|| text("/".to_string()).font(k.text(BODY)).color(agenthail_ui::theme::ink3())))
        .children(page_named.then(|| text("Decisions".to_string()).font(k.text(agenthail_ui::theme::BODY_STRONG)).color(agenthail_ui::theme::ink()).truncate().shrink().min_w(0.0)));
    let page = Page::new(main).title(crate::over::nav::title(s, &k, crumb)).actions(row().gap(10.0).items_center().child(crate::over::projects::menu_button(key, &k)).children(ui::needs_button(s, &k)));
    ui::frame(cx, s, Some(crate::shell::sidebar::sidebar(s, Some(key), None, &k)), page, main_kit)
}
