use serde::{Deserialize, Serialize};

/// A hybrid logical clock timestamp: wall-clock milliseconds, a counter for events in the same
/// millisecond (or when the wall clock is behind what this device has seen), and the device
/// that made it. Totally ordered: `ms`, then `counter`, then `node`, so every device picks the
/// same winner for the same pair of writes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u32,
    pub node: String,
}

impl Hlc {
    pub fn new(ms: u64, counter: u32, node: impl Into<String>) -> Self {
        Self { ms, counter, node: node.into() }
    }
}

/// One device's clock. [`Clock::tick`] stamps a local change; [`Clock::observe`] moves the clock
/// past a timestamp seen from another device, so later local writes always sort after it even
/// when this Mac's wall clock is behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clock {
    node: String,
    last: Hlc,
}

impl Clock {
    pub fn new(node: impl Into<String>) -> Self {
        let node = node.into();
        Self { last: Hlc::new(0, 0, node.clone()), node }
    }

    pub fn node(&self) -> &str {
        &self.node
    }

    /// A new timestamp, later than anything this clock has made or observed.
    pub fn tick(&mut self, wall_ms: u64) -> Hlc {
        let (ms, counter) = if wall_ms > self.last.ms { (wall_ms, 0) } else { (self.last.ms, self.last.counter.saturating_add(1)) };
        self.last = Hlc::new(ms, counter, self.node.clone());
        self.last.clone()
    }

    /// Takes in a remote timestamp.
    pub fn observe(&mut self, seen: &Hlc) {
        if (seen.ms, seen.counter) > (self.last.ms, self.last.counter) {
            self.last = Hlc::new(seen.ms, seen.counter, self.node.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_monotonic_even_when_the_wall_clock_goes_back() {
        let mut c = Clock::new("a");
        let t1 = c.tick(1000);
        let t2 = c.tick(1000);
        let t3 = c.tick(900);
        let t4 = c.tick(2000);
        assert!(t1 < t2 && t2 < t3 && t3 < t4);
        assert_eq!((t3.ms, t3.counter), (1000, 2));
        assert_eq!((t4.ms, t4.counter), (2000, 0));
    }

    #[test]
    fn observing_a_later_remote_time_keeps_local_writes_after_it() {
        let mut slow = Clock::new("slow");
        slow.observe(&Hlc::new(5000, 3, "fast"));
        let t = slow.tick(1000);
        assert!(t > Hlc::new(5000, 3, "fast"));
        assert_eq!((t.ms, t.counter, t.node.as_str()), (5000, 4, "slow"));
    }

    #[test]
    fn the_node_breaks_ties() {
        assert!(Hlc::new(1, 0, "a") < Hlc::new(1, 0, "b"));
        assert!(Hlc::new(1, 1, "a") > Hlc::new(1, 0, "b"));
    }
}
