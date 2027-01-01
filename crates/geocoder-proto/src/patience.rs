//! When to ask a helper that may be slow or broken (the Worker's lookup
//! object), kept apart from the Worker so that it can be tested.
//!
//! The helper has a time allowance. An object that has been asleep answers
//! its first call late once and is quick from then on; a broken one never
//! answers. One late answer therefore only stops the asking for the rest of
//! that query, while the late call itself is left to finish in the
//! background, which is what wakes the object. The pause comes after
//! `FAILURES_BEFORE_REST` failures in a row.
//!
//! What a broken helper costs: each query waits at most once, as before;
//! in every rest period two queries wait where one did.

/// Failures in a row after which the helper is left alone for a while.
pub const FAILURES_BEFORE_REST: u32 = 2;

/// What an isolate remembers between queries.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    failures: u32,
    rests_until: u64,
}

impl Patience {
    /// May the helper be asked now? `gave_up`: an earlier call of the same
    /// query failed or was late.
    pub fn may_ask(&self, now: u64, gave_up: bool) -> bool {
        !gave_up && now >= self.rests_until
    }

    pub fn answered(&mut self) {
        self.failures = 0;
    }

    /// A call failed or was late. `counted`: the first failure of its
    /// query; calls of one query that were in flight together count once.
    pub fn failed(&mut self, now: u64, rest_ms: u64, counted: bool) {
        if !counted {
            return;
        }
        self.failures += 1;
        if self.failures >= FAILURES_BEFORE_REST {
            self.failures = 0;
            self.rests_until = now + rest_ms;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: u64 = 30_000;

    /// One query: `calls` steps that want the helper; `late` says whether a
    /// call at a time is late. Returns how many calls waited in vain.
    fn query(patience: &mut Patience, now: u64, calls: u32, late: impl Fn(u64) -> bool) -> u32 {
        let (mut gave_up, mut waited) = (false, 0);
        for step in 0..calls {
            let at = now + u64::from(step) * 500;
            if !patience.may_ask(at, gave_up) {
                continue;
            }
            if late(at) {
                patience.failed(at, REST, !gave_up);
                gave_up = true;
                waited += 1;
            } else {
                patience.answered();
            }
        }
        waited
    }

    #[test]
    fn a_slow_first_answer_does_not_stop_the_next_query() {
        let mut patience = Patience::default();
        // Asleep: late until 1,000 ms, quick afterwards.
        let late = |at: u64| at < 1_000;
        assert_eq!(query(&mut patience, 0, 4, late), 1);
        // The next query, two seconds later, asks again and is answered.
        assert!(patience.may_ask(2_000, false));
        assert_eq!(query(&mut patience, 2_000, 4, late), 0);
        assert_eq!(patience, Patience::default());
    }

    #[test]
    fn a_broken_helper_costs_a_query_one_wait_and_then_rests() {
        let mut patience = Patience::default();
        let broken = |_: u64| true;
        let mut waits = Vec::new();
        // A query every two seconds for two minutes.
        for at in (0..120_000).step_by(2_000) {
            waits.push(query(&mut patience, at, 5, broken));
        }
        assert!(waits.iter().all(|waited| *waited <= 1));
        // Two queries wait, then about 30 s of rest: 2 in every 17 or so.
        let waited: u32 = waits.iter().sum();
        assert!((6..=8).contains(&waited), "{waited}");
    }

    #[test]
    fn calls_in_flight_together_count_as_one_failure() {
        let mut patience = Patience::default();
        patience.failed(0, REST, true);
        patience.failed(0, REST, false);
        assert!(patience.may_ask(100, false));
        patience.answered();
        patience.failed(5_000, REST, true);
        assert!(patience.may_ask(6_000, false));
    }
}
