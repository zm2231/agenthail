use rune_kit::Kit;
use rune_kit::syntax::{Syntax, SyntaxTheme};

use super::{markdown, markdown_kit};

#[test]
fn code_blocks_follow_the_window_kits_increased_contrast() {
    for dark in [true, false] {
        let window = Kit::neutral(dark);
        let normal = markdown_kit(dark, &window);
        let increased = markdown_kit(dark, &window.increased_contrast());
        assert!(!normal.increased_contrast);
        assert!(increased.increased_contrast, "code blocks hold 7:1 when the system asks for more contrast");
        assert_ne!(SyntaxTheme::from_kit(&increased).color(Syntax::Comment), SyntaxTheme::from_kit(&normal).color(Syntax::Comment), "comments read more strongly");
        assert_eq!(increased.roles, window.increased_contrast().roles);
    }
}

#[test]
fn code_blocks_and_tables_sit_on_the_light_paper_and_dark_stays_as_it_was() {
    for dark in [true, false] {
        let raw = Kit::neutral(dark);
        let kit = markdown_kit(dark, &raw);
        for (got, was) in [(kit.c.layer_01, raw.c.layer_01), (kit.c.bg_base, raw.c.bg_base), (kit.c.border_base, raw.c.border_base)] {
            let want = if dark { was } else { crate::cream::cream(was) };
            assert_eq!(got, want, "dark: {dark}");
        }
    }
}

const LONG: &str = "https://claude.ai/oauth/authorize?code=true&client_id=00000000-1111-2222-3333-444444444444&response_type=code&redirect_uri=https%3A%2F%2Fconsole.anthropic.com%2Foauth%2Fcode%2Fcallback&scope=org%3Acreate_api_key+user%3Aprofile+user%3Ainference&code_challenge=Qm9vdHN0cmFwcGluZ0NoYWxsZW5nZVZhbHVl&code_challenge_method=S256&state=c3RhdGVWYWx1ZUZvclRlc3Rpbmc";

fn reply(body: &str) -> rune::Runtime<crate::App> {
    fn view(s: &crate::App, _: &mut rune::Cx<crate::App>) -> rune::El {
        rune::col().w(320.0).child(rune::col().key("reply").w_full().child(markdown(&s.status, &Kit::neutral(true))))
    }
    let app = crate::App { status: body.to_string(), ..crate::placeholder() };
    let mut rt = rune::Runtime::new(app, view, (320.0, 600.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    crate::OPENED_LINKS.with(|o| o.borrow_mut().clear());
    rt
}

fn click(rt: &mut rune::Runtime<crate::App>, x: f32, y: f32) -> Vec<String> {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    crate::OPENED_LINKS.with(|o| std::mem::take(&mut *o.borrow_mut()))
}

#[test]
fn clicking_a_short_link_in_a_reply_opens_it() {
    let mut rt = reply("See [the docs](https://example.org/docs) or https://example.org/raw for more.");
    for url in ["https://example.org/docs", "https://example.org/raw"] {
        let (x, y) = rt.find(url).expect("the link is drawn");
        assert_eq!(click(&mut rt, x, y), [url]);
    }
}

#[test]
fn clicking_any_line_of_a_link_that_wraps_opens_it() {
    let mut rt = reply(LONG);
    let (_, first) = rt.find(LONG).expect("the link is drawn");
    let ([left, top, _, height], _) = rt.presented("reply").expect("the reply is drawn");
    let line = (first - top) * 2.0;
    assert!(height > line * 2.5, "the link wraps over three lines or more: line {line}, height {height}");
    for y in [first, first + line, top + height - line / 2.0] {
        assert_eq!(click(&mut rt, left + 8.0, y), [LONG], "a click at y {y} opens the link");
    }
}
