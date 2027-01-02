//! Per-isolate admission for submitted searches. The Worker polls all
//! requests on one thread. Never queue a request on another request's I/O.
use std::cell::Cell;

pub const DEADLINE_MS: u64 = 20_000;
const MAX_SEARCHES: u32 = 8;
const MAX_EXPENSIVE: u32 = 4;
const ORDINARY_READS: u64 = 100;

thread_local! {
    static ACTIVE: Cell<u32> = const { Cell::new(0) };
    static EXPENSIVE: Cell<u32> = const { Cell::new(0) };
}

/// Held by the search storage until its task is dropped, including on
/// cancellation. Short searches can still run when the expensive slots fill.
pub struct Slot {
    expensive: Cell<bool>,
}

impl Slot {
    pub fn acquire() -> Option<Self> {
        ACTIVE.with(|active| {
            if active.get() >= MAX_SEARCHES {
                return None;
            }
            active.set(active.get() + 1);
            Some(Self {
                expensive: Cell::new(false),
            })
        })
    }

    pub fn active() -> u32 {
        ACTIVE.with(Cell::get)
    }

    pub fn allow_read(&self, completed_or_started: u64) -> bool {
        if completed_or_started < ORDINARY_READS || self.expensive.get() {
            return true;
        }
        EXPENSIVE.with(|active| {
            if active.get() >= MAX_EXPENSIVE {
                return false;
            }
            active.set(active.get() + 1);
            self.expensive.set(true);
            true
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.with(|n| n.set(n.get() - 1));
        if self.expensive.get() {
            EXPENSIVE.with(|n| n.set(n.get() - 1));
        }
    }
}

pub fn remaining_ms(started: u64, now: u64) -> u64 {
    DEADLINE_MS.saturating_sub(now.saturating_sub(started))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_searches_keep_capacity_and_dropping_work_returns_both_slots() {
        let mut slots: Vec<_> = (0..MAX_SEARCHES)
            .map(|_| Slot::acquire().unwrap())
            .collect();
        assert!(Slot::acquire().is_none());
        for slot in &slots[..MAX_EXPENSIVE as usize] {
            assert!(slot.allow_read(ORDINARY_READS));
            assert!(slot.allow_read(400));
        }
        let short = slots.pop().unwrap();
        assert!(short.allow_read(ORDINARY_READS - 1));
        assert!(!short.allow_read(ORDINARY_READS));
        drop(slots.remove(0));
        assert!(short.allow_read(ORDINARY_READS));
        assert!(Slot::acquire().is_some());
        drop(short);
        drop(slots);
        assert_eq!(Slot::active(), 0);
        assert_eq!(EXPENSIVE.with(Cell::get), 0);
    }

    #[test]
    fn deadline_includes_table_load_and_saturates() {
        assert_eq!(remaining_ms(100, 5100), DEADLINE_MS - 5000);
        assert_eq!(remaining_ms(100, 100 + DEADLINE_MS), 0);
        assert_eq!(remaining_ms(100, u64::MAX), 0);
    }
}
