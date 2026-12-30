//! Tells a tap on one key from holding it, and from using it together with another key.

/// The longest a tap may take
pub const TAP: u64 = 350;
/// Hardly any tap takes this long, so the microphone can go on already
pub const PRESS: u64 = 130;

#[derive(Default)]
pub struct Taps {
    /// Since when, or nothing if another key came in between
    down: Option<u64>,
    is_pressed: bool,
}

impl Taps {
    /// The key went down or up, `at` milliseconds. True when that completes a tap.
    pub fn key(&mut self, is_down: bool, at: u64) -> bool {
        if is_down {
            // Holding it sends this over and over
            if !std::mem::replace(&mut self.is_pressed, true) {
                self.down = Some(at);
            }
            return false;
        }
        self.is_pressed = false;
        let Some(down) = self.down.take() else { return false };
        at.saturating_sub(down) <= TAP
    }

    /// If it is down, also after another key came in between.
    pub fn is_pressed(&self) -> bool {
        self.is_pressed
    }

    /// If it has been down for too long to be a tap, with no other key.
    pub fn is_held(&self, at: u64) -> bool {
        self.down.is_some_and(|down| at.saturating_sub(down) >= TAP)
    }

    /// Any other key, so this one was part of a shortcut.
    pub fn other(&mut self) {
        self.down = None;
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
    fn every_tap_counts() {
        let mut taps = Taps::default();
        assert!([0, 200, 1000].into_iter().all(|at| tap(&mut taps, at)));
    }

    #[test]
    fn holding_and_shortcuts_do_not_count() {
        let mut taps = Taps::default();
        for at in [100, 200, 300, 400, 500] {
            taps.key(true, at);
        }
        assert!(taps.is_held(450) && !taps.is_held(400));
        assert!(!taps.key(false, 520));
        assert!(!taps.is_held(900));
        taps.key(true, 1000);
        taps.other();
        // It is still held, which is no new press
        taps.key(true, 1040);
        assert!(!taps.key(false, 1060));
        assert!(tap(&mut taps, 1100));
    }
}
