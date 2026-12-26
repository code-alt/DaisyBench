//! Mechanical contacts: buttons and encoders.

/// A small deterministic random number generator (xorshift), so that contact
/// bounce is the same in every run.
#[derive(Debug, Clone)]
struct Noise(u32);

impl Noise {
    fn new(seed: u32) -> Self {
        // Neighbouring seeds should not give similar sequences, nor zero.
        Self(seed.wrapping_mul(0x9e37_79b9) ^ 0x2545_f491 | 1)
    }

    /// From 0 up to, but not including, 1.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f64::from(self.0) / 4_294_967_296.0
    }
}

/// A switch that chatters for a while after each change.
#[derive(Debug, Clone)]
pub struct Contact {
    closed: bool,
    bounce_us: f64,
    since_change_us: f64,
    noise: Noise,
}

impl Contact {
    pub fn new(bounce_ms: f64, seed: u32) -> Self {
        Self {
            closed: false,
            bounce_us: bounce_ms.max(0.0) * 1000.0,
            since_change_us: f64::INFINITY,
            noise: Noise::new(seed),
        }
    }

    /// Advances time and returns whether the contact conducts right now.
    pub fn step(&mut self, closed: bool, dt_us: f64) -> bool {
        if closed == self.closed {
            self.since_change_us += dt_us;
        } else {
            self.closed = closed;
            self.since_change_us = 0.0;
        }
        if self.since_change_us >= self.bounce_us {
            return closed;
        }
        // Either way at first, then settling quickly.
        let settled = self.since_change_us / self.bounce_us;
        let chance_of_old_state = 0.5 * (1.0 - settled).powi(4);
        closed ^ (self.noise.next() < chance_of_old_state)
    }
}

/// A quadrature encoder with one full cycle per detent and both contacts open
/// at rest. Turning clockwise closes B first.
#[derive(Debug, Clone)]
pub struct Quadrature {
    /// Position in quarters of a detent.
    quarters: i64,
    since_move_us: f64,
    quarter_us: f64,
    a: Contact,
    b: Contact,
}

/// Fast enough to follow a hand, slow enough for firmware that looks at the
/// contacts once per millisecond.
const MIN_QUARTER_US: f64 = 2000.0;

impl Quadrature {
    pub fn new(bounce_ms: f64, seed: u32) -> Self {
        Self {
            quarters: 0,
            since_move_us: f64::INFINITY,
            quarter_us: (bounce_ms * 1000.0 + 1000.0).max(MIN_QUARTER_US),
            a: Contact::new(bounce_ms, seed),
            b: Contact::new(bounce_ms, seed.wrapping_add(1)),
        }
    }

    /// Moves towards `detent` and returns whether contacts A and B conduct.
    pub fn step(&mut self, detent: i64, dt_us: f64) -> (bool, bool) {
        self.since_move_us += dt_us;
        let target = detent.saturating_mul(4);
        if self.quarters != target && self.since_move_us >= self.quarter_us {
            self.quarters += (target - self.quarters).signum();
            self.since_move_us = 0.0;
        }
        let phase = self.quarters.rem_euclid(4);
        let a = matches!(phase, 2 | 3);
        let b = matches!(phase, 1 | 2);
        (self.a.step(a, dt_us), self.b.step(b, dt_us))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_settle_after_bouncing() {
        let mut chattered = false;
        for seed in 0..20 {
            let mut contact = Contact::new(5.0, seed);
            assert!(!contact.step(false, 1000.0));
            let levels: Vec<_> = (0..20).map(|_| contact.step(true, 1000.0)).collect();
            assert!(levels[5..].iter().all(|&l| l), "settled after 5 ms");
            chattered |= levels.windows(2).any(|w| w[0] && !w[1]);
        }
        assert!(chattered, "some of them should bounce");
    }

    #[test]
    fn bounce_is_repeatable_and_optional() {
        let run = |bounce, seed| {
            let mut contact = Contact::new(bounce, seed);
            let levels = (0..50).map(|i| contact.step(i % 10 < 5, 500.0));
            levels.collect::<Vec<_>>()
        };
        assert_eq!(run(5.0, 7), run(5.0, 7));
        assert_ne!(run(5.0, 7), run(5.0, 8));
        assert!(
            run(0.0, 7)
                .iter()
                .enumerate()
                .all(|(i, &l)| l == (i % 10 < 5))
        );
    }

    /// Counts the way libDaisy's `Encoder` does.
    fn count(encoder: &mut Quadrature, detent: i64, milliseconds: usize) -> i64 {
        let (mut a, mut b) = (0xff_u8, 0xff_u8);
        let mut total = 0;
        for _ in 0..milliseconds {
            let (closed_a, closed_b) = encoder.step(detent, 1000.0);
            // A closed contact pulls its line low.
            a = a << 1 | u8::from(!closed_a);
            b = b << 1 | u8::from(!closed_b);
            if a & 3 == 2 && b & 3 == 0 {
                total += 1;
            } else if b & 3 == 2 && a & 3 == 0 {
                total -= 1;
            }
        }
        total
    }

    #[test]
    fn clockwise_counts_up() {
        let mut encoder = Quadrature::new(0.0, 1);
        assert_eq!(count(&mut encoder, 5, 100), 5);
        assert_eq!(count(&mut encoder, 5, 100), 0, "at rest");
        assert_eq!(count(&mut encoder, -2, 100), -7);
    }

    #[test]
    fn a_fast_turn_is_spread_out() {
        let mut encoder = Quadrature::new(0.0, 1);
        assert_eq!(count(&mut encoder, 10, 40), 5, "8 ms per detent");
        assert_eq!(count(&mut encoder, 10, 40), 5);
    }
}
