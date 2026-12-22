use super::*;
use agenthail_ui::legible;
use rune_kit::TextRole;

#[test]
fn the_same_appearance_problem_posted_again_does_not_redraw() {
    let (tx, rx) = agenthail_ui::wake::channel();
    let mut s = State { rx: Some(rx), ..State::default() };
    let problem = Some("Couldn't read appearance settings: down".to_string());
    tx.send(Got::Problem(problem.clone())).unwrap();
    pump(&mut s);
    let shown = s.generation;
    tx.send(Got::Problem(problem)).unwrap();
    pump(&mut s);
    assert_eq!(s.generation, shown, "a retry that fails the same way changes nothing");
    tx.send(Got::Problem(None)).unwrap();
    pump(&mut s);
    assert_eq!(s.generation, shown + 1, "the problem clearing redraws");
}

use legible::contrast;

fn kit_surfaces(k: &Kit, behind: Color) -> [Color; 3] {
    let deep = over(k.c.bg_deep, behind);
    [over(k.c.bg_base, deep), deep, over(k.c.layer_01, deep)]
}

fn reads(color: Color, on: &[Color], min: f32) -> bool {
    legible::reads(color, on, min * 0.999)
}

fn one_sided_best(on: &[Color]) -> f32 {
    let lums = on.iter().map(|s| s.luminance());
    let (lo, hi) = lums.fold((f32::INFINITY, 0.0f32), |(lo, hi), l| (lo.min(l), hi.max(l)));
    ((lo + 0.05) / 0.05).max(1.05 / (hi + 0.05))
}

fn as_well_as_any(color: Color, on: &[Color], min: f32) -> bool {
    let l = color.luminance();
    let side = on.iter().all(|s| l <= s.luminance() + 1e-6) || on.iter().all(|s| l + 1e-6 >= s.luminance());
    let least = on.iter().map(|&s| contrast(color, s)).fold(f32::INFINITY, f32::min);
    side && (least >= min * 0.999 || least >= one_sided_best(on) * 0.999)
}

fn dim_text(dark: bool) -> Color {
    if dark { rune::oklch(0.42, 0.01, 270.0) } else { rune::oklch(0.72, 0.01, 270.0) }
}

#[test]
fn kits_follow_the_system_increased_contrast_and_keep_colours_that_already_read() {
    for paint in [Paint::dark(), Paint::light()] {
        let roles = Roles::of(&Kit::neutral(paint.dark));
        let behind = paint.side;
        let behinds = [behind; 3];
        for drawn in [false, true] {
            let normal = KitEnv::new(paint.dark);
            let increased = normal.increased_contrast(true);
            let plain = main_kit(&normal, &paint, roles, drawn, behinds, 1.0);
            let main = main_kit(&increased, &paint, roles, drawn, behinds, 1.0);
            assert!(reads(main.role_color(TextRole::Code), &kit_surfaces(&main, behind), 7.0), "code and diffs in the main kit hold 7:1");
            assert_eq!((main.c.icon_muted, main.c.icon_faint), (main.c.text_muted, main.c.text_faint), "icons hold with the text beside them");
            assert_eq!((plain.c.text_base, plain.c.text_muted, plain.c.text_faint), (paint.ink, paint.ink2, paint.ink3), "colours that read come back as they are");
            let on = kit_surfaces(&main, behind);
            for (got, served, min) in [(main.c.text_base, paint.ink, 7.0), (main.c.text_muted, paint.ink2, 7.0), (main.c.text_faint, paint.ink3, 4.5)] {
                assert!(reads(got, &on, min), "under increased contrast text reads at {min}:1");
                assert_eq!(got == served, reads(served, &on, min), "only a colour that falls short moves");
            }
            let plain = chrome_kit(&normal, &paint, roles, drawn, behinds, 1.0);
            let chrome = chrome_kit(&increased, &paint, roles, drawn, behinds, 1.0);
            assert!(reads(chrome.role_color(TextRole::Code), &kit_surfaces(&chrome, behind), 7.0), "code and diffs in the chrome kit hold 7:1");
            assert_eq!((plain.c.text_base, plain.c.text_weak), (paint.ink, paint.ink2));
            assert!(reads(chrome.c.text_weak, &kit_surfaces(&chrome, behind), 7.0));
        }
    }
}

#[test]
fn served_text_that_falls_short_is_lifted_to_body_contrast() {
    for dark in [true, false] {
        let mut paint = if dark { Paint::dark() } else { Paint::light() };
        paint.ink2 = dim_text(dark);
        let mut roles = Roles::of(&Kit::neutral(dark));
        roles.meta = dim_text(dark);
        let behind = paint.side;
        for (env, min) in [(KitEnv::new(dark), 4.5), (KitEnv::new(dark).increased_contrast(true), 7.0)] {
            let main = main_kit(&env, &paint, roles, false, [behind; 3], 1.0);
            let on = kit_surfaces(&main, behind);
            assert!(!reads(paint.ink2, &on, min), "the served colour starts below {min}:1");
            assert!(reads(main.c.text_muted, &on, min), "muted text is lifted to {min}:1");
            assert!(reads(main.role_color(TextRole::Meta), &on, min), "timestamps are lifted to {min}:1");
            assert_eq!(main.role_color(TextRole::Link) == roles.link, reads(roles.link, &on, min), "only a role that falls short moves");
            let chrome = chrome_kit(&env, &paint, roles, true, [behind; 3], 1.0);
            assert!(reads(chrome.c.text_weak, &kit_surfaces(&chrome, behind), min));
        }
    }
}

#[test]
fn text_on_the_apps_own_cards_and_glass_is_held_to_body_contrast() {
    for dark in [true, false] {
        for (increased, min) in [(false, 4.5), (true, 7.0)] {
            let mut paint = if dark { Paint::dark() } else { Paint::light() };
            paint.ink2 = dim_text(dark);
            paint.fail = dim_text(dark);
            paint.you = if dark { rune::oklch(0.38, 0.12, 70.0) } else { rune::oklch(0.8, 0.1, 70.0) };
            let text = paint.ink;
            let mut roles = Roles::of(&Kit::neutral(dark));
            roles.meta = dim_text(dark);
            let floor = paint.side;
            hold_paint(&mut paint, &mut roles, &[floor], min, increased);
            let on = legible::surfaces(&paint, &[floor]);
            assert!(reads(paint.ink2, &on, min) && reads(paint.fail, &on, min) && reads(paint.you, &on, min) && reads(roles.meta, &on, min), "served text reads at {min}:1 on the ground, cards and menus");
            assert!(reads(paint.ink3, &on, legible::faint_floor(increased)));
            assert_eq!(paint.ink, text, "body text that reads is unchanged");
        }
    }
}

#[test]
fn glass_shows_the_wallpaper_through_every_pane_but_keeps_cards_solid() {
    let dark = Paint::dark();
    let paint = Paint { side: dark.side.alpha(0.5), pane: rune::Color { r: 1.0, g: 1.0, b: 1.0, a: 0.025 }, ..dark };
    let roles = Roles::of(&Kit::neutral(true));
    let behind = rune::oklch(0.2, 0.02, 250.0);
    let main = main_kit(&KitEnv::new(true), &paint, roles, true, [behind; 3], 1.0);
    assert_eq!(main.c.bg_deep, paint.side, "the sidebar shows the wallpaper through");
    assert_eq!((main.c.bg_base, main.c.page), (paint.pane, paint.pane), "the main pane and panel show the wallpaper through");
    assert_eq!(main.c.surface_raised, paint.raised, "cards stay solid");
    assert_eq!((main.c.text_base, main.c.text_muted), (paint.ink, paint.ink2), "a dark wash over the wallpaper is not read as a light surface");
}

#[test]
fn quiet_text_and_your_move_read_on_the_ground_and_the_side() {
    for paint in [Paint::dark(), Paint::light()] {
        for (name, ink) in [("ink", paint.ink), ("ink2", paint.ink2), ("ink3", paint.ink3), ("you", paint.you), ("fail", paint.fail)] {
            for (under, surface) in [("ground", paint.ground), ("side", paint.side)] {
                let ratio = contrast(ink, surface);
                assert!(ratio >= 4.5, "{name} on {under} is {ratio}:1 (dark: {})", paint.dark);
            }
        }
        let on_fill = contrast(agenthail_ui::theme::on_you(), paint.you_fill);
        assert!(on_fill >= 4.5, "text on the decision button is {on_fill}:1 (dark: {})", paint.dark);
    }
}

#[test]
fn a_picked_working_and_done_colour_reach_the_marks_and_the_diffs() {
    let view: View = serde_json::from_str(r##"{"colors":{"working":{"dark":"#3366ff","light":"#2244cc"},"done":{"dark":"#22aa55","light":"#117733"}},"chosen":{"color.working":"#3366ff/#2244cc","color.done":"#22aa55/#117733"}}"##).unwrap();
    let look = Look::from_view(&view);
    let (paint, roles, _) = served(&look, true, [0.2, 0.4, 0.9]);
    assert_eq!(paint.working, rgb(look.role("working", true).unwrap()), "the working mark takes the picked colour");
    assert_eq!((paint.pass, roles.added), (rgb(look.role("done", true).unwrap()), paint.pass), "done states and added lines take the picked done colour");
    let (plain, _, _) = served(&Look::from_view(&View::default()), true, [0.2, 0.4, 0.9]);
    assert_eq!(plain.working, plain.accent, "unpicked, the working mark is the accent");
}

#[test]
fn on_and_off_controls_read_with_the_default_and_a_picked_accent() {
    let violet = viewed(serde_json::json!({"colors": {"accent": {"dark": "#a371f7", "light": "#a371f7"}}, "chosen": {"theme.accent": "#a371f7"}}));
    let white_violet = shown(&violet, true).0;
    assert_eq!(theme::mark_on(white_violet.accent), Color::WHITE, "white holds on #a371f7 in dark: {}", contrast(Color::WHITE, white_violet.accent));
    let paints = [Look::default(), violet].iter().flat_map(|look| [true, false].map(|dark| shown(look, dark).0)).collect::<Vec<_>>();
    for paint in paints {
        let roles = Roles::of(&Kit::neutral(paint.dark));
        let env = KitEnv::new(paint.dark);
        let behinds = [paint.side; 3];
        for (name, k) in [("main", main_kit(&env, &paint, roles, false, behinds, 1.0)), ("chrome", chrome_kit(&env, &paint, roles, false, behinds, 1.0))] {
            assert_eq!(k.c.bg_accent, paint.accent, "an on control fills with the accent in the {name} kit (dark: {})", paint.dark);
            let (on, off) = (over(k.c.bg_accent, paint.ground), over(k.c.layer_04, paint.ground));
            let tracks = contrast(on, off);
            assert!(tracks >= 3.0, "a filled track against an off one is {tracks}:1 in the {name} kit (dark: {}, accent {:?})", paint.dark, paint.accent);
            let knob = contrast(k.c.knob_on, on);
            assert!(knob >= 3.0, "the knob on an on track is {knob}:1 in the {name} kit (dark: {})", paint.dark);
            let white_holds = contrast(Color::WHITE, on) >= 3.0;
            assert_eq!(k.c.knob_on == Color::WHITE, white_holds, "the knob is white whenever white holds 3:1 on the accent, black only when it does not ({name}, dark: {})", paint.dark);
            let look = k.metrics.switch_look.expect("the app sets its own switch look");
            assert!(!look.knob_depth && !look.sheen, "knob and track are flat fills, no gradient ({name})");
            if paint.dark {
                assert_eq!(k.c.knob, paint.ink, "in dark the slider handle and off knob are ink, not a disabled-looking grey");
            }
            let off_knob = contrast(k.c.knob, off);
            assert!(off_knob >= 3.0, "the knob on an off track is {off_knob}:1 in the {name} kit (dark: {})", paint.dark);
            let ring = k.metrics.radio_look.and_then(|r| r.unchecked_border).expect("an off radio has its own ring");
            for (under, surface) in [("ground", paint.ground), ("raised", paint.raised)] {
                let off = contrast(over(ring, surface), surface);
                assert!(off >= 3.0, "an off radio's ring on {under} is {off}:1 in the {name} kit (dark: {})", paint.dark);
            }
        }
    }
}

#[test]
fn a_translucent_surface_is_measured_as_the_window_blends_it() {
    let half = over(Color::WHITE.alpha(0.5), Color::BLACK);
    assert!((half.r - 0.214).abs() < 0.002 && half.a == 1.0, "half white over black is sRGB 0.5, not linear 0.5: {half:?}");
    let pane = Color { r: 0.02, g: 0.03, b: 0.05, a: 1.0 };
    let kept = over(pane, Color::WHITE);
    let moved = [kept.r - pane.r, kept.g - pane.g, kept.b - pane.b, kept.a - pane.a].map(f32::abs).into_iter().fold(0.0, f32::max);
    assert!(moved < 1e-5, "an opaque surface is itself: {kept:?} moved {moved}");
}

#[test]
fn kits_are_rebuilt_when_any_colour_they_draw_with_moves() {
    let paint = Paint::dark();
    let roles = Roles::of(&Kit::neutral(true));
    let behind = paint.side;
    let key = kit_key(&paint, &roles, true, [behind; 3], 1.0);
    assert_eq!(key, kit_key(&paint, &roles, true, [behind; 3], 1.0));
    let nudged = |c: Color| c.mix(Color { r: 0.2, g: 0.2, b: 0.2, a: c.a }, 0.3);
    for moved in [
        Paint { you: nudged(paint.you), ..paint },
        Paint { ink: nudged(paint.ink), ..paint },
        Paint { side: paint.side.alpha(0.5), ..paint },
        Paint { edge: Color::WHITE.alpha(0.2), ..paint },
        Paint { ground: nudged(paint.ground), ..paint },
        Paint { accent: nudged(paint.accent), ..paint },
        Paint { working: nudged(paint.working), ..paint },
    ] {
        assert_ne!(kit_key(&moved, &roles, true, [behind; 3], 1.0), key, "a lifted colour, text or surface reaches the kit");
    }
    assert_ne!(kit_key(&paint, &roles, true, [behind, behind, nudged(behind)], 1.0), key, "what shows through the glass reaches the kit");
    let link = Roles { link: nudged(roles.link), ..roles };
    assert_ne!(kit_key(&paint, &link, true, [behind; 3], 1.0), key);
}

#[test]
fn text_over_a_light_floor_and_dark_glass_stays_clear_of_everything_between() {
    let light = Color { r: 0.9, g: 0.9, b: 0.9, a: 1.0 };
    let dark = Color { r: 0.01, g: 0.01, b: 0.012, a: 1.0 };
    let grey = Color { r: 0.2, g: 0.2, b: 0.2, a: 1.0 };
    for surfaces in [[light, dark], [dark, light]] {
        let held = legible::held(grey, &surfaces, 4.5);
        assert!(as_well_as_any(held, &surfaces, 4.5), "{held:?} sits lighter or darker than every part of {surfaces:?}, as far from them as any colour can");
    }
    let half = Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 };
    let pale = [Color::WHITE, half];
    let held = legible::held(grey, &pale, 4.5);
    assert!(legible::fits(held, &pale, 4.5), "{held:?} reads on white and mid grey");
    assert!(contrast(held, half) < 4.5 * 1.02, "text darkens only as far as it must: {}:1 on the darker surface", contrast(held, half));
    let mid = Color { r: 0.18, g: 0.18, b: 0.18, a: 1.0 };
    assert!(!legible::fits(mid, &[Color::WHITE, Color::BLACK], 4.5), "a grey between the brightest and darkest parts can vanish over the middle of the wallpaper");
}

#[test]
fn text_no_colour_can_hold_to_the_floor_on_every_surface_gets_the_most_contrast_it_can() {
    let grey = Color { r: 0.2, g: 0.2, b: 0.2, a: 1.0 };
    let wide = [Color { r: 0.1, g: 0.1, b: 0.1, a: 1.0 }, Color { r: 0.4, g: 0.4, b: 0.4, a: 1.0 }];
    let held = legible::held(grey, &wide, 4.5);
    assert_eq!(held, Color::BLACK, "black reaches 3:1 on the darker part, white only 2.3:1 on the brighter");
    assert!(!reads(held, &wide, 4.5) && as_well_as_any(held, &wide, 4.5), "short of 4.5:1, but no colour does better without sitting between the two");
    assert_eq!(legible::held(grey, &[Color::WHITE, Color::BLACK], 4.5), Color::BLACK);
}

#[test]
fn kit_text_over_glass_on_a_light_and_a_dark_part_of_the_wallpaper_reads_on_both() {
    let paint = Paint { side: Paint::dark().side.alpha(0.3), ..Paint::dark() };
    let roles = Roles::of(&Kit::neutral(true));
    let behinds = [Color { r: 0.85, g: 0.85, b: 0.85, a: 1.0 }, Color { r: 0.004, g: 0.004, b: 0.005, a: 1.0 }, Color { r: 0.85, g: 0.85, b: 0.85, a: 1.0 }];
    for (env, min) in [(KitEnv::new(true), 4.5), (KitEnv::new(true).increased_contrast(true), 7.0)] {
        for k in [main_kit(&env, &paint, roles, true, behinds, 1.0), chrome_kit(&env, &paint, roles, true, behinds, 1.0)] {
            let on: Vec<Color> = behinds.iter().flat_map(|&b| kit_surfaces(&k, b)).collect();
            for got in [k.c.text_base, k.c.text_muted, k.c.text_weak] {
                assert!(as_well_as_any(got, &on, min), "{got:?} reads on every part of the glass as well as any colour can");
            }
            for role in TextRole::ALL {
                assert!(as_well_as_any(k.role_color(role), &on, min), "{role:?} reads on every part of the glass as well as any colour can");
            }
        }
    }
}

#[test]
fn glass_is_measured_over_the_wallpapers_brightest_and_darkest_parts() {
    let mut s = State::default();
    let stops = vec![([0.95, 0.95, 0.95], 0.0), ([0.4, 0.2, 0.2], 0.5), ([0.02, 0.02, 0.03], 1.0)];
    s.look.background = Wallpaper::Linear { angle: 90.0, stops: stops.clone() };
    assert_eq!(worst_of(&mut s, true, true), Some(stops[0].0));
    assert_eq!(worst_of(&mut s, true, false), Some(stops[2].0));
}

#[test]
fn bare_ground_beside_a_contained_or_see_through_picture_counts_as_backdrop() {
    let white = |see_through: bool| fl::Decoded { original: (400, 900), shown: (1, 1, vec![255; 4]), brightest: (1, 1, vec![255; 4]), darkest: (1, 1, vec![255; 4]), see_through };
    let ground = ground_rgb(true);
    let mut s = State { area: (1440.0, 900.0), scale: 1.0, screen: 2880, ..State::default() };
    s.look.background = Wallpaper::Image("art/tall.png".into());
    assert_eq!(samples(&mut s, true, ground)[2], ground, "ground shows until the picture arrives");
    s.pictures.insert("art/tall.png".into(), Ok(picture(white(false))));
    for (fit, bare) in [(Fit::Contain, true), (Fit::Center, true), (Fit::Cover, false), (Fit::Tile, false)] {
        s.look.fit = fit;
        let [bright, dim, under] = samples(&mut s, true, ground);
        assert_eq!((bright, dim), ([1.0; 3], [1.0; 3]), "{fit:?}");
        assert_eq!(under, if bare { ground } else { [1.0; 3] }, "{fit:?}: the ground beside the picture is a backdrop only where it shows");
    }
    s.pictures.insert("art/tall.png".into(), Ok(picture(white(true))));
    for fit in [Fit::Cover, Fit::Tile] {
        s.look.fit = fit;
        assert_eq!(samples(&mut s, true, ground)[2], ground, "{fit:?}: ground shows through clear pixels");
    }
}

#[test]
fn a_blurred_clear_patch_is_measured_as_the_ground_showing_through() {
    let clear = [0u8, 0, 0, 0];
    let white = [255u8, 255, 255, 255];
    let sample: Vec<u8> = [white, clear, clear, clear].concat();
    let mut p = picture(fl::Decoded { original: (2, 2), shown: (1, 1, vec![255; 4]), brightest: (2, 2, sample.clone()), darkest: (2, 2, sample), see_through: true });
    let ground = [0.5, 0.5, 0.5];
    let seen = p.worst(true, 2.0, (2.0, 2.0), ground);
    let expected = (1.0 + 3.0 * quant(0.5) as f32 / 255.0) / 4.0;
    assert!((seen[0] - expected).abs() < 1e-3, "white beside clear cells over mid grey averages with the grey: {seen:?} vs {expected}");
}

#[test]
fn faint_pixels_in_a_blurred_patch_are_measured_mostly_as_the_ground() {
    let faint = [0u8, 0, 0, 10];
    let white = [255u8, 255, 255, 255];
    let sample: Vec<u8> = [white, faint, faint, faint].concat();
    let mut p = picture(fl::Decoded { original: (2, 2), shown: (1, 1, vec![255; 4]), brightest: (2, 2, sample.clone()), darkest: (2, 2, sample), see_through: true });
    let seen = p.worst(true, 2.0, (2.0, 2.0), [0.5, 0.5, 0.5]);
    let grey = quant(0.5) as f32 * (1.0 - 10.0 / 255.0);
    let expected = (255.0 + 3.0 * grey.round()) / 4.0 / 255.0;
    assert!((seen[0] - expected).abs() < 2e-3, "a nearly clear black shows the grey under it: {seen:?} vs {expected}");
}

#[test]
fn a_fixture_run_never_reads_the_daemons_appearance() {
    if std::env::var_os("AGENTHAIL_LOOK_CHILD").is_some() {
        generation();
        if std::env::var_os("AGENTHAIL_FIXTURES").is_some() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        } else {
            assert!(FOLLOWERS.load(Ordering::SeqCst) > 0, "a live run follows the daemon's appearance");
            let stop = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("stop");
            let started = std::time::Instant::now();
            while !stop.exists() && started.elapsed() < std::time::Duration::from_secs(10) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        generation();
        if std::env::var_os("AGENTHAIL_FIXTURES").is_some() {
            assert_eq!(FOLLOWERS.load(Ordering::SeqCst), 0, "a fixture run starts nothing that reads the daemon's appearance");
            assert_eq!(text_scale(), Some(1.0), "a fixture run starts from the default appearance");
        }
        return;
    }
    let reached = |fixture: bool| {
        let api = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        api.set_nonblocking(true).unwrap();
        let home = std::env::temp_dir().join(format!("agenthail-look-{}-{fixture}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let mut run = std::process::Command::new(std::env::current_exe().unwrap());
        run.args(["look::tests::a_fixture_run_never_reads_the_daemons_appearance", "--exact", "--test-threads=1"])
            .env("AGENTHAIL_LOOK_CHILD", "1")
            .env("HOME", &home)
            .env("CFFIXED_USER_HOME", &home)
            .env("AGENTHAIL_API_URL", format!("http://{}", api.local_addr().unwrap()))
            .env("AGENTHAIL_API_TOKEN", "t")
            .env_remove("AGENTHAIL_FIXTURES");
        if fixture {
            run.env("AGENTHAIL_FIXTURES", &home);
        }
        let child = run.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let started = std::time::Instant::now();
        let mut reached = false;
        while !fixture && !reached && started.elapsed() < std::time::Duration::from_secs(10) {
            reached = api.accept().is_ok();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::write(home.join("stop"), "").unwrap();
        let out = child.wait_with_output().unwrap();
        let _ = std::fs::remove_dir_all(&home);
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        reached || api.accept().is_ok()
    };
    assert!(reached(false), "a live run reads the daemon's appearance");
    assert!(!reached(true), "a fixture run leaves the daemon alone");
}

#[test]
fn only_light_kits_are_warmed() {
    for dark in [true, false] {
        let paint = if dark { Paint::dark() } else { Paint::light() };
        let roles = Roles::of(&Kit::neutral(dark));
        let behinds = [paint.side; 3];
        let main = main_kit(&KitEnv::new(dark), &paint, roles, true, behinds, 1.0);
        let chrome = chrome_kit(&KitEnv::new(dark), &paint, roles, true, behinds, 1.0);
        let raw = rune_theme_opencode::kit(dark);
        assert_eq!(main.c.layer_02 == Kit::neutral(dark).c.layer_02, dark, "the main kit's own layers (dark: {dark})");
        assert_eq!(chrome.c.layer_03 == raw.c.layer_03, dark, "the chrome kit's own layers (dark: {dark})");
    }
}

#[test]
fn served_light_colours_read_at_least_as_clearly_on_the_warm_paper() {
    let hex = |h: u32| [((h >> 16) & 255) as f32 / 255.0, ((h >> 8) & 255) as f32 / 255.0, (h & 255) as f32 / 255.0];
    let served_roles = [("body", 0x1d1d1f), ("muted", 0x55565c), ("faint", 0x636369), ("meta", 0x636369), ("working", 0x2459b8), ("needs-you", 0x8a5300), ("error", 0xb3241a), ("done", 0x157146)];
    let mut look = Look { accent: Some((hex(0x7aa7ff), hex(0x2459b8))), ..Look::default() };
    for (name, light) in served_roles {
        look.roles.insert(name.into(), ([0.9; 3], hex(light)));
    }
    let (paint, roles, _) = served(&look, false, [0.0, 0.48, 1.0]);
    let plain = Paint::plain_light();
    let was = |name: &str| rgb(look.role(name, false).unwrap());
    let pairs = [
        (paint.ink, was("body")),
        (paint.ink2, was("muted")),
        (paint.ink3, was("faint")),
        (paint.you, was("needs-you")),
        (paint.fail, was("error")),
        (roles.done, was("done")),
        (roles.meta, was("meta")),
        (roles.working, was("working")),
    ];
    for (i, (now, before)) in pairs.into_iter().enumerate() {
        for (under, under_now) in [(plain.ground, paint.ground), (plain.side, paint.side), (plain.raised, paint.raised)] {
            let (a, b) = (contrast(before, under), contrast(now, under_now));
            assert!(b >= a * 0.999, "served colour {i}: {b} on the warm paper < {a} before");
        }
    }
    assert_eq!(served(&look, true, [0.0, 0.48, 1.0]).0.ink, rgb([0.9; 3]), "dark serves its colours as they are");
}

fn light_kits() -> (Paint, Kit, Kit) {
    let paint = Paint::light();
    let roles = Roles::of(&Kit::neutral(false));
    let behinds = [paint.side; 3];
    (paint, main_kit(&KitEnv::new(false), &paint, roles, true, behinds, 1.0), chrome_kit(&KitEnv::new(false), &paint, roles, true, behinds, 1.0))
}

#[test]
fn cards_in_the_light_pane_sit_between_the_pane_and_the_sidebar() {
    let (paint, main, chrome) = light_kits();
    let (pane, sidebar) = (main.c.bg_base, chrome.c.bg_deep);
    assert!(pane.luminance() > sidebar.luminance() + 0.05, "the pane stands clear of the sidebar: {pane:?} {sidebar:?}");
    for (name, fill) in [("card", over(main.c.surface_base, pane)), ("chrome card", over(chrome.c.surface_base, pane)), ("content card", paint.raised)] {
        assert!(fill.luminance() <= pane.luminance() + 1e-4 && fill.luminance() >= sidebar.luminance(), "{name} {fill:?} sits between {pane:?} and {sidebar:?}");
    }
    assert!((paint.side.luminance() - sidebar.luminance()).abs() < 0.005, "the right panel takes the sidebar tone");
}

const SYSTEM_BLUE: Rgb = [0.0, 0.48, 1.0];

fn viewed(json: serde_json::Value) -> Look {
    Look::from_view(&serde_json::from_value(json).unwrap())
}

fn shown(look: &Look, dark: bool) -> (Paint, Roles) {
    let (mut paint, mut roles, _) = served(look, dark, SYSTEM_BLUE);
    let floor = paint.side;
    hold_paint(&mut paint, &mut roles, &[floor], look.target, false);
    (paint, roles)
}

fn purple() -> Look {
    viewed(serde_json::json!({"colors": {"accent": {"dark": "#b48cff", "light": "#6a3fd0"}}, "chosen": {"theme.accent": "#b48cff/#6a3fd0"}}))
}

fn chromatic(c: Color) -> bool {
    let (hi, lo) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
    hi - lo > 0.15
}

#[test]
fn a_picked_accent_colours_working_links_send_and_controls_in_both_themes() {
    for dark in [true, false] {
        let (plain, _) = shown(&Look::default(), dark);
        let (paint, roles) = shown(&purple(), dark);
        assert_ne!(paint.accent, plain.accent, "the picked accent replaces the system one");
        assert!(paint.accent.b > paint.accent.g && paint.accent.r > paint.accent.g, "the accent is the picked purple: {:?}", paint.accent);
        assert_eq!(paint.working, paint.accent, "working marks take the accent");
        assert_eq!(roles.link, paint.accent, "links take the accent");
        let kit = main_kit(&KitEnv::new(dark), &paint, roles, false, [paint.side; 3], 1.0);
        assert_eq!((kit.c.bg_accent, kit.c.border_focus, kit.c.icon_accent), (paint.accent, paint.accent, paint.accent), "switches, checked radios, sliders and focus rings take the accent");
        assert_eq!(kit.role_color(TextRole::Link), paint.accent);
    }
}

#[test]
fn working_is_the_accent_by_default_and_a_picked_working_colour_wins() {
    for dark in [true, false] {
        let (paint, _) = shown(&Look::default(), dark);
        assert_eq!(paint.working, paint.accent, "working follows the accent");
        assert!(chromatic(paint.working), "working is not grey: {:?}", paint.working);
        let served_blue = viewed(serde_json::json!({"colors": {"accent": {"systemAccent": true}, "working": {"dark": "#4f8ff7", "light": "#2459b8"}}}));
        assert_eq!(shown(&served_blue, dark).0.working, paint.working, "the daemon's built-in working colour does not replace the accent");
        let picked = viewed(serde_json::json!({"colors": {"working": {"dark": "#e05a2a", "light": "#b23c10"}}, "chosen": {"color.working": "#e05a2a/#b23c10"}}));
        let (orange, _) = shown(&picked, dark);
        assert!(orange.working.r > orange.working.b && orange.working != orange.accent, "a picked working colour wins: {:?}", orange.working);
    }
}

#[test]
fn roles_set_to_the_accent_follow_it_whether_it_is_picked_or_the_systems() {
    for dark in [true, false] {
        let system = viewed(serde_json::json!({"colors": {"accent": {"systemAccent": true}, "link": {"systemAccent": true}, "muted": {"systemAccent": true}}, "chosen": {"color.link": "accent", "color.muted": "accent"}}));
        let (paint, roles) = shown(&system, dark);
        assert!(chromatic(paint.accent), "the system accent is used: {:?}", paint.accent);
        assert_eq!(roles.link, paint.accent, "color.link = accent follows the system accent");
        assert_eq!(paint.ink2, paint.accent, "any role set to accent follows the system accent");
        let picked = viewed(serde_json::json!({"colors": {"accent": {"dark": "#b48cff", "light": "#6a3fd0"}, "link": {"dark": "#b48cff", "light": "#6a3fd0"}}, "chosen": {"color.link": "accent", "theme.accent": "#b48cff/#6a3fd0"}}));
        let (paint, roles) = shown(&picked, dark);
        assert_eq!(roles.link, paint.accent, "color.link = accent follows a picked accent");
        assert_eq!(paint.accent, shown(&purple(), dark).0.accent);
    }
}

#[test]
fn a_very_dark_or_very_light_accent_still_reads_and_its_knob_stands_out() {
    let accents = [("#14143c", "#14143c"), ("#f4f0ff", "#f4f0ff")];
    for (d, l) in accents {
        let look = viewed(serde_json::json!({"colors": {"accent": {"dark": d, "light": l}}, "chosen": {"theme.accent": format!("{d}/{l}")}}));
        for dark in [true, false] {
            for (increased, min) in [(false, 4.5), (true, 7.0)] {
                let (mut paint, mut roles, _) = served(&look, dark, SYSTEM_BLUE);
                let floor = paint.side;
                hold_paint(&mut paint, &mut roles, &[floor], min, increased);
                let on = legible::surfaces(&paint, &[floor]);
                assert!(reads(paint.accent, &on, min), "{d} in {} reads at {min}:1 as link text", if dark { "dark" } else { "light" });
                assert!(reads(paint.working, &on, legible::faint_floor(increased)), "working marks stay visible");
                assert!(contrast(paint.on_accent, paint.accent) >= 3.0, "a switch knob or send arrow stands out from the accent: {}", contrast(paint.on_accent, paint.accent));
                let kit = main_kit(&KitEnv::new(dark), &paint, roles, false, [floor; 3], 1.0);
                assert!(contrast(kit.c.knob_on, kit.c.bg_accent) >= 3.0, "the switch knob holds 3:1 on its track");
            }
        }
    }
}

#[test]
fn web_views_take_the_accent_and_text_that_reads_on_it() {
    for accent in [("#1c1452", "#1c1452"), ("#e9e2ff", "#e9e2ff")] {
        let look = viewed(serde_json::json!({"colors": {"accent": {"dark": accent.0, "light": accent.1}}, "chosen": {"theme.accent": format!("{}/{}", accent.0, accent.1)}}));
        for dark in [true, false] {
            let (paint, _) = shown(&look, dark);
            agenthail_ui::theme::set(paint);
            let css = crate::views::style();
            assert!(css.contains(&format!("--ah-accent:{};", paint.accent.hex())), "pages get the accent");
            assert!(css.contains(&format!("--ah-on-accent:{};", paint.on_accent.hex())), "and the colour that reads on it");
            assert!(css.contains("--primary:var(--ah-accent);") && css.contains("--ring:var(--ah-accent);") && css.contains("--primary-foreground:var(--ah-on-accent);"));
            assert!(contrast(paint.on_accent, paint.accent) >= 4.5, "button text on the accent reads");
        }
    }
    agenthail_ui::theme::set(Paint::dark());
}

#[test]
fn a_new_blur_or_decision_fill_alone_gives_menus_a_new_kit() {
    let glass = Paint { float: Paint::dark().float.alpha(0.5), blur: 10.0, ..Paint::dark() };
    let roles = Roles::of(&Kit::neutral(true));
    let behind = [rune::oklch(0.2, 0.02, 250.0); 3];
    let key = |p: &Paint| kit_key(p, &roles, true, behind, 1.0);
    let sharper = Paint { blur: 20.0, ..glass };
    assert_ne!(key(&glass), key(&sharper), "with the same colours, a new glass.blur builds a new kit");
    let sigma = |p: &Paint| main_kit(&KitEnv::new(true), p, roles, true, behind, 1.0).metrics.popup_backdrop.map(|b| b.sigma);
    assert_eq!((sigma(&glass), sigma(&sharper)), (Some(10.0), Some(20.0)), "and that kit's menus blur by the new amount");
    let filled = Paint { you_fill: rune::oklch(0.6, 0.15, 30.0), ..glass };
    assert_ne!(key(&glass), key(&filled), "a new decision button fill builds a new kit");
}

#[test]
fn another_computers_appearance_replaces_the_last_ones() {
    let (tx, rx) = agenthail_ui::wake::channel();
    let old = ticket();
    STATE.with_borrow_mut(|s| {
        s.rx = Some(rx);
        s.tx = Some(tx.clone());
        s.view = Some(View::default());
    });
    let shown = || fl::Decoded { original: (1, 1), shown: (1, 1, vec![255; 4]), brightest: (1, 1, vec![255; 4]), darkest: (1, 1, vec![255; 4]), see_through: false };
    STATE.with_borrow_mut(|s| s.pictures.insert("/same.png".into(), Ok(picture(shown()))));
    let before = FOLLOWING.load(Ordering::Acquire);
    moved();
    assert!(FOLLOWING.load(Ordering::Acquire) > before && tx.send(Got::Problem(None)).is_err(), "nothing listens to the last computer");
    assert!(view().is_none() && text_scale().is_some(), "its settings can't be edited, and the screen keeps its look until the next one answers");
    let (tx, rx) = agenthail_ui::wake::channel();
    STATE.with_borrow_mut(|s| s.rx = Some(rx));
    tx.send(Got::View(old, Box::default())).unwrap();
    STATE.with_borrow_mut(pump);
    assert!(view().is_none(), "a late answer from the last computer is dropped");
    assert!(STATE.with_borrow(|s| s.pictures.len()) == 1, "the background stays up until the next computer answers");
    let same = View { values: serde_json::Map::from_iter([("background".to_string(), "image:/same.png".into())]), ..View::default() };
    tx.send(Got::View(ticket(), Box::new(same))).unwrap();
    STATE.with_borrow_mut(pump);
    assert!(view().is_some());
    let held = || STATE.with_borrow(|s| s.pictures.get("/same.png").map(|p| p.is_ok()));
    assert_eq!(held(), None, "the last computer's picture isn't used for the same path here");
    let side = STATE.with_borrow(|s| s.screen);
    tx.send(Got::Image("/same.png".into(), side, Err("gone".into()))).unwrap();
    STATE.with_borrow_mut(pump);
    assert_eq!((held(), problem().is_some()), (Some(false), true), "a picture that can't be read says so");
    tx.send(Got::Image("/same.png".into(), side, Ok(shown()))).unwrap();
    STATE.with_borrow_mut(pump);
    assert_eq!(held(), Some(true));
}
