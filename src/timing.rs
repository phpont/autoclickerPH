#[derive(Clone, Copy, Debug)]
pub struct Scheduler {
    frequency: i64,
    cps: u32,
    base_ticks: i64,
    remainder_ticks: i64,
    remainder_accumulator: i64,
    next_deadline: i64,
}

impl Scheduler {
    pub fn new(frequency: i64, cps: u32) -> Self {
        let mut scheduler = Self {
            frequency,
            cps: 1,
            base_ticks: frequency,
            remainder_ticks: 0,
            remainder_accumulator: 0,
            next_deadline: 0,
        };
        scheduler.configure(cps);
        scheduler
    }

    pub fn reset_from(&mut self, now: i64, cps: u32) {
        self.configure(cps);
        self.next_deadline = now;
        self.advance_one();
    }

    pub fn next_deadline(&self) -> i64 {
        self.next_deadline
    }

    pub fn advance_after_fire(&mut self, now: i64) {
        self.advance_one();
        while self.next_deadline <= now {
            self.advance_one();
        }
    }

    fn configure(&mut self, cps: u32) {
        self.cps = cps.max(1);
        let divisor = i64::from(self.cps);
        self.base_ticks = self.frequency / divisor;
        self.remainder_ticks = self.frequency % divisor;
        self.remainder_accumulator = 0;
    }

    fn advance_one(&mut self) {
        self.next_deadline += self.base_ticks;
        self.remainder_accumulator += self.remainder_ticks;

        if self.remainder_accumulator >= i64::from(self.cps) {
            self.next_deadline += 1;
            self.remainder_accumulator -= i64::from(self.cps);
        }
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
        scheduler.reset_from(0, cps);

        for _ in 1..cps {
            let now = scheduler.next_deadline();
            scheduler.advance_after_fire(now);
        }

        assert_eq!(scheduler.next_deadline(), frequency);
    }

    #[test]
    fn scheduler_skips_missed_deadlines_without_burst() {
        let mut scheduler = Scheduler::new(10_000_000, 100);
        scheduler.reset_from(0, 100);
        assert_eq!(scheduler.next_deadline(), 100_000);

        scheduler.advance_after_fire(375_000);
        assert_eq!(scheduler.next_deadline(), 400_000);
    }

    #[test]
    fn qpc_conversion_rounds_up() {
        assert_eq!(qpc_delta_to_relative_100ns(1, 10_000_000), -1);
        assert_eq!(qpc_delta_to_relative_100ns(100_000, 10_000_000), -100_000);
    }
}
