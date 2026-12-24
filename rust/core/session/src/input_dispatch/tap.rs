//! Reports the desktop position of a tap to the text field watcher (Rubylight#338).
use super::*;

impl<T: Target> Dispatch<T> {
    pub(super) fn tell_clicks(&mut self) {
        if self.pending.clicks.is_empty() {
            return;
        }
        let at = self.0.click_at();
        let height = self.0.rect().map_or(0, |rect| rect.bottom - rect.top);
        for i in 0..self.pending.clicks.len() {
            if let Some(at) = at {
                let down = self.pending.clicks[i];
                self.tell_tap(at, down, height);
            } else {
                self.tap.cancel();
            }
        }
        self.pending.clicks.clear();
    }
}

impl<R, L, D: Driver> State<R, L, D> {
    /// The point of contact is in desktop coordinates. Multi-touch never taps a field.
    pub fn tell_contact(&mut self, event: u8, at: [i32; 2], alone: bool, height: i32) {
        if !alone || !matches!(event, 1 | 2) {
            self.tap.cancel();
            return;
        }
        self.tell_tap(at, event == 1, height);
    }
    fn tell_tap(&mut self, at: [i32; 2], down: bool, height: i32) {
        let now = Instant::now();
        if down {
            self.tap.down(at, now);
        } else if self.tap.up(at, now, height) {
            (self.tapped)(at);
        }
    }
}
