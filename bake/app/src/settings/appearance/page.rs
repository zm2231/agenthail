use feed::look as fl;
use rune::{El, text};
use rune_kit::{Kit, SegmentedControl};

use super::Prefs;
use super::backgrounds::grid;
use super::controls::{Segments, Slide, accents, chosen, segmented, slider, switch};
use super::custom::{accent_editor, mesh_editor};
use super::history::history;
use crate::settings::parts;
use agenthail_ui::theme::{self, META};

pub fn page(s: &Prefs, k: &Kit) -> El {
    let mut out = parts::page().key("appearance-page");
    let Some(view) = crate::look::view() else {
        return out.child(match crate::look::problem() {
            Some(p) => parts::problem(p, k),
            None if s.client.is_none() => parts::problem(super::super::unread(s).message, k),
            None => parts::reading("appearance settings", k),
        });
    };
    if !view.problems.is_empty() {
        let rows = view.problems.iter().map(|p| parts::problem(format!("ui.conf line {}: {}", p.line, p.message), k)).collect();
        out = out.child(parts::section("Problems in ui.conf", rows, Some("These lines are skipped; the rest of the file still applies.".into()), k));
    }
    if let Some(p) = crate::look::problem() {
        out = out.child(text(p).font(k.text(META)).color(theme::you()).wrap().px(4.0));
    }
    if let Some(f) = s.appearance.error.clone() {
        out = out.child(parts::failure(s, &f, k));
    }
    let text_size = Slide { key: "text.scale", label: "Text size", range: (0.8, 1.6), fallback: 1.0, unit: "×" };
    if agenthail_ui::form::touch() && s.settings.is_none() {
        return out.child(parts::reading("appearance settings", k));
    }
    if crate::settings::view_only(s) {
        return out.child(parts::section("", vec![slider(s, &view, text_size, false, k)], None, k)).child(parts::elsewhere("Text size is this phone's own. Colours and backgrounds are chosen", k));
    }
    let device = crate::look::device();
    let only = format!("This {} only", parts::own());
    let scope_control = parts::segments(SegmentedControl::new(&["All devices", only.as_str()], Some(usize::from(s.appearance.here))).label("Apply changes to"), true, k)
        .on_pick(|s: &mut Prefs, i, _| s.appearance.here = i == 1 && !crate::look::device().is_empty())
        .build(k)
        .key("appearance-scope");
    let scope_detail = (!device.is_empty()).then(|| format!("This {} is {device}.", parts::own()));
    let mut general = vec![
        parts::line("Apply changes to", scope_detail, scope_control, k),
        segmented(s, &view, Segments { key: "theme", label: "Appearance", choices: &[("System", "system"), ("Light", "light"), ("Dark", "dark")], fallback: "system" }, false, k),
        accents(s, &view, k),
    ];
    general.extend(accent_editor(s, k));
    general.push(slider(s, &view, text_size, false, k));
    out = out.child(parts::section("", general, None, k));
    let chosen_background = chosen(&view, "background", "");
    let is_image = chosen_background.starts_with("image:") || chosen_background.starts_with("art:");
    let mut background = vec![grid(s, &view, k)];
    background.extend(mesh_editor(s, k));
    background.push(slider(s, &view, Slide { key: "background.dim", label: "Dim", range: (0.0, 0.8), fallback: 0.0, unit: "" }, false, k));
    background.push(slider(s, &view, Slide { key: "background.opacity", label: "Strength on empty views", range: (0.0, 1.0), fallback: 1.0, unit: "" }, false, k));
    background.push(slider(s, &view, Slide { key: "background.session-opacity", label: "Strength in a chat", range: (0.0, 1.0), fallback: 1.0, unit: "" }, false, k));
    if is_image {
        background.push(segmented(s, &view, Segments { key: "background.fit", label: "Fit", choices: &[("Cover", "cover"), ("Contain", "contain"), ("Center", "center"), ("Tile", "tile")], fallback: "cover" }, false, k));
        background.push(segmented(s, &view, Segments { key: "background.position", label: "Position", choices: &[("Center", "center"), ("Top", "top"), ("Bottom", "bottom"), ("Left", "left"), ("Right", "right")], fallback: "center" }, false, k));
    }
    out = out.child(parts::section("Background", background, None, k));
    let glass_off = chosen(&view, "glass", "on") != "on";
    out = out.child(parts::section(
        "Glass",
        vec![
            switch(s, &view, "glass", "Translucent panes", "on", false, k),
            slider(s, &view, Slide { key: "glass.blur", label: "Blur", range: (0.0, 64.0), fallback: 30.0, unit: " pt" }, glass_off, k),
            slider(s, &view, Slide { key: "glass.opacity", label: "Pane tint", range: (0.0, 1.0), fallback: 0.3, unit: "" }, glass_off, k),
            slider(s, &view, Slide { key: "glass.composer.opacity", label: "Floating controls tint", range: (0.0, 1.0), fallback: 0.5, unit: "" }, glass_off, k),
            segmented(s, &view, Segments { key: "glass.tint", label: "Tint colour", choices: &[("Window", "ground"), ("Accent", "accent")], fallback: "ground" }, glass_off, k),
            switch(s, &view, "glass.readability", "Keep text readable", "auto", glass_off, k),
        ],
        Some("Panes are translucent only in dark appearance; light appearance uses solid panes.".into()), k));
    let no_texture = chosen(&view, "texture", "none") == "none";
    out = out.child(parts::section(
        "Texture",
        vec![
            segmented(s, &view, Segments { key: "texture", label: "Texture", choices: &[("None", "none"), ("Grain", "grain"), ("Scanlines", "scanlines")], fallback: "none" }, false, k),
            slider(s, &view, Slide { key: "texture.strength", label: "Strength", range: (0.0, 0.6), fallback: 0.2, unit: "" }, no_texture, k),
        ],
        None, k));
    out = out.child(history(s, k));
    let notes = fl::NOT_DRAWN.iter().map(|n| parts::words(*n, k)).collect();
    out.child(parts::section("Not drawn in this app yet", notes, Some("These still apply on the other Agenthail apps.".into()), k))
}
