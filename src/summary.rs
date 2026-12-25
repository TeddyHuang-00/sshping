//! What the tests measured, in numbers. How to show them is up to the output.

use std::time::Duration;

use crate::{client::ConnectTime, transfer::Transfer};

pub struct Summary {
    /// The host as it was asked for, and where that leads.
    pub host: String,
    pub connect: ConnectTime,
    pub latencies: Option<Latencies>,
    pub requested_echoes: usize,
    pub upload: Option<Transfer>,
    pub download: Option<Transfer>,
    pub requested_bytes: u64,
}

/// The time of each echo. There is at least one.
pub struct Latencies {
    samples: Vec<Duration>,
    sorted: Vec<Duration>,
}

impl Latencies {
    pub fn new(samples: Vec<Duration>) -> Option<Self> {
        let mut sorted = samples.clone();
        sorted.sort_unstable();
        (!samples.is_empty()).then_some(Self { samples, sorted })
    }

    /// In the order they were measured.
    pub fn samples(&self) -> &[Duration] {
        &self.samples
    }

    pub const fn count(&self) -> usize {
        self.sorted.len()
    }

    pub fn min(&self) -> Duration {
        self.sorted[0]
    }

    pub fn max(&self) -> Duration {
        self.sorted[self.count() - 1]
    }

    pub fn mean(&self) -> Duration {
        let total: u128 = self.sorted.iter().map(Duration::as_nanos).sum();
        Duration::from_nanos((total / self.count() as u128) as u64)
    }

    pub fn std_dev(&self) -> Duration {
        let mean = self.mean().as_nanos() as f64;
        let squares = self
            .sorted
            .iter()
            .map(|latency| (latency.as_nanos() as f64 - mean).powi(2));
        Duration::from_nanos((squares.sum::<f64>() / self.count() as f64).sqrt() as u64)
    }

    pub fn median(&self) -> Duration {
        let middle = self.count() / 2;
        if self.count().is_multiple_of(2) {
            (self.sorted[middle - 1] + self.sorted[middle]) / 2
        } else {
            self.sorted[middle]
        }
    }

    /// How much an echo differs from the one before it, on average.
    pub fn jitter(&self) -> Duration {
        let steps = self.samples.windows(2);
        let count = steps.len().max(1) as u32;
        steps
            .map(|pair| pair[0].abs_diff(pair[1]))
            .sum::<Duration>()
            / count
    }

    /// The latency that `percent` of the echoes did not exceed.
    pub fn percentile(&self, percent: usize) -> Duration {
        let rank = (self.count() * percent).div_ceil(100);
        self.sorted[rank.max(1) - 1]
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::Latencies;

    fn latencies(millis: impl IntoIterator<Item = u64>) -> Latencies {
        Latencies::new(millis.into_iter().map(Duration::from_millis).collect()).unwrap()
    }

    #[test]
    fn no_echoes_have_no_latency() {
        assert!(Latencies::new(vec![]).is_none());
    }

    #[test]
    fn statistics_do_not_depend_on_the_order() {
        let latencies = latencies([9, 2, 5, 4, 4, 4, 5, 7]);
        assert_eq!(latencies.min(), Duration::from_millis(2));
        assert_eq!(latencies.max(), Duration::from_millis(9));
        assert_eq!(latencies.mean(), Duration::from_millis(5));
        assert_eq!(latencies.std_dev(), Duration::from_millis(2));
        assert_eq!(latencies.median(), Duration::from_micros(4500));
    }

    #[test]
    fn jitter_follows_the_order() {
        assert_eq!(
            latencies([1, 1, 5, 5]).jitter(),
            Duration::from_micros(1333) + Duration::from_nanos(333)
        );
        assert_eq!(latencies([1, 5, 1, 5]).jitter(), Duration::from_millis(4));
        assert_eq!(latencies([3]).jitter(), Duration::ZERO);
    }

    #[test]
    fn percentiles_are_echoes_that_happened() {
        let hundred = latencies(1..=100);
        assert_eq!(hundred.percentile(95), Duration::from_millis(95));
        assert_eq!(hundred.percentile(99), Duration::from_millis(99));
        assert_eq!(latencies([3]).percentile(99), Duration::from_millis(3));
    }
}
