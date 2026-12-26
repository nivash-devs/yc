//! Tells taps on one key from holding it, and from using it together with another key.

/// The longest a tap may take
pub const TAP: u64 = 350;
/// Hardly any tap takes this long, so the microphone can go on already
pub const PRESS: u64 = 130;
/// The longest from the end of the first tap to the start of the second
const BETWEEN: u64 = 400;

#[derive(Debug, PartialEq)]
pub enum Tap {
    Once,
    /// Comes after a `Once` for the first of the two
    Twice,
}

#[derive(Default)]
pub struct Taps {
    down: Option<u64>,
    last: Option<u64>,
}

impl Taps {
    /// The key went down or up, `at` milliseconds. Says so when that completes a tap.
    pub fn key(&mut self, is_down: bool, at: u64) -> Option<Tap> {
        if is_down {
            // Holding it sends this over and over
            self.down.get_or_insert(at);
            return None;
        }
        let down = self.down.take()?;
        if at - down > TAP {
            self.last = None;
            return None;
        }
        let twice = self.last.is_some_and(|last| down.saturating_sub(last) <= BETWEEN);
        self.last = (!twice).then_some(at);
        Some(if twice { Tap::Twice } else { Tap::Once })
    }

    pub fn is_down(&self) -> bool {
        self.down.is_some()
    }

    /// If it has been down for too long to be a tap, with no other key.
    pub fn is_held(&self, at: u64) -> bool {
        self.down.is_some_and(|down| at.saturating_sub(down) >= TAP)
    }

    /// Any other key. Ctrl C twice is not a double tap.
    pub fn other(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(taps: &mut Taps, at: u64) -> Option<Tap> {
        taps.key(true, at);
        taps.key(false, at + 60)
    }

    #[test]
    fn two_quick_taps_count_once() {
        let mut taps = Taps::default();
        assert_eq!(tap(&mut taps, 0), Some(Tap::Once));
        assert_eq!(tap(&mut taps, 200), Some(Tap::Twice));
        assert_eq!(tap(&mut taps, 400), Some(Tap::Once));
        assert_eq!(tap(&mut taps, 600), Some(Tap::Twice));
    }

    #[test]
    fn slow_taps_holding_and_shortcuts_do_not_count() {
        let mut taps = Taps::default();
        tap(&mut taps, 0);
        assert_eq!(tap(&mut taps, 1000), Some(Tap::Once));
        let mut taps = Taps::default();
        tap(&mut taps, 0);
        for at in [100, 200, 300, 400, 500] {
            taps.key(true, at);
        }
        assert!(taps.is_held(450) && !taps.is_held(400));
        assert_eq!(taps.key(false, 520), None);
        assert!(!taps.is_held(900));
        let mut taps = Taps::default();
        taps.key(true, 0);
        taps.other();
        assert_eq!(taps.key(false, 60), None);
        assert_eq!(tap(&mut taps, 100), Some(Tap::Once));
    }
}
