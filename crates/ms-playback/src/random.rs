//! Where the random choices of the groups come from: `Math.random()` in the fork.

/// A source of random numbers for `Random` and `Shuffle` groups.
///
/// The application uses [`SystemRandom`]. A test scripts the choices with a queue of its own,
/// the way the fork's tests replace `Math.random`.
pub trait RandomSource: Send {
    /// A random value from 0 (included) to 1 (excluded), like `Math.random()`.
    fn random(&mut self) -> f64;
}

/// The random numbers of the system.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRandom;

impl RandomSource for SystemRandom {
    fn random(&mut self) -> f64 {
        fastrand::f64()
    }
}

/// `Math.floor(Math.random() * len)`: a position from `0` to `len - 1`.
pub(crate) fn pick(random: &mut dyn RandomSource, len: usize) -> usize {
    debug_assert!(len > 0, "nothing to pick from");
    (random.random() * len as f64)
        .floor()
        .clamp(0.0, len as f64 - 1.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hands out the queued values and panics when it runs dry.
    struct Queue(Vec<f64>);

    impl RandomSource for Queue {
        fn random(&mut self) -> f64 {
            self.0.pop().expect("the queue ran dry")
        }
    }

    #[test]
    fn pick_is_floor_random_times_len() {
        // The picks of the fork's tests: `j = floor(random * (i + 1))`.
        for (value, len, expected) in [
            (0.6, 4, 2),
            (0.1, 3, 0),
            (0.9, 3, 2),
            (0.9, 2, 1),
            (0.0, 2, 0),
            (0.55, 4, 2),
            (0.999_999, 3, 2),
        ] {
            assert_eq!(
                pick(&mut Queue(vec![value]), len),
                expected,
                "{value} * {len}"
            );
        }
    }

    #[test]
    fn pick_stays_inside_the_range_for_any_value() {
        for value in [0.0, 0.5, 0.999_999_999_999_999_9, 1.0, -1.0] {
            for len in [1, 2, 5, 100] {
                assert!(pick(&mut Queue(vec![value]), len) < len);
            }
        }
    }

    #[test]
    fn system_random_is_in_the_unit_range() {
        let mut random = SystemRandom;
        for _ in 0..100 {
            let value = random.random();
            assert!((0.0..1.0).contains(&value), "{value}");
        }
    }
}
