use crate::shortcuts::Stored;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Main,
    Settings,
    Session(u64),
    Voice,
}

#[derive(Debug, Default)]
pub struct Return {
    focused: Vec<Window>,
    seen: bool,
    away: bool,
}

impl Return {
    pub fn focus(&mut self, window: Window, focused: bool) -> bool {
        self.focused.retain(|w| *w != window);
        if focused {
            self.focused.push(window);
        }
        self.seen |= focused;
        focused && std::mem::take(&mut self.away)
    }

    pub fn any_focused(&self) -> bool {
        !self.focused.is_empty()
    }

    pub fn closed(&mut self, window: Window) {
        self.focused.retain(|w| *w != window);
    }

    pub fn tick(&mut self) {
        if self.seen && self.focused.is_empty() {
            self.away = true;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Want,
    Choose,
    Regain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub shortcut: Option<Stored>,
    pub chose: bool,
    pub returned: bool,
}

pub fn latest(asks: impl IntoIterator<Item = (Ask, Option<Stored>)>) -> Option<Asked> {
    let asks: Vec<_> = asks.into_iter().collect();
    let (_, shortcut) = *asks.last()?;
    Some(Asked {
        shortcut,
        chose: asks.iter().any(|a| *a == (Ask::Choose, shortcut)),
        returned: asks.iter().any(|(ask, _)| *ask == Ask::Regain),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Taken(Option<String>),
    Denied,
    Unsupported,
    Invalid,
    Failed(String),
}

pub trait Registrar {
    type Id: Copy;
    fn register(&mut self, shortcut: Stored) -> Result<Self::Id, Refusal>;
    fn unregister(&mut self, id: Self::Id) -> Result<(), Refusal>;
}

#[derive(Debug)]
pub struct Hotkey<I> {
    held: Option<I>,
    tried: Option<Stored>,
    refused: Option<Refusal>,
}

impl<I> Default for Hotkey<I> {
    fn default() -> Self {
        Hotkey { held: None, tried: None, refused: None }
    }
}

impl<I: Copy> Hotkey<I> {
    pub fn ask<R: Registrar<Id = I>>(&mut self, registrar: &mut R, asked: Asked) -> bool {
        let again = match &self.refused {
            None => false,
            Some(Refusal::Taken(_)) => asked.returned,
            Some(_) => asked.chose,
        };
        if asked.shortcut == self.tried && !again {
            return false;
        }
        self.attempt(registrar, asked.shortcut);
        true
    }

    pub fn want<R: Registrar<Id = I>>(&mut self, registrar: &mut R, shortcut: Option<Stored>) -> bool {
        self.ask(registrar, Asked { shortcut, ..Asked::default() })
    }

    pub fn choose<R: Registrar<Id = I>>(&mut self, registrar: &mut R, shortcut: Option<Stored>) -> bool {
        self.ask(registrar, Asked { shortcut, chose: true, ..Asked::default() })
    }

    pub fn regain<R: Registrar<Id = I>>(&mut self, registrar: &mut R, shortcut: Option<Stored>) -> bool {
        self.ask(registrar, Asked { shortcut, returned: true, ..Asked::default() })
    }

    fn attempt<R: Registrar<Id = I>>(&mut self, registrar: &mut R, shortcut: Option<Stored>) {
        self.tried = shortcut;
        self.refused = None;
        if let Some(id) = self.held {
            if let Err(refusal) = registrar.unregister(id) {
                self.refused = Some(refusal);
                return;
            }
            self.held = None;
        }
        let Some(shortcut) = shortcut else { return };
        match registrar.register(shortcut) {
            Ok(id) => self.held = Some(id),
            Err(refusal) => self.refused = Some(refusal),
        }
    }

    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    pub fn refused(&self) -> Option<&Refusal> {
        self.refused.as_ref()
    }
}

pub fn note(refusal: &Refusal, keys: &str) -> String {
    match refusal {
        Refusal::Taken(Some(owner)) => format!("{keys} is already used by {owner}. Agenthail tries again when you change it or come back to Agenthail."),
        Refusal::Taken(None) => format!("{keys} is already used by another app. Agenthail tries again when you change it or come back to Agenthail."),
        Refusal::Denied => format!("{keys} wasn't allowed from other apps. Choose it again to ask once more."),
        Refusal::Unsupported => "This desktop doesn't offer shortcuts that work from other apps.".to_string(),
        Refusal::Invalid => format!("{keys} can't be used from other apps. Add ⌘, ⌃ or ⌥."),
        Refusal::Failed(why) => format!("{keys} couldn't be set up: {why}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        next: u32,
        live: Vec<(u32, Stored)>,
        taken: Vec<(Stored, Option<String>)>,
        refuse: Option<Refusal>,
        stuck: Option<String>,
        calls: usize,
    }

    impl Registrar for Fake {
        type Id = u32;

        fn register(&mut self, shortcut: Stored) -> Result<u32, Refusal> {
            self.calls += 1;
            if let Some(refusal) = self.refuse.clone() {
                return Err(refusal);
            }
            if let Some((_, owner)) = self.taken.iter().find(|(s, _)| *s == shortcut) {
                return Err(Refusal::Taken(owner.clone()));
            }
            self.next += 1;
            self.live.push((self.next, shortcut));
            Ok(self.next)
        }

        fn unregister(&mut self, id: u32) -> Result<(), Refusal> {
            if let Some(why) = self.stuck.clone() {
                return Err(Refusal::Failed(why));
            }
            self.live.retain(|(i, _)| *i != id);
            Ok(())
        }
    }

    fn s(spec: &str) -> Stored {
        Stored::parse(spec).unwrap()
    }

    #[test]
    fn moving_between_agenthails_own_windows_is_not_coming_back() {
        let mut r = Return::default();
        r.tick();
        assert!(!r.focus(Window::Main, true), "the first focus at launch isn't a return");
        r.tick();
        assert!(!r.focus(Window::Main, false));
        assert!(!r.focus(Window::Settings, true), "another of its windows took focus before anyone looked");
        r.tick();
        assert!(!r.focus(Window::Settings, false));
        r.tick();
        assert!(r.focus(Window::Main, true), "coming back from another app, however quickly");
        assert!(!r.focus(Window::Main, true), "once per return");
        r.focus(Window::Main, false);
        r.focus(Window::Settings, true);
        r.tick();
        assert!(!r.focus(Window::Main, true), "a slow switch between its own windows never left the app");
    }

    #[test]
    fn session_windows_count_as_agenthail() {
        let mut r = Return::default();
        r.focus(Window::Main, true);
        r.focus(Window::Main, false);
        assert!(!r.focus(Window::Session(1), true), "main to a session window stays in the app");
        r.tick();
        r.focus(Window::Session(1), false);
        assert!(!r.focus(Window::Session(2), true), "one session window to another");
        r.focus(Window::Session(2), false);
        r.tick();
        assert!(r.focus(Window::Session(2), true), "another app back to a session window is a return");
        r.focus(Window::Main, true);
        r.closed(Window::Session(2));
        r.focus(Window::Main, false);
        r.tick();
        assert!(r.focus(Window::Main, true), "a closed window that had focus doesn't hold the app");
    }

    #[test]
    fn any_agenthail_window_with_focus_counts() {
        let mut r = Return::default();
        assert!(!r.any_focused());
        r.focus(Window::Main, true);
        r.focus(Window::Main, false);
        r.focus(Window::Settings, true);
        assert!(r.any_focused(), "Settings");
        r.focus(Window::Settings, false);
        r.focus(Window::Voice, true);
        assert!(r.any_focused(), "the voice window");
        r.closed(Window::Voice);
        assert!(!r.any_focused());
    }

    #[test]
    fn asks_waiting_behind_a_slow_one_settle_on_the_newest_binding() {
        let (a, b) = (Some(s("alt+mod+k")), Some(s("ctrl+alt+space")));
        let asked = |shortcut, chose, returned| Some(Asked { shortcut, chose, returned });
        assert_eq!(latest([]), None);
        assert_eq!(latest([(Ask::Choose, b), (Ask::Want, None)]), asked(None, false, false));
        assert_eq!(latest([(Ask::Choose, b), (Ask::Want, a)]), asked(a, false, false), "a choice of another binding doesn't re-ask for this one");
        assert_eq!(latest([(Ask::Choose, a), (Ask::Want, a)]), asked(a, true, false));
        assert_eq!(latest([(Ask::Want, a), (Ask::Regain, a)]), asked(a, false, true));
        assert_eq!(latest([(Ask::Choose, b), (Ask::Choose, a), (Ask::Regain, a)]), asked(a, true, true));

        let mut fake = Fake::default();
        let mut hk = Hotkey::default();
        hk.choose(&mut fake, a);
        assert!(hk.ask(&mut fake, latest([(Ask::Choose, b), (Ask::Want, None)]).unwrap()));
        assert_eq!(fake.calls, 1, "the passed-over choice is never registered");
        assert!(fake.live.is_empty());
        assert!(!hk.held());

        let mut fake = Fake { taken: vec![(s("alt+mod+k"), None)], ..Fake::default() };
        let mut hk = Hotkey::default();
        hk.choose(&mut fake, a);
        assert!(!hk.ask(&mut fake, latest([(Ask::Choose, b), (Ask::Want, a)]).unwrap()), "a refused binding restored elsewhere isn't retried");
        assert_eq!(fake.calls, 1);
        fake.taken.clear();
        assert!(hk.ask(&mut fake, latest([(Ask::Choose, b), (Ask::Choose, a), (Ask::Regain, a)]).unwrap()), "a return waiting behind a choice still retries");
        assert!(hk.held());
    }

    #[test]
    fn an_unset_shortcut_registers_nothing() {
        let (mut fake, mut hk) = (Fake::default(), Hotkey::default());
        assert!(!hk.want(&mut fake, None));
        assert_eq!(fake.calls, 0);
        assert!(!hk.held());
        assert_eq!(hk.refused(), None);
    }

    #[test]
    fn a_rebinding_releases_the_old_shortcut_before_taking_the_new_one() {
        let (mut fake, mut hk) = (Fake::default(), Hotkey::default());
        assert!(hk.want(&mut fake, Some(s("alt+mod+k"))));
        assert_eq!(fake.live, vec![(1, s("alt+mod+k"))]);
        assert!(!hk.want(&mut fake, Some(s("alt+mod+k"))), "the same binding does nothing");
        assert_eq!(fake.calls, 1);
        assert!(hk.want(&mut fake, Some(s("ctrl+alt+space"))));
        assert_eq!(fake.live, vec![(2, s("ctrl+alt+space"))]);
        assert!(hk.want(&mut fake, None));
        assert!(fake.live.is_empty(), "clearing the binding releases it");
        assert!(!hk.held());
    }

    #[test]
    fn a_taken_shortcut_names_its_owner_and_retries_only_when_asked() {
        let mut fake = Fake { taken: vec![(s("alt+mod+k"), None)], ..Fake::default() };
        let mut hk = Hotkey::default();
        hk.want(&mut fake, Some(s("alt+mod+k")));
        assert_eq!(hk.refused(), Some(&Refusal::Taken(None)));
        assert!(!hk.want(&mut fake, Some(s("alt+mod+k"))), "no retry without a change");
        assert!(!hk.choose(&mut fake, Some(s("alt+mod+k"))), "choosing the taken shortcut again waits for a return");
        assert_eq!(fake.calls, 1);
        assert!(hk.regain(&mut fake, Some(s("alt+mod+k"))), "coming back retries a taken shortcut");
        assert_eq!(fake.calls, 2);
        fake.taken.clear();
        assert!(hk.regain(&mut fake, Some(s("alt+mod+k"))));
        assert!(hk.held());
        assert_eq!(hk.refused(), None);
        assert!(!hk.regain(&mut fake, Some(s("alt+mod+k"))), "a held shortcut isn't retried");
        assert!(!hk.choose(&mut fake, Some(s("alt+mod+k"))), "choosing the held shortcut again does nothing");
        assert_eq!(fake.calls, 3);

        let mut fake = Fake { taken: vec![(s("mod+space"), Some("Spotlight".into()))], ..Fake::default() };
        let mut hk = Hotkey::default();
        hk.want(&mut fake, Some(s("mod+space")));
        assert_eq!(note(hk.refused().unwrap(), "⌘Space"), "⌘Space is already used by Spotlight. Agenthail tries again when you change it or come back to Agenthail.");
        assert!(hk.want(&mut fake, Some(s("alt+mod+k"))), "a rebinding moves off the taken shortcut");
        assert!(hk.held());
    }

    #[test]
    fn a_shortcut_that_wont_let_go_stays_held_and_blocks_the_new_one() {
        let (mut fake, mut hk) = (Fake::default(), Hotkey::default());
        hk.want(&mut fake, Some(s("alt+mod+k")));
        fake.stuck = Some("native status -50".into());
        assert!(hk.choose(&mut fake, Some(s("ctrl+alt+space"))));
        assert_eq!(fake.calls, 1, "nothing new is registered while the old one is held");
        assert!(hk.held());
        assert_eq!(hk.refused(), Some(&Refusal::Failed("native status -50".into())));
        fake.stuck = None;
        assert!(hk.choose(&mut fake, Some(s("ctrl+alt+space"))), "choosing it again releases and retries");
        assert_eq!(fake.live, vec![(2, s("ctrl+alt+space"))]);
        assert_eq!(hk.refused(), None);
    }

    #[test]
    fn coming_back_to_a_binding_changed_elsewhere_tries_it_once() {
        let mut fake = Fake { taken: vec![(s("ctrl+alt+space"), None)], ..Fake::default() };
        let mut hk = Hotkey::default();
        hk.want(&mut fake, Some(s("alt+mod+k")));
        assert!(hk.regain(&mut fake, Some(s("ctrl+alt+space"))));
        assert_eq!(fake.calls, 2, "one attempt for the new binding, no second retry in the same return");
        assert!(fake.live.is_empty(), "the old shortcut was released");
        assert_eq!(hk.refused(), Some(&Refusal::Taken(None)));
    }

    #[test]
    fn a_refusal_other_than_taken_waits_for_a_choice() {
        for refusal in [Refusal::Unsupported, Refusal::Denied, Refusal::Invalid, Refusal::Failed("native status -1".into())] {
            let mut fake = Fake { refuse: Some(refusal.clone()), ..Fake::default() };
            let mut hk = Hotkey::default();
            hk.want(&mut fake, Some(s("alt+mod+k")));
            assert_eq!(hk.refused(), Some(&refusal));
            assert!(!hk.regain(&mut fake, Some(s("alt+mod+k"))));
            assert_eq!(fake.calls, 1);
            fake.refuse = None;
            assert!(hk.choose(&mut fake, Some(s("alt+mod+k"))), "choosing it again asks again");
            assert!(hk.held());
            assert!(!note(&refusal, "⌥⌘K").is_empty());
        }
        assert_eq!(note(&Refusal::Unsupported, "⌥⌘K"), "This desktop doesn't offer shortcuts that work from other apps.");
    }
}
