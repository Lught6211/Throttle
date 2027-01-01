//! Switches modes by program. Only decides, the window does the switching.

use crate::profiles::Kind;
use crate::store::Switch;
use std::collections::HashSet;

/// What to do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// This program just started, so use this mode.
    Use { mode: Kind, program: String },
    /// The program is closed. Back to the mode from before, or to nothing.
    Back(Option<Kind>),
}

#[derive(Debug, Default)]
pub struct Auto {
    /// The switch that is active, and the mode that was on before it.
    active: Option<(Switch, Option<Kind>)>,
}

impl Auto {
    /// `on` is the mode that is on right now. The first switch in the list wins.
    pub fn check(
        &mut self,
        switches: &[Switch],
        running: &HashSet<String>,
        on: Option<Kind>,
    ) -> Option<Action> {
        let want = switches.iter().find(|s| running.contains(&s.program.to_lowercase()));
        match (want, &self.active) {
            (Some(w), Some((a, _))) if w == a => None,
            (Some(w), old) => {
                // From one program to the next: remember the mode from before the first one.
                let before = old.as_ref().map_or(on, |o| o.1);
                self.active = Some((w.clone(), before));
                // Own values differ from the mode, even if that mode is on already.
                (on != Some(w.mode) || w.own.is_some())
                    .then(|| Action::Use { mode: w.mode, program: w.program.clone() })
            }
            (None, Some((a, before))) => {
                let (mode, before, own) = (a.mode, *before, a.own.is_some());
                self.active = None;
                // If you picked another mode yourself in the meantime, leave it.
                (on == Some(mode) && (before != on || own)).then_some(Action::Back(before))
            }
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Switch> {
        let s = |program: &str, mode| Switch { program: program.into(), mode, own: None };
        vec![s("Game.exe", Kind::Gaming), s("python.exe", Kind::Dev)]
    }

    fn running(names: &[&str]) -> HashSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn use_it(mode: Kind, program: &str) -> Option<Action> {
        Some(Action::Use { mode, program: program.into() })
    }

    #[test]
    fn a_game_starts_and_ends() {
        let mut a = Auto::default();
        assert_eq!(a.check(&list(), &running(&["code.exe"]), None), None);
        let game = running(&["code.exe", "game.exe"]);
        assert_eq!(a.check(&list(), &game, None), use_it(Kind::Gaming, "Game.exe"));
        assert_eq!(a.check(&list(), &game, Some(Kind::Gaming)), None, "only once");
        let done = a.check(&list(), &running(&[]), Some(Kind::Gaming));
        assert_eq!(done, Some(Action::Back(None)));
    }

    #[test]
    fn the_mode_from_before_comes_back() {
        let mut a = Auto::default();
        a.check(&list(), &running(&["python.exe"]), Some(Kind::Quiet));
        // The game is higher in the list, so it takes over.
        let both = running(&["python.exe", "game.exe"]);
        assert_eq!(a.check(&list(), &both, Some(Kind::Dev)), use_it(Kind::Gaming, "Game.exe"));
        let end = a.check(&list(), &running(&[]), Some(Kind::Gaming));
        assert_eq!(end, Some(Action::Back(Some(Kind::Quiet))));
    }

    #[test]
    fn your_own_choice_is_never_undone() {
        let mut a = Auto::default();
        a.check(&list(), &running(&["game.exe"]), None);
        assert_eq!(a.check(&list(), &running(&[]), Some(Kind::Quiet)), None);
    }

    #[test]
    fn own_values_come_and_go_with_the_game() {
        let mut a = Auto::default();
        let mut list = list();
        list[0].own = Some(crate::profiles::Profile::built_in(Kind::Quiet));
        let game = running(&["game.exe"]);
        let on = Some(Kind::Gaming);
        assert_eq!(
            a.check(&list, &game, on),
            use_it(Kind::Gaming, "Game.exe"),
            "same mode, other values"
        );
        assert_eq!(a.check(&list, &game, on), None);
        assert_eq!(a.check(&list, &running(&[]), on), Some(Action::Back(on)));
    }

    #[test]
    fn nothing_happens_if_the_mode_is_already_on() {
        let mut a = Auto::default();
        let game = running(&["game.exe"]);
        assert_eq!(a.check(&list(), &game, Some(Kind::Gaming)), None);
        assert_eq!(a.check(&list(), &running(&[]), Some(Kind::Gaming)), None);
    }
}
