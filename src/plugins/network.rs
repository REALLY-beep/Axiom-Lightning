//! Built-in Network Monitor. Its only input is a pair of byte counters for
//! this profile. There is no access to WebView objects or individual requests.
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_secs(1);

#[derive(Default, Clone)]
pub struct Counters(Rc<Cell<(u64, u64)>>);

impl Counters {
    pub fn add(&self, received: u64, sent: u64) {
        let (down, up) = self.0.get();
        self.0
            .set((down.saturating_add(received), up.saturating_add(sent)));
    }
}

pub struct Monitor {
    pub counters: Counters,
    last: Instant,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            counters: Counters::default(),
            last: Instant::now(),
        }
    }

    pub fn deadline(&self) -> Instant {
        self.last + PERIOD
    }

    pub fn sample(&mut self, now: Instant) -> Option<(u64, u64)> {
        if now < self.deadline() {
            return None;
        }
        let seconds = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        let (rx, tx) = self.counters.0.take();
        let rate = |n: u64| (n as f64 / seconds).round() as u64;
        Some((rate(rx), rate(tx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_sample_for_all_tabs_uses_elapsed_time() {
        let mut m = Monitor::new();
        let tab = m.counters.clone();
        m.counters.add(100, 10);
        tab.add(50, 20);
        assert_eq!(m.sample(m.last + Duration::from_millis(990)), None);
        assert_eq!(
            m.sample(m.last + Duration::from_millis(1500)),
            Some((100, 20))
        );
        assert_eq!(m.sample(m.deadline()), Some((0, 0)));
        let mut restarted = Monitor::new();
        tab.add(77, 55);
        assert_eq!(restarted.sample(restarted.deadline()), Some((0, 0)));
    }
}
