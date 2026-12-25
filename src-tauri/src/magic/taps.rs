//! Tells two quick taps on one key from holding it, and from using it together with another key.

/// The longest a tap may take
const TAP: u64 = 350;
/// The longest from the end of the first tap to the start of the second
const BETWEEN: u64 = 400;

#[derive(Default)]
pub struct Taps {
    down: Option<u64>,
    last: Option<u64>,
}

impl Taps {
    /// The key went down or up, `at` milliseconds. True when that completes two taps.
    pub fn key(&mut self, is_down: bool, at: u64) -> bool {
        if is_down {
            // Holding it sends this over and over
            self.down.get_or_insert(at);
            return false;
        }
        let Some(down) = self.down.take() else { return false };
        if at - down > TAP {
            self.last = None;
            return false;
        }
        let twice = self.last.is_some_and(|last| down.saturating_sub(last) <= BETWEEN);
        self.last = (!twice).then_some(at);
        twice
    }

    /// Any other key. Ctrl C twice is not a double tap.
    pub fn other(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(taps: &mut Taps, at: u64) -> bool {
        taps.key(true, at);
        taps.key(false, at + 60)
    }

    #[test]
    fn two_quick_taps_count_once() {
        let mut taps = Taps::default();
        assert!(!tap(&mut taps, 0));
        assert!(tap(&mut taps, 200));
        assert!(!tap(&mut taps, 400));
        assert!(tap(&mut taps, 600));
    }

    #[test]
    fn slow_taps_holding_and_shortcuts_do_not_count() {
        let mut taps = Taps::default();
        tap(&mut taps, 0);
        assert!(!tap(&mut taps, 1000));
        let mut taps = Taps::default();
        tap(&mut taps, 0);
        for at in [100, 200, 300, 400, 500] {
            taps.key(true, at);
        }
        assert!(!taps.key(false, 520));
        let mut taps = Taps::default();
        taps.key(true, 0);
        taps.other();
        assert!(!taps.key(false, 60));
        assert!(!tap(&mut taps, 100));
    }
}
