use feed::prefs::{self, CompactDraft, CompactRoot, Compaction, Hold, RemoteControl};
use rune::{El, col, row, text};
use rune_kit::{Collapsible, ControlSize, Kit, SegmentedControl, TextInput};
use time::OffsetDateTime;

use super::parts::{self, fact, line, section};
use super::{Prefs, Read, Section, busy, send_compaction, write};
use agenthail_ui::theme::{self, META};

fn remote(s: &Prefs, rc: &RemoteControl, k: &Kit) -> El {
    let titles = prefs::root_titles(&rc.roots.iter().map(|r| r.root.as_str()).collect::<Vec<_>>(), &s.home);
    let rows = rc
        .roots
        .iter()
        .zip(titles)
        .map(|(root, title)| {
            let control = match root.problem.as_deref().filter(|p| !p.is_empty()) {
                Some(problem) => text(prefs::settings_problem(problem)).font(k.text(META)).color(theme::fail()).wrap().max_w(260.0),
                None => {
                    let on = root.at_startup == Some(true);
                    let path = root.root.clone();
                    let key = format!("remote-{}", root.root);
                    parts::switch(&key, &format!("Remote Control at startup for {title}"), on, busy(s), move |s| {
                        let path = path.clone();
                        write(s, format!("remote-{path}"), Section::Remote, &[Read::Remote], move |c| c.set_remote_control(&path, !on).map(drop));
                    }, k)
                }
            };
            let detail = (root.problem.is_none() && root.at_startup.is_none()).then(|| "Not set; Claude's default applies".to_string());
            line(&title, detail, control, k)
        })
        .collect();
    section(
        "Claude Remote Control at startup",
        rows,
        Some("New Claude sessions on an account with this on start Remote Control, so what you write here reaches them as your own turn. Sessions already running keep what they started with.".into()), k)
}

fn holds(s: &Prefs, root: &CompactRoot, all: &[Hold], k: &Kit) -> Option<El> {
    let lines = prefs::hold_lines(root, all, OffsetDateTime::now_utc());
    if lines.is_empty() {
        return None;
    }
    let open = s.holds_open.contains(&root.root);
    let key = root.root.clone();
    let mut c = Collapsible::new(format!("Not compacted recently · {}", lines.len()), open).ghost().on_toggle(move |s: &mut Prefs| {
        if !s.holds_open.remove(&key) {
            s.holds_open.insert(key.clone());
        }
    });
    for l in lines {
        c = c.child(text(l).font(k.text(META)).color(theme::ink2()).wrap());
    }
    Some(row().w_full().px(16.0).py(4.0).child(c.build(k).w_full()))
}

fn titles(s: &Prefs, c: &Compaction) -> Vec<String> {
    prefs::root_titles(&c.roots.iter().map(|r| r.root.as_str()).collect::<Vec<_>>(), &s.home)
}

fn root_card(s: &Prefs, title: &str, root: &CompactRoot, all: &[Hold], k: &Kit) -> El {
    let idle = &root.agenthail_idle_compaction;
    let mut rows = vec![fact("Window", prefs::window_label(root.auto_compact_window.as_ref()), k)];
    rows.extend(prefs::model_lines(root).into_iter().map(|(model, window)| fact(&model, window, k)));
    rows.push(fact("Autocompact", prefs::toggle_label(root.auto_compact_enabled).into(), k));
    rows.push(fact("Idle compaction", prefs::toggle_label(root.idle_compaction).into(), k));
    rows.push(fact("Agenthail idle compaction", prefs::agenthail_idle_label(idle), k));
    if let Some(pre) = prefs::pre_limit_label(idle) {
        rows.push(fact("Before a usage limit", pre, k));
    }
    rows.extend(prefs::override_lines(root).into_iter().map(|w| parts::words(w, k)));
    rows.extend(holds(s, root, all, k));
    section(title, rows, None, k)
}

fn tri(key: &'static str, value: Option<bool>, set: fn(&mut CompactDraft, Option<bool>), k: &Kit) -> El {
    let picked = match value {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    super::parts::segments(SegmentedControl::new(&["Leave as is", "On", "Off"], Some(picked)).label(key), true, k)
        .on_pick(move |s: &mut Prefs, i, _| {
            if busy(s) {
                return;
            }
            s.saved_notice = false;
            set(&mut s.draft, [None, Some(true), Some(false)][i.min(2)]);
        })
        .build(k)
        .key(format!("settings-{key}"))
}

pub fn draft(s: &Prefs) -> CompactDraft {
    CompactDraft { model: s.model.text.clone(), window: s.window.text.clone(), min_tokens: s.min_tokens.text.clone(), pre_limit: s.pre_limit.text.clone(), ..s.draft.clone() }
}

fn save(s: &mut Prefs) {
    let d = draft(s);
    if d.problem().is_some() || !d.changes() || d.root.is_empty() {
        return;
    }
    send_compaction(s, d);
}

fn input(s: &Prefs, edit: &rune::TextEdit, label: &str, hint: &str, pick: for<'a> fn(&'a mut Prefs) -> &'a mut rune::TextEdit, k: &Kit) -> El {
    TextInput::new(edit).label(label.to_string()).placeholder(hint.to_string()).width(Some(parts::field(220.0))).disabled(busy(s)).on_edit(pick).on_change(|s: &mut Prefs, _| s.saved_notice = false).build(k)
}

fn change(s: &Prefs, c: &Compaction, layer: &mut Vec<El>, k: &Kit) -> El {
    let choices = titles(s, c).into_iter().zip(&c.roots).map(|(t, r)| (t, r.root.clone())).collect();
    let root = parts::select(s, parts::Picker { key: "settings-compact-root", label: "Account folder", disabled: busy(s) }, choices, &s.draft.root, layer, |s, value| {
        s.draft.root = value;
        s.draft_orphaned = false;
    }, k);
    let d = draft(s);
    let busy = busy(s);
    let status = match (d.problem(), s.notes.get(&Section::Compaction)) {
        _ if s.draft_orphaned => text("The account folder this change was for is gone. Choose one to save it to.").font(k.text(META)).color(theme::fail()).wrap(),
        (Some(p), _) => text(p).font(k.text(META)).color(theme::fail()).wrap(),
        (None, Some(f)) => parts::failure(s, &save_failure(f), k),
        (None, None) if s.saved_notice => text("Saved.").font(k.text(META)).color(theme::ink2()),
        _ => text(""),
    };
    let save_button = parts::button("Save").control_size(ControlSize::Small).disabled(busy || d.problem().is_some() || !d.changes() || d.root.is_empty()).on_press(save).build(k).key("settings-compact-save");
    let rows = vec![
        line("Account folder", None, root, k),
        line("Model", None, input(s, &s.model, "Model", "Blank for every model", |s| &mut s.model, k), k),
        line("Window", None, input(s, &s.window, "Window", "tokens, auto, or unset", |s| &mut s.window, k), k),
        line("Autocompact", None, tri("autocompact", s.draft.enabled, |d, v| d.enabled = v, k), k),
        line("Idle compaction", None, tri("idle-compaction", s.draft.idle, |d, v| d.idle = v, k), k),
        line("Agenthail idle compaction", None, tri("agenthail-idle", s.draft.agenthail_idle, |d, v| d.agenthail_idle = v, k), k),
        line("From context size", None, input(s, &s.min_tokens, "From context size", "tokens, 200000 by default", |s| &mut s.min_tokens, k), k),
        line("Before a usage limit, from", None, input(s, &s.pre_limit, "Before a usage limit", "percent, 90 by default, or off", |s| &mut s.pre_limit, k), k),
        row().w_full().gap(12.0).items_center().px(16.0).py(12.0).child(col().grow(1.0).min_w(0.0).child(status)).child(save_button),
    ];
    section("Change", rows, None, k)
}

fn file_failure(f: &prefs::Failure) -> prefs::Failure {
    if f.denied || !(f.message.contains(".json") || f.message.contains("JSON object") || f.message.contains("Agenthail config")) {
        return f.clone();
    }
    prefs::Failure { message: prefs::settings_problem(&f.message), ..f.clone() }
}

fn save_failure(f: &prefs::Failure) -> prefs::Failure {
    if f.denied {
        return f.clone();
    }
    if f.uncertain {
        return prefs::Failure { message: "Agenthail didn't confirm whether this change was saved. What shows is what it reports now.".into(), ..f.clone() };
    }
    prefs::Failure { message: "Agenthail couldn't save this change to the account's Claude settings.".into(), ..f.clone() }
}

pub fn page(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> El {
    let mut out = parts::page();
    if super::view_only(s) {
        return out.child(parts::elsewhere("Remote Control and compaction are set", k));
    }
    match &s.remote {
        None => out = out.child(parts::reading("Remote Control", k)),
        Some(Err(f)) => out = out.child(parts::failure(s, &file_failure(f), k)),
        Some(Ok(rc)) if rc.shown() => out = out.child(remote(s, rc, k)),
        Some(Ok(_)) => {}
    }
    if let Some(f) = s.notes.get(&Section::Remote) {
        out = out.child(parts::failure(s, &save_failure(f), k));
    }
    out = out.child(section(
        "Compaction",
        vec![parts::words("Choose when Claude compacts a conversation. Each Claude account folder below has its own settings, and Change sets them. Claude's own settings reach sessions started after a change. Agenthail's idle compaction compacts a large conversation that has gone idle before its cache expires, and takes effect at once.", k)],
        None, k));
    match &s.compaction {
        None => out.child(parts::reading("Claude settings", k)),
        Some(Err(f)) => out.child(parts::failure(s, &file_failure(f), k)),
        Some(Ok(c)) if c.roots.is_empty() => out.child(text("No Claude accounts.").font(k.text(META)).color(theme::ink2()).px(4.0)),
        Some(Ok(c)) => out.children(titles(s, c).iter().zip(&c.roots).map(|(t, r)| root_card(s, t, r, c.holds(), k))).child(change(s, c, layer, k)),
    }
}
