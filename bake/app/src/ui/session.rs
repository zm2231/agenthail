use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use agenthail_ui::theme::{space, radius};
use rune_kit::Kit;
use super::*;
use crate::Confirm;
use crate::shell::beside;
use super::chat_look as look;
use agenthail_ui::form;

const COMPOSER_BELOW: f32 = 18.0;
const COMPOSER_OVER: f32 = 120.0;
// Taller than the composer's overlap, so the composer covers only conversation, never a waiting card.
const CONVERSATION_MIN: f32 = COMPOSER_OVER + 48.0;
const REFUSED_MAX: f32 = 220.0;

pub(crate) fn header(s: &App, x: &Session, k: &Kit) -> El {
    let (label_value, tone) = x.status(feed::derive::sessions::listed_need(x, &s.ov.needs), s.ov.d.shown);
    let mark = if tone == feed::catalog::Tone::NeedsYou { Some(crate::marks::Mark::YourMove) } else { crate::marks::Mark::of(x, tone == feed::catalog::Tone::Working) };
    let place: Vec<String> = std::iter::once(x.project_name()).chain(x.checkout.branch.clone()).chain(std::iter::once(x.host.name.clone())).filter(|p| !p.trim().is_empty()).collect();
    let dirty = x.checkout.dirty.then(|| {
        let note = feed::edits::checkout_note(x, &s.sessions).unwrap_or_default();
        text("· uncommitted").font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()).help(note).key("checkout-dirty")
    });
    let (name, font) = (x.title(), k.text(agenthail_ui::theme::TITLE));
    let floor = rune::text::advance(&name, font).ceil().min(k.text_size(80.0));
    let title = row()
        .grow(1.0)
        .w(1.0)
        .min_w(0.0)
        .gap(space::S8)
        .items_center()
        .child(crate::marks::kind(&x.surface, k).help(x.surface.clone()))
        .child(text(name).key("session-title").font(font).color(agenthail_ui::theme::ink()).truncate().shrink().min_w(floor).max_w(k.text_size(360.0)))
        .children(super::ready::led_by(s, &x.id).map(|_| look::lead_pill(k)))
        .child(row().key("session-status").help(label_value).children(mark.map(|m| crate::marks::glyph(m, k))))
        .child(
            row()
                .key("session-place")
                .grow(1.0)
                .w(1.0)
                .min_w(0.0)
                .h(k.text(agenthail_ui::theme::META).line_px())
                .flex_wrap()
                .clip_soft(0.0)
                .a11y_clip()
                .child(el().w(0.0).h(k.text(agenthail_ui::theme::META).line_px()))
                .child(text(place.join(" · ")).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink3()))
                .children(dirty.map(|d| d.ml(space::S4))),
        );
    let bar = row()
        .key("session-header")
        .w_full()
        .min_h(44.0)
        .gap(space::S8)
        .items_center()
        .px(agenthail_ui::form::gutter(space::S32))
        .py(space::S4)
        .child(title)
        .child(focus_switch(k))
        .child(crate::over::panel::button(s, k))
        .child(session_menu::button(x, k));
    if agenthail_ui::form::touch() { bar } else { bar.window_drag() }
}

pub(crate) fn title(s: &App, x: &Session, k: &Kit) -> El {
    let working = x.status(feed::derive::sessions::listed_need(x, &s.ov.needs), s.ov.d.shown).1 == feed::catalog::Tone::Working;
    let leads = super::ready::led_by(s, &x.id).map(|p| (p.key.clone(), format!("Leads {}", p.name)));
    let project = leads.as_ref().map_or_else(|| x.project_name(), |(_, words)| words.clone());
    let place: Vec<String> = [Some(project), x.checkout.branch.clone()].into_iter().flatten().filter(|p| !p.trim().is_empty()).collect();
    let name = row()
        .w_full()
        .gap(space::S4)
        .items_center()
        .child(text(x.title()).font(k.text(BODY_STRONG)).color(agenthail_ui::theme::ink()).truncate().shrink().min_w(0.0))
        .children(crate::marks::Mark::of(x, working).map(|m| crate::marks::glyph(m, k)));
    let title = col().key("chat-title").min_w(0.0);
    let title = if form::one_page() { title.grow(1.0).w(1.0) } else { title.shrink() };
    let title = match leads {
        Some((key, words)) => title.role("link").label(format!("{}. {words}", x.title())).on_press(move |s: &mut App| crate::over::nav::send(s, agenthail_ui::nav::Event::ProjectRow(key.clone()))),
        None => title,
    };
    title.child(name).child(text(place.join(" · ")).font(k.text(CAPTION)).color(agenthail_ui::theme::ink3()).truncate().w_full())
}

fn lead_strip(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let project = super::ready::led_by(s, &x.id)?;
    let words = format!("Leads {}", project.name);
    let key = project.key.clone();
    Some(
        row()
            .key("lead-strip")
            .w_full()
            .max_w(look::COLUMN)
            .px(look::COLUMN_PAD)
            .pb(space::S8)
            .child(
                row()
                    .gap(space::S4)
                    .items_center()
                    .radius(radius::CONTROL)
                    .role("link")
                    .label(words.clone())
                    .hover(agenthail_ui::theme::hover())
                    .on_press(move |s: &mut App| crate::over::nav::send(s, agenthail_ui::nav::Event::ProjectRow(key.clone())))
                    .child(text(words).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()))
                    .child(icon(&icons::ARROW_RIGHT, k.text_size(12.0)).color(agenthail_ui::theme::ink3())),
            ),
    )
}

pub(crate) fn composer(s: &App, x: &Session, k: &Kit) -> El {
    let pane = s.chat().id;
    let input = super::paste::field(s, text_input(crate::shell::swipe::draft(s), k.text(BODY))
        .key(s.chat().key("composer"))
        .label(format!("Message {}", x.title()))
        .w_full()
        .min_h(k.text_size(22.0))
        .color(agenthail_ui::theme::ink())
        .on_edit(move |s: &mut App| s.chats.composer(pane)))
        .on_input_key(super::chat_pane::keyed(pane, super::complete::key))
        .on_submit(super::chat_pane::act(pane, send))
        .chain_on_focus_change(super::chat_pane::focused(pane));
    let send_button = super::send_bar::send(s, &x.id, k);
    let attention = super::send_bar::attention(s, x, k);
    let (stuck, line) = match (s.unsent.has(&x.id), attention) {
        (true, attention) => (Some(stuck(s, &x.id, attention.unwrap_or_else(|| text("")), k)), None),
        (false, attention) => (None, attention.map(|a| row().key("composer-attention").w_full().px(space::S12).pb(space::S8).child(a.truncate().shrink().min_w(0.0)))),
    };
    let input = super::composer_fit::finger_sized(input, k.text(BODY).line_px(), super::composer_fit::slot(k));
    let input = super::composer_fit::hinted(input, crate::shell::swipe::draft(s), placeholder(s, x), k.text(BODY), agenthail_ui::theme::ink3(), super::composer_fit::slot(k));
    let (edge, around) = if form::touch() { (space::S4, 0.0) } else { (space::S8, space::S2) };
    let tools = super::composer_fit::Tools { attach: super::attach::button(s, &x.id, k), stop: super::send_bar::stop(s, &x.id, k), steer: super::send_bar::steer(s, x, k), send: send_button };
    let bar = row().key("composer-row").w_full().gap(space::S8).items_end().py(edge);
    let bar = match (form::touch(), tools.stacked()) {
        (true, stacked) => bar.pl(space::S16).pr(if stacked { space::S16 } else { edge }),
        (false, true) => bar.px(space::S12),
        (false, false) => bar.px(edge),
    };
    let (bar, tools) = tools.beside(bar, super::composer_fit::field(input).py(around));
    let bar = super::composer_fit::fit(bar, k.text_size(22.0) + 2.0 * space::S2, space::S8, k);
    let box_el = col()
        .key("composer-box")
        .w_full()
        .max_w(look::COLUMN)
        .radius(radius::CARD)
        .backdrop_blur(agenthail_ui::theme::paint().blur)
        .fill(agenthail_ui::theme::glass())
        .border(if s.chat().dropping { 1.5 } else { 1.0 }, if s.chat().dropping { agenthail_ui::theme::accent() } else { agenthail_ui::theme::glass_edge().unwrap_or_else(agenthail_ui::theme::line) })
        .child(super::composer_fit::docks(
            s,
            "composer-stack",
            col()
                .w_full()
                .children(super::notice::above(s, x, k))
                .children(crate::ui::background::dock(s, x, k))
                .children(crate::ui::queue::dock(s, x, k))
                .children(super::attach::chips(s, &x.id, k).map(|c| col().w_full().px(space::S12).pt(10.0).child(c))),
        ))
        .children(super::complete::search(s, x, k))
        .children(super::complete::menu(s, x, k))
        .children(super::paste::editor(s, k))
        .child(bar)
        .children(tools.map(|t| t.px(space::S4).pb(space::S4)))
        .children(stuck)
        .children(line)
        .on_layout(|_: &mut App, r: [f32; 4]| crate::trace::composer(r));
    dock(s, x, super::composer_fit::capped(s, box_el, COMPOSER_BELOW, k), k)
}

pub(crate) fn foot_most(k: &Kit) -> Option<f32> {
    form::foot_room().map(|room| (room - COMPOSER_BELOW - form::foot() - k.text(agenthail_ui::theme::META).line_px() - 2.0 * space::S8).max(form::TARGET))
}

fn dock(s: &App, x: &Session, box_el: El, k: &Kit) -> El {
    let box_el = crate::shell::swipe::measured(s, box_el, |s, r| s.chat_mut().cover.set_box_top(r[1]));
    let box_el = if form::touch() { col().w_full().items_center().child(rune::el().key("composer-corners").pin(Some(0.0), Some(0.0), Some(0.0), None).h(radius::CARD).fill(agenthail_ui::theme::ground()).a11y_hidden()).child(box_el) } else { box_el };
    let (column, edge) = if form::touch() { (look::COLUMN - 2.0 * look::COLUMN_PAD, look::COLUMN_PAD) } else { (look::COLUMN, agenthail_ui::form::gutter(space::S24)) };
    let covered = col().key("composer-dock").w_full().max_w(column).items_center().children(crate::over::lead::crew_line(s, &x.id, k)).child(box_el);
    let covered = crate::shell::swipe::measured(s, covered, |s, r| s.chat_mut().cover.set_composer(r));
    crate::shell::narrow::foot_of(col()).items_center().px(edge).pb(COMPOSER_BELOW + agenthail_ui::form::foot()).mt(-s.chat().cover.composer.map_or(COMPOSER_OVER, |r| (r[3] - radius::CARD).max(0.0))).child(covered)
}

fn placeholder(s: &App, x: &Session) -> String {
    match &s.link.problem {
        Some(problem) if !(form::touch() && super::connect::bar_shown(s)) => format!("{} · Message {}…", problem.bar(None), x.title()),
        _ => format!("Message {}…", x.title()),
    }
}

pub(crate) fn counts(diff: &rune_kit::diff::FileDiff) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for hunk in &diff.hunks {
        for line in &hunk.lines {
            match line.kind {
                rune_kit::diff::LineKind::Added => added += 1,
                rune_kit::diff::LineKind::Removed => removed += 1,
                rune_kit::diff::LineKind::Context => {}
            }
        }
    }
    (added, removed)
}

#[cfg(test)]
thread_local! {
    pub(crate) static DIFFS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn file_diff(path: String, old: &str, new: &str) -> rune_kit::diff::FileDiff {
    #[cfg(test)]
    DIFFS.set(DIFFS.get() + 1);
    rune_kit::diff::FileDiff::from_texts(path, old, new)
}

pub(crate) struct FileTotal {
    pub(crate) path: String,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) edits: usize,
}

fn hash_of(it: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    it.hash(&mut hasher);
    hasher.finish()
}

#[derive(Default)]
pub struct Counted(RefCell<HashMap<String, (u64, Rc<[Rc<Change>]>)>>);

struct Change {
    texts: u64,
    path: String,
    added: usize,
    removed: usize,
    diff: rune_kit::diff::FileDiff,
}

impl Counted {
    fn keep_to(&self, items: &[feed::Item]) {
        let mut known = self.0.borrow_mut();
        if known.len() > items.len() {
            let there: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
            known.retain(|id, _| there.contains(id.as_str()));
        }
    }

    fn of(&self, item: &feed::Item) -> (u64, Rc<[Rc<Change>]>) {
        let now = hash_of((&item.title, &item.text));
        let before = self.0.borrow().get(&item.id).cloned();
        if let Some(known) = before.as_ref().filter(|(at, _)| *at == now) {
            return known.clone();
        }
        let changes: Rc<[Rc<Change>]> = feed::edits::edits(std::slice::from_ref(item))
            .into_iter()
            .map(|e| {
                let texts = hash_of((&e.path, &e.old, &e.new));
                if let Some(same) = before.iter().flat_map(|(_, known)| known.iter()).find(|c| c.texts == texts) {
                    return same.clone();
                }
                let diff = file_diff(e.path.clone(), &e.old, &e.new);
                let (added, removed) = counts(&diff);
                Rc::new(Change { texts, path: e.path, added, removed, diff })
            })
            .collect();
        self.0.borrow_mut().insert(item.id.clone(), (now, changes.clone()));
        (now, changes)
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct EditId {
    item: String,
    path: String,
    nth: usize,
}

#[derive(Clone, Default)]
pub struct Shown {
    pub chat: String,
    edits: Option<u64>,
    files: Vec<EditId>,
}

/// What a pane's Changes page keeps.
#[derive(Default)]
pub struct Edits {
    pub diff: rune_kit::diff::DiffState,
    shown: Shown,
}

/// Where a chat's edits are laid out: the window's panel, or a pane's own page.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum DiffOf {
    Panel,
    Pane(super::chat_pane::Id),
}

impl DiffOf {
    fn of(self, s: &App) -> (&rune_kit::diff::DiffState, &Shown) {
        match self {
            DiffOf::Pane(id) if let Some(pane) = s.chats.get(id) => {
                let edits = pane.page::<Edits>();
                (&edits.diff, &edits.shown)
            }
            _ => (&s.diff, &s.diff_shown),
        }
    }

    fn of_mut(self, s: &mut App) -> (&mut rune_kit::diff::DiffState, &mut Shown) {
        match self {
            DiffOf::Pane(id) if s.chats.get(id).is_some() => {
                let edits = s.chats.get_mut(id).expect("the pane is there").page_mut::<Edits>();
                (&mut edits.diff, &mut edits.shown)
            }
            _ => (&mut s.diff, &mut s.diff_shown),
        }
    }

    /// A name for one of its elements, as it may be drawn in several places at once.
    fn key(self, name: &str) -> String {
        match self {
            DiffOf::Panel => name.to_string(),
            DiffOf::Pane(id) => format!("{name}-page-{id}"),
        }
    }
}

pub(crate) fn show_edits(s: &mut App, id: &str) {
    show_edits_in(s, DiffOf::Panel, id);
}

pub(crate) fn show_edits_in(s: &mut App, place: DiffOf, id: &str) {
    let edits = edits_key(s, id);
    let (_, shown) = place.of(s);
    if shown.chat == id && shown.edits == edits {
        return;
    }
    let (files, diffs): (Vec<_>, Vec<_>) = edited(s, id).into_iter().rev().unzip();
    let (diff, shown) = place.of_mut(s);
    let same = shown.chat == id;
    let folded: HashSet<EditId> = std::mem::take(&mut shown.files).into_iter().enumerate().filter(|(at, _)| same && diff.collapsed(*at)).map(|(_, file)| file).collect();
    diff.set_files(diffs);
    for (at, _) in files.iter().enumerate().filter(|(_, file)| folded.contains(file)) {
        diff.set_collapsed(at, true);
    }
    *shown = Shown { chat: id.to_string(), edits, files };
}

fn edited(s: &App, id: &str) -> Vec<(EditId, rune_kit::diff::FileDiff)> {
    let Some(pane) = s.panes.get(id) else { return Vec::new() };
    let mut out = Vec::new();
    for item in pane.transcript.items().iter().filter(|i| i.kind == "toolCall") {
        let changes = pane.counted.of(item).1;
        for (at, e) in changes.iter().enumerate() {
            let nth = changes[..at].iter().filter(|c| c.path == e.path).count();
            let mut diff = e.diff.clone();
            let path = Some(short_path(s, id, &e.path));
            (diff.old_path, diff.new_path) = (path.clone(), path);
            out.push((EditId { item: item.id.clone(), path: e.path.clone(), nth }, diff));
        }
    }
    out
}

fn edits_key(s: &App, id: &str) -> Option<u64> {
    let pane = s.panes.get(id)?;
    let mut hasher = DefaultHasher::new();
    let mut any = false;
    for (at, changes) in pane.transcript.items().iter().filter(|i| i.kind == "toolCall").map(|i| pane.counted.of(i)) {
        for e in changes.iter() {
            any = true;
            (at, short_path(s, id, &e.path)).hash(&mut hasher);
        }
    }
    any.then(|| hasher.finish())
}

fn has_edits(s: &App, id: &str) -> bool {
    s.panes.get(id).is_some_and(|p| p.transcript.items().iter().any(|i| i.kind == "toolCall" && !p.counted.of(i).1.is_empty()))
}

pub(crate) fn file_totals(s: &App, id: &str) -> Vec<FileTotal> {
    let mut out: Vec<FileTotal> = Vec::new();
    let Some(pane) = s.panes.get(id) else { return out };
    pane.counted.keep_to(pane.transcript.items());
    for item in pane.transcript.items().iter().filter(|i| i.kind == "toolCall") {
        for e in pane.counted.of(item).1.iter() {
            let path = short_path(s, id, &e.path);
            match out.iter_mut().find(|f| f.path == path) {
                Some(f) => {
                    f.added += e.added;
                    f.removed += e.removed;
                    f.edits += 1;
                }
                None => out.push(FileTotal { path, added: e.added, removed: e.removed, edits: 1 }),
            }
        }
    }
    out
}

fn focus_switch(k: &Kit) -> El {
    let on = transcript::focused();
    let side = |key: &'static str, label: &'static str, chosen: bool, to: bool| look::segment(key, label, chosen, k).role("button").on_press(move |s: &mut App| transcript::set_focus(s, to));
    row()
        .key("focus-switch")
        .gap(space::S2)
        .items_center()
        .help(if on { "Show each turn's tool work where it happened" } else { "Fold each turn's tool work just before its reply" })
        .child(side("focus-on", "Focus", on, true))
        .child(side("focus-off", "Show work", !on, false))
}

pub(crate) fn changes_panel(s: &App, id: &str, k: &Kit) -> El {
    changes_in(s, DiffOf::Panel, id, k)
}

pub(crate) fn changes_in(s: &App, place: DiffOf, id: &str, k: &Kit) -> El {
    if !has_edits(s, id) {
        let note = session(s, id).and_then(|x| feed::edits::checkout_note(x, &s.sessions)).map(|n| format!("{n} Only edits made in this conversation show here."));
        return col()
            .w_full()
            .grow(1.0)
            .items_center()
            .justify_center()
            .gap(space::S8)
            .padding(space::S24)
            .child(icon(&icons::BRANCH, k.text_size(22.0)).color(ink3()))
            .child(text("No file edits in this chat yet").font(k.text(BODY_STRONG)).color(ink2()))
            .child(text("Edits the agent makes show here as diffs, newest first.").font(k.text(META)).color(ink3()).wrap().max_w(260.0))
            .children(note.map(|n| text(n).font(k.text(META)).color(you()).wrap().max_w(260.0).key("changes-checkout-note")));
    }
    let (solid, look) = crate::look::diff(k, crate::look::Surface::Pane);
    let look = look.border(rune::Color::TRANSPARENT).header(agenthail_ui::theme::ground()).hover(agenthail_ui::theme::hover());
    let diff = rune_kit::diff::DiffView::new(move |s: &App| place.of(s).0, move |s: &mut App| place.of_mut(s).0).key(place.key("diff")).on_scroll_offset(beside::remember(&diff_scroll(place))).look(look).file_header({
        let k = k.clone();
        move |s: &App, f, collapsed| file_row(s, place, f, collapsed, &k)
    });
    beside::starts_below(&place.key("changes-panel"), col().w_full().grow(1.0).min_h(0.0).px(super::panel::INSET - space::S8).pb(space::S8).child(diff.build(s, &solid)))
}

pub const DIFF_SCROLL: &str = "diff/scroll";

pub(crate) fn diff_scroll(place: DiffOf) -> String {
    format!("{}/scroll", place.key("diff"))
}

fn file_row(s: &App, place: DiffOf, f: usize, collapsed: bool, k: &Kit) -> El {
    let Some(file) = place.of(s).0.files().get(f) else { return el() };
    let (adds, dels) = (file.additions(), file.deletions());
    let path = file.path().to_string();
    let count = |n: usize, sign: &str, color| (n > 0).then(|| text(format!("{sign}{n}")).font(k.text(META)).color(color));
    let row = row()
        .key(format!("file-row-{f}"))
        .w_full()
        .h(form::target(k.text_size(28.0)))
        .px(space::S8)
        .gap(space::S8)
        .items_center()
        .radius(radius::CONTROL)
        .fill(agenthail_ui::theme::raised())
        .hover(agenthail_ui::theme::hover())
        .role("button")
        .label(path.clone())
        .expanded(!collapsed)
        .on_press(move |s: &mut App| place.of_mut(s).0.set_collapsed(f, !collapsed))
        .child(icon(if collapsed { &agenthail_ui::icons::CHEVRON_RIGHT } else { &agenthail_ui::icons::CHEVRON_DOWN }, k.text_size(12.0)).color(ink3()))
        .child(text(path).font(k.text(META)).color(agenthail_ui::theme::ink()).truncate_head().min_w(0.0).shrink())
        .child(el().grow(1.0).a11y_hidden())
        .children(count(adds, "+", agenthail_ui::theme::pass()))
        .children(count(dels, "−", agenthail_ui::theme::fail()));
    row_band(row)
}

fn row_band(row: El) -> El {
    rune::row().w_full().h_full().items_center().fill(agenthail_ui::theme::ground()).child(row)
}

const CARD_MOST: f32 = 400.0;

pub(crate) fn waiting_part(s: &App, x: &Session, k: &Kit) -> Option<El> {
    let (line, card) = waiting_content(s, x, k);
    let card = card.map(|(card, washed)| match washed {
        true => col().w_full().shrink().min_h(0.0).items_center().px(agenthail_ui::form::gutter(space::S32)).pb(space::S12).child(card_region(card).max_w(look::COLUMN).max_h(k.text_size(CARD_MOST)).radius(radius::CARD).fill(agenthail_ui::theme::you_wash())),
        false => card_region(col().w_full().items_center().child(col().w_full().max_w(look::COLUMN).child(card))),
    });
    match (line, card) {
        (None, None) => None,
        (Some(line), None) => Some(line),
        (None, Some(card)) => Some(card),
        (Some(line), Some(card)) => Some(col().w_full().shrink().min_h(0.0).child(line).child(card)),
    }
}

pub(crate) fn card_region(card: El) -> El {
    col().key("card-region").w_full().shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(card)
}

pub(crate) fn waits_for_answer(s: &App, x: &Session) -> bool {
    let open = open_requests(s, x);
    if super::waiting::questions(&open) > 0 {
        return true;
    }
    open.is_empty() && feed::inspect::unreached(x).is_none() && (x.state(s.ov.d.shown) == State::NeedsYou || crate::over::need_acts::first_for(s, &x.id).is_some()) && !has_settled(s, x)
}

fn waiting_content(s: &App, x: &Session, k: &Kit) -> (Option<El>, Option<(El, bool)>) {
    let open = open_requests(s, x);
    if let Some(stop) = x.limit(s.now).filter(|_| open.is_empty()) {
        return (None, Some((super::limit::card(s, x, &stop, k), false)));
    }
    let line = waits_for_answer(s, x).then(|| question_line(s, x, k));
    if open.iter().any(|r| super::waiting::approval(r)) {
        return (line, Some((waiting_card(s, x, super::waiting::approval, true, k), true)));
    }
    if open.is_empty() && feed::inspect::unreached(x).is_some() {
        return (line, Some((waiting_card(s, x, super::waiting::question, true, k), true)));
    }
    if line.is_some() || !has_settled(s, x) {
        return (line, None);
    }
    let request = settled_request(s, x).map(|r| r.id.clone()).unwrap_or_default();
    let in_flight = s.answering.as_deref() == Some(request.as_str());
    let (glyph, label) = match (in_flight, s.answer_status.get(&request)) {
        (true, _) => (&icons::CLOCK, "Sending your answer…"),
        (_, Some(status)) if status.starts_with("Sent, not confirmed") => (&icons::CLOCK, "Answer sent, not confirmed yet"),
        _ => (&icons::CHECK_CIRCLE, "Answer sent, waiting for the agent"),
    };
    let line = row().gap(6.0).items_center().child(icon(glyph, k.text_size(12.0)).color(agenthail_ui::theme::ink3())).child(text(label).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()));
    (None, Some((col().key("answer-sent").w_full().items_center().px(agenthail_ui::form::gutter(space::S24)).pb(space::S12).child(line), false)))
}

fn question_line(s: &App, x: &Session, k: &Kit) -> El {
    if form::touch() {
        return touch_question_line(s, x, k);
    }
    let words = match super::waiting::questions(&open_requests(s, x)) {
        0 => match super::waiting::waiting_reason(x) {
            Some(reason) => format!("Waiting on you · {reason}"),
            None => "Waiting on you".to_string(),
        },
        1 => "Waiting on you · 1 question".to_string(),
        n => format!("Waiting on you · {n} questions"),
    };
    let id = x.id.clone();
    let line = row()
        .key("question-line")
        .min_w(0.0)
        .gap(space::S8)
        .items_center()
        .px(space::S8)
        .py(space::S4)
        .radius(radius::CONTROL)
        .role("button")
        .label(words.clone())
        .help("Answer in the panel's Decisions tab")
        .hover(agenthail_ui::theme::hover())
        .child(icon(&icons::HAND, k.text_size(13.0)).color(agenthail_ui::theme::you()))
        .child(text(words).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::you()).truncate().min_w(0.0))
        .on_press(super::chat_pane::act(s.chat().id, move |s, _| answer_in_panel(s, &id)));
    col().w_full().items_center().pb(space::S12).child(col().w_full().max_w(look::COLUMN).px(look::COLUMN_PAD - space::S8).child(line))
}

fn touch_question_line(s: &App, x: &Session, k: &Kit) -> El {
    let open = open_requests(s, x);
    let shown = super::waiting::shown_of(s, &x.id, &open.iter().copied().filter(|r| super::waiting::question(r)).collect::<Vec<_>>());
    let (words, named) = match super::waiting::questions(&open) {
        0 => ("Waiting on you".to_string(), super::waiting::waiting_reason(x)),
        1 => ("Waiting on you · 1 question".to_string(), shown.map(|r| super::waiting::request_heading(r, &x.title()))),
        n => (format!("Waiting on you · {n} questions"), shown.map(|r| super::waiting::request_heading(r, &x.title()))),
    };
    let id = x.id.clone();
    let label = match &named {
        Some(named) => format!("{words}. {named}"),
        None => words.clone(),
    };
    let line = row()
        .key("question-line")
        .w_full()
        .min_w(0.0)
        .min_h(form::target(0.0))
        .gap(space::S8)
        .items_center()
        .px(space::S8)
        .py(space::S4)
        .radius(radius::CONTROL)
        .role("button")
        .label(label)
        .child(icon(&icons::HAND, k.text_size(13.0)).color(agenthail_ui::theme::you()))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(text(words).font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::you()).truncate().min_w(0.0))
                .children(named.map(|named| text(named).key("question-line-named").font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::ink2()).truncate().min_w(0.0))),
        )
        .on_press(super::chat_pane::act(s.chat().id, move |s, tx| {
            answer_in_panel(s, &id);
            beside::land::<App>("panel-decisions", "own-asks", tx);
        }));
    col().w_full().items_center().pb(space::S12).child(col().w_full().max_w(look::COLUMN).px(look::COLUMN_PAD - space::S8).child(line))
}

pub(crate) fn answer_in_panel(s: &mut App, id: &str) {
    let here = s.selected().is_some_and(|open| feed::composer::current(&s.rekeyed, open) == feed::composer::current(&s.rekeyed, id));
    if !here {
        crate::over::nav::go(s, agenthail_ui::nav::Route::session(id.to_string()));
    }
    super::panel::select(s, super::panel_decisions::DECISIONS);
}

pub(crate) fn session_screen(s: &App, k: &Kit) -> El {
    let Some(id) = s.selected().map(str::to_string) else { return transcript::loading("Pick a chat".into(), k) };
    let refused = refused_replies(s, &id, k);
    let Some(x) = session(s, &id).filter(|x| !x.archived) else {
        let gone = super::gone::screen(s, &id, k);
        return match refused {
            Some(panel) => col().w_full().grow(1.0).h_full().min_h(0.0).child(panel).child(gone),
            None => gone,
        };
    };
    let center = col().grow(1.0).h_full().min_w(0.0).children((!form::touch()).then(|| header(s, x, k))).children(lead_strip(s, x, k).filter(|_| !form::touch()).map(|strip| col().w_full().items_center().child(strip))).children(crate::over::lead::part(s, &id, k)).children(refused).children(waiting_part(s, x, k));
    let bottom = match feed::notice::read_only(x) {
        Some(why) => read_only(s, x, why, k),
        None => composer(s, x, k),
    };
    let screen = crate::shell::swipe::measured(s, conversation(s, &id, center, k).child(bottom), |s, r| s.chat_mut().cover.set_bottom(r[1] + r[3]));
    if x.read_only || !x.capabilities.send { screen } else { super::attach::drop_target(s, screen) }
}

pub(crate) fn every_refused_reply(s: &App, k: &Kit) -> Option<El> {
    refused_panel(crate::notify::every_refused(s), k)
}

fn refused_replies(s: &App, id: &str, k: &Kit) -> Option<El> {
    refused_panel(crate::notify::refused(s, id), k)
}

fn refused_panel(rows: Vec<(usize, String)>, k: &Kit) -> Option<El> {
    let list = col().w_full().children(rows.iter().map(|(i, words)| refused_reply(*i, words.clone(), k)));
    (!rows.is_empty()).then(|| col().key("refused-replies").w_full().max_h(REFUSED_MAX).px(agenthail_ui::form::gutter(space::S24)).pb(space::S8).scroll(ScrollSpec { stick_bottom: false }).child(list))
}

fn refused_reply(index: usize, words: String, k: &Kit) -> El {
    let copy = words.clone();
    let buttons = row()
        .gap(6.0)
        .child(Button::new("Copy").variant(ButtonVariant::Ghost).build(k).key(format!("refused-reply-copy-{index}")).on_press(move |_: &mut App, tx: &mut Tx| tx.copy(copy.clone())))
        .child(Button::new("Dismiss").variant(ButtonVariant::Ghost).build(k).key(format!("refused-reply-dismiss-{index}")).on_press(move |s: &mut App| crate::notify::forget_refused(s, index)));
    col()
        .key(format!("refused-reply-{index}"))
        .w_full()
        .gap(6.0)
        .py(space::S8)
        .child(text("Your reply from a notification wasn't sent:").font(k.text(agenthail_ui::theme::META)).color(agenthail_ui::theme::you()))
        .child(text(words).font(k.text(BODY)).color(agenthail_ui::theme::ink()).wrap())
        .child(buttons)
}

pub(crate) fn closed_note(why: String, k: &Kit) -> El {
    col().w_full().px(space::S16).py(space::S12).child(text(why).font(k.text(BODY)).color(agenthail_ui::theme::ink2()).wrap())
}

pub(crate) fn read_only(s: &App, x: &Session, why: String, k: &Kit) -> El {
    let notice = col()
        .key("read-only")
        .w_full()
        .max_w(look::COLUMN)
        .radius(radius::CARD)
        .backdrop_blur(agenthail_ui::theme::paint().blur)
        .fill(agenthail_ui::theme::glass())
        .border(1.0, agenthail_ui::theme::glass_edge().unwrap_or_else(agenthail_ui::theme::line))
        .children(crate::ui::background::dock(s, x, k))
        .child(closed_note(why, k));
    dock(s, x, notice, k)
}

pub(crate) fn conversation(s: &App, id: &str, center: El, k: &Kit) -> El {
    let center = center.child(crate::shell::swipe::measured(s, el().w_full().h(0.0), |s, r| s.chat_mut().cover.set_top(r[1] + r[3])));
    let empty = s.panes.get(id).is_none_or(|p| p.blocks.is_empty());
    let body = if empty {
        let status = s.panes.get(id).map(|p| p.status.clone()).unwrap_or_default();
        let read = s.panes.get(id).is_some_and(|p| p.caught_up);
        let said_above = form::touch() && super::connect::bar_shown(s);
        let note = if said_above || !read && (s.link.problem.is_some() || status.starts_with("reconnecting")) {
            transcript::UNREACHED.to_string()
        } else if matches!(status.as_str(), "" | "loading" | "live") {
            "Loading the transcript…".to_string()
        } else {
            status
        };
        col().w_full().h_full().pt(crate::shell::beside::room(&transcript::list(s, id))).child(transcript::empty(s, id, note, k))
    } else {
        transcript::view(s, id, k)
    };
    center.child(col().w_full().grow(1.0).min_h(CONVERSATION_MIN).child(body))
}

pub(crate) fn stuck(s: &App, id: &str, status: El, k: &Kit) -> El {
    let status = match crate::confirm_question(s, id) {
        Some(q) => text(q).font(k.text(CAPTION)).color(theme::ink()).key("send-confirm"),
        None => status,
    };
    let actions = stuck_actions(s, id, k);
    let actions = row().w_full().gap(space::S8).items_center().flex_wrap().children(actions);
    let (inset, actions) = if form::touch() { (space::S16, actions.ml(-button_pad(k))) } else { (10.0, actions) };
    col().key(format!("send-stuck-{id}")).w_full().px(inset).pb(6.0).gap(space::S4).child(status.wrap().max_lines(2).w_full()).child(actions)
}

fn button_pad(k: &Kit) -> f32 {
    k.metrics.button.unwrap_or_else(|| rune_kit::ButtonMetrics::kit(k)).regular.padding_x
}

fn stuck_actions(s: &App, id: &str, k: &Kit) -> Vec<El> {
    let (again, back, drop, new) = (id.to_string(), id.to_string(), id.to_string(), id.to_string());
    let pane = s.chat().id;
    let mut out = Vec::new();
    if crate::can_retry(s, id) {
        out.push(Button::new("Retry").variant(ButtonVariant::Ghost).icon(&icons::ROTATE).build(k).key("send-retry").on_press(super::chat_pane::act(pane, move |s, tx| crate::retry(s, &again, tx))));
    }
    if crate::unsent_held(s, id) {
        out.push(Button::new(crate::confirm_label(s, id, Confirm::PutBack)).variant(ButtonVariant::Ghost).build(k).key("send-put-back").on_press(super::chat_pane::act(pane, move |s, _| crate::put_back_unsent(s, &back))));
    }
    out.push(Button::new(crate::confirm_label(s, id, Confirm::Discard)).variant(ButtonVariant::Ghost).build(k).key("send-dismiss").on_press(super::chat_pane::act(pane, move |s, _| crate::dismiss_unsent(s, &drop))));
    if crate::offers_new_send(s, id) {
        out.push(Button::new(crate::confirm_label(s, id, Confirm::SendNew)).variant(ButtonVariant::Ghost).build(k).key("send-new").on_press(super::chat_pane::act(pane, move |s, tx| crate::send_as_new(s, &new, tx))));
    }
    out
}
