//! Kill switch: one flag shared by the hotkey thread and the executor.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A cloneable stop flag. All clones share the same state.
#[derive(Debug, Clone, Default)]
pub struct KillSwitch {
    flag: Arc<AtomicBool>,
}

impl KillSwitch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stop the current run.
    pub fn trigger(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Clear the flag before starting a new run.
    pub fn reset(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }

    pub fn is_triggered(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// Detects a key pressed twice within a time window (e.g. double Esc).
///
/// Pure logic: feed it key-down timestamps in milliseconds. A third press
/// right after a detected double press starts a new pair rather than
/// triggering again.
#[derive(Debug, Clone)]
pub struct DoublePress {
    window_ms: u64,
    last: Option<u64>,
}

impl DoublePress {
    pub fn new(window_ms: u64) -> Self {
        Self {
            window_ms,
            last: None,
        }
    }

    /// Record a press at `t_ms`. Returns true if it completes a double press.
    pub fn press(&mut self, t_ms: u64) -> bool {
        match self.last {
            Some(prev) if t_ms >= prev && t_ms - prev <= self.window_ms => {
                self.last = None;
                true
            }
            _ => {
                self.last = Some(t_ms);
                false
            }
        }
    }

    /// Forget any pending first press (e.g. another key was pressed).
    pub fn clear(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kill_switch_shared_across_clones_and_threads() {
        let k = KillSwitch::new();
        assert!(!k.is_triggered());
        let k2 = k.clone();
        std::thread::spawn(move || k2.trigger())
            .join()
            .expect("thread");
        assert!(k.is_triggered());
        k.reset();
        assert!(!k.is_triggered());
    }

    #[test]
    fn double_press_within_window() {
        let mut d = DoublePress::new(400);
        assert!(!d.press(1_000));
        assert!(d.press(1_300));
    }

    #[test]
    fn double_press_edge_of_window() {
        let mut d = DoublePress::new(400);
        assert!(!d.press(0));
        assert!(d.press(400));
        let mut d = DoublePress::new(400);
        assert!(!d.press(0));
        assert!(!d.press(401));
        assert!(d.press(700)); // 401 became the new first press
    }

    #[test]
    fn triple_press_triggers_once() {
        let mut d = DoublePress::new(400);
        assert!(!d.press(0));
        assert!(d.press(100));
        assert!(!d.press(200));
        assert!(d.press(300));
    }

    #[test]
    fn clock_going_backwards_restarts() {
        let mut d = DoublePress::new(400);
        assert!(!d.press(1_000));
        assert!(!d.press(900));
        assert!(d.press(1_000));
    }

    #[test]
    fn clear_forgets_first_press() {
        let mut d = DoublePress::new(400);
        assert!(!d.press(0));
        d.clear();
        assert!(!d.press(100));
    }
}
