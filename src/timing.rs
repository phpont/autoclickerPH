#[derive(Clone, Copy, Debug)]
pub struct Scheduler {
    frequency: i64,
    rate: u32,
    origin: i64,
    index: i64,
    next_deadline: i64,
}

impl Scheduler {
    pub fn new(frequency: i64, rate: u32) -> Self {
        Self {
            frequency: frequency.max(1),
            rate: rate.max(1),
            origin: 0,
            index: 0,
            next_deadline: 0,
        }
    }

    pub fn start_now(&mut self, now: i64) {
        self.origin = now;
        self.index = 0;
        self.next_deadline = now;
    }

    pub fn start_after(&mut self, now: i64) {
        self.origin = now;
        self.index = 1;
        self.next_deadline = self.deadline(1);
    }

    pub fn next_deadline(&self) -> i64 {
        self.next_deadline
    }

    pub fn advance_after_fire(&mut self, now: i64) {
        let mut next = self.index.saturating_add(1);
        if self.deadline(next) <= now {
            next = next.max(self.first_index_after(now));
        }
        self.index = next;
        self.next_deadline = self.deadline(next);
    }

    fn deadline(&self, index: i64) -> i64 {
        let offset = i128::from(index) * i128::from(self.frequency) / i128::from(self.rate);
        let value = i128::from(self.origin) + offset;
        value.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }

    fn first_index_after(&self, now: i64) -> i64 {
        let elapsed = i128::from(now) - i128::from(self.origin);
        if elapsed < 0 {
            return 0;
        }
        let frequency = i128::from(self.frequency);
        let index = ((elapsed + 1) * i128::from(self.rate) + frequency - 1) / frequency;
        index.min(i128::from(i64::MAX)) as i64
    }
}

pub fn qpc_delta_to_relative_100ns(delta_ticks: i64, frequency: i64) -> i64 {
    let delta = i128::from(delta_ticks.max(1));
    let frequency = i128::from(frequency.max(1));
    let units = (delta * 10_000_000 + frequency - 1) / frequency;
    let clamped = units.clamp(1, i128::from(i64::MAX));
    -(clamped as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduler_hits_exact_average_for_fractional_cps() {
        let frequency = 10_000_003;
        let cps = 60;
        let mut scheduler = Scheduler::new(frequency, cps);
        scheduler.start_after(0);

        for _ in 1..cps {
            let now = scheduler.next_deadline();
            scheduler.advance_after_fire(now);
        }

        assert_eq!(scheduler.next_deadline(), frequency);
    }

    #[test]
    fn scheduler_skips_missed_deadlines_without_burst() {
        let mut scheduler = Scheduler::new(10_000_000, 100);
        scheduler.start_after(0);
        assert_eq!(scheduler.next_deadline(), 100_000);

        scheduler.advance_after_fire(375_000);
        assert_eq!(scheduler.next_deadline(), 400_000);
    }

    #[test]
    fn qpc_conversion_rounds_up() {
        assert_eq!(qpc_delta_to_relative_100ns(1, 10_000_000), -1);
        assert_eq!(qpc_delta_to_relative_100ns(100_000, 10_000_000), -100_000);
    }

    fn reference(k: i64, frequency: i64, rate: u32) -> i64 {
        (i128::from(k) * i128::from(frequency) / i128::from(rate)) as i64
    }

    #[test]
    fn on_time_firing_matches_rational_period_without_drift() {
        for frequency in [10_000_000_i64, 10_000_003, 3_579_545, 24_000_000] {
            for rate in [1_u32, 3, 7, 20, 60, 100] {
                let mut scheduler = Scheduler::new(frequency, rate);
                scheduler.start_now(0);
                assert_eq!(scheduler.next_deadline(), 0);
                let mut previous = -1;
                let windows = 5;
                for k in 1..=i64::from(rate) * windows {
                    let now = scheduler.next_deadline();
                    assert!(now > previous, "monotonic f={frequency} r={rate}");
                    previous = now;
                    scheduler.advance_after_fire(now);
                    assert_eq!(scheduler.next_deadline(), reference(k, frequency, rate));
                }
                assert_eq!(scheduler.next_deadline(), frequency * windows);
            }
        }
    }

    #[test]
    fn late_processing_yields_one_future_deadline_on_phase() {
        let frequency = 10_000_003;
        let mut scheduler = Scheduler::new(frequency, 7);
        scheduler.start_now(1_000);
        let late = 1_000 + reference(1, frequency, 2);
        scheduler.advance_after_fire(late);
        let next = scheduler.next_deadline();
        assert!(next > late);
        assert_eq!(next, 1_000 + reference(4, frequency, 7));

        let mut short = Scheduler::new(frequency, 7);
        short.start_now(0);
        short.advance_after_fire(5);
        assert_eq!(short.next_deadline(), reference(1, frequency, 7));
    }

    #[test]
    fn exact_deadline_hit_moves_strictly_forward() {
        let mut scheduler = Scheduler::new(10_000_000, 100);
        scheduler.start_now(0);
        scheduler.advance_after_fire(400_000);
        assert_eq!(scheduler.next_deadline(), 500_000);
    }

    #[test]
    fn huge_gaps_are_constant_time_and_do_not_overflow() {
        let mut scheduler = Scheduler::new(i64::MAX / 2, 100);
        scheduler.start_now(i64::MAX - 10);
        scheduler.advance_after_fire(i64::MAX - 5);
        assert!(scheduler.next_deadline() >= i64::MAX - 5);

        let mut big = Scheduler::new(10_000_000, 100);
        big.start_now(0);
        let far = 10_000_000 * 86_400 * 365 * 100;
        big.advance_after_fire(far);
        assert!(big.next_deadline() > far);
        assert!(big.next_deadline() - far <= 100_000);
    }
}
