//! Coalescing queue for DDC writes: only the newest value per control is kept, and a monitor gets
//! at most one command per interval. Pure: the caller passes a monotonic `now`.
//!
//! Failed commands are not queued again: the platform layer retries a DDC call itself, and after
//! that the known value is unchanged, so the engine asks again on a later tick.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::model::MonitorKey;

/// Minimum time between two commands to one monitor.
pub const MIN_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub monitor: MonitorKey,
    pub code: u8,
    pub value: u16,
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    value: u16,
    /// Queue position, so two controls of one monitor take turns.
    seq: u64,
}

#[derive(Debug)]
pub struct Throttle {
    interval: Duration,
    pending: BTreeMap<(MonitorKey, u8), Pending>,
    last_sent: BTreeMap<MonitorKey, Duration>,
    seq: u64,
}

impl Default for Throttle {
    fn default() -> Self {
        Self::new(MIN_INTERVAL)
    }
}

impl Throttle {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            pending: BTreeMap::new(),
            last_sent: BTreeMap::new(),
            seq: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Queues `value`, replacing a value of the same control that has not been sent yet.
    pub fn push(&mut self, monitor: &MonitorKey, code: u8, value: u16) {
        self.seq += 1;
        let seq = self.seq;
        self.pending
            .entry((monitor.clone(), code))
            .or_insert(Pending { value, seq })
            .value = value;
    }

    /// The commands to send now: at most one per monitor.
    pub fn due(&mut self, now: Duration) -> Vec<Command> {
        let mut oldest: BTreeMap<&MonitorKey, (u64, u8)> = BTreeMap::new();
        for ((monitor, code), p) in &self.pending {
            let ready = self
                .last_sent
                .get(monitor)
                .is_none_or(|&t| now.saturating_sub(t) >= self.interval);
            if ready && oldest.get(monitor).is_none_or(|&(seq, _)| p.seq < seq) {
                oldest.insert(monitor, (p.seq, *code));
            }
        }
        let keys: Vec<(MonitorKey, u8)> = oldest
            .into_iter()
            .map(|(m, (_, c))| (m.clone(), c))
            .collect();
        keys.into_iter()
            .filter_map(|key| {
                let p = self.pending.remove(&key)?;
                self.last_sent.insert(key.0.clone(), now);
                Some(Command {
                    monitor: key.0,
                    code: key.1,
                    value: p.value,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn values(c: &[Command]) -> Vec<(u8, u16)> {
        c.iter().map(|c| (c.code, c.value)).collect()
    }

    #[test]
    fn keeps_only_the_newest_value_and_paces_each_monitor() {
        let (a, b) = (MonitorKey::new("a"), MonitorKey::new("b"));
        let mut t = Throttle::default();
        t.push(&a, 0x10, 1);
        assert_eq!(values(&t.due(ms(0))), vec![(0x10, 1)]);
        for v in 2..50 {
            t.push(&a, 0x10, v);
        }
        t.push(&b, 0x10, 7);
        // `a` must wait; `b` is independent.
        let due = t.due(ms(50));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].monitor, b);
        assert_eq!(values(&t.due(ms(100))), vec![(0x10, 49)]);
        assert!(t.is_empty());
    }

    #[test]
    fn two_controls_of_one_monitor_take_turns() {
        let a = MonitorKey::new("a");
        let mut t = Throttle::default();
        t.push(&a, 0x12, 5);
        t.push(&a, 0x10, 6);
        t.push(&a, 0x12, 8);
        assert_eq!(values(&t.due(ms(0))), vec![(0x12, 8)]);
        assert_eq!(values(&t.due(ms(100))), vec![(0x10, 6)]);
    }

    #[test]
    fn a_sent_command_is_never_queued_again() {
        let a = MonitorKey::new("a");
        let mut t = Throttle::default();
        t.push(&a, 0x10, 5);
        assert_eq!(values(&t.due(ms(0))), vec![(0x10, 5)]);
        // Whether it worked or not, nothing comes out again.
        assert!(t.is_empty());
        assert!(t.due(ms(100)).is_empty());
    }
}
