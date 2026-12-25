//! Writes numbers with as many digits as are worth reading.

use std::time::Duration;

/// Units from small to large, each with its size in the smallest one.
type Units = &'static [(&'static str, f64)];

const TIME: Units = &[("ns", 1.0), ("µs", 1e3), ("ms", 1e6), ("s", 1e9)];
const BYTES: Units = &[
    ("B", 1.0),
    ("KB", 1e3),
    ("MB", 1e6),
    ("GB", 1e9),
    ("TB", 1e12),
];

/// How to write quantities that belong together, so that they can be compared.
#[derive(Clone, Copy)]
pub struct Scale {
    pub unit: &'static str,
    size: f64,
    /// Whole numbers with this between each three digits, instead of rounding.
    raw: Option<Option<char>>,
}

impl Scale {
    /// The unit in which `value` has one to three digits before the point.
    fn fitting(value: f64, units: Units) -> Self {
        // 999.5 would be rounded to 1000, which is 1 of the next unit.
        let (unit, size) = *units
            .iter()
            .rev()
            .find(|(_, size)| value / size >= 0.9995)
            .unwrap_or(&units[0]);
        let raw = None;
        Self { unit, size, raw }
    }

    const fn raw(units: Units, delimiter: Option<char>) -> Self {
        let (unit, size) = units[0];
        let raw = Some(delimiter);
        Self { unit, size, raw }
    }

    pub fn number(&self, value: f64) -> String {
        if let Some(delimiter) = self.raw {
            return grouped(value as u64, delimiter);
        }
        let value = value / self.size;
        let decimals = if self.size == 1.0 || value >= 99.95 {
            0
        } else if value >= 9.995 {
            1
        } else {
            2
        };
        format!("{value:.decimals$}")
    }

    pub fn time(&self, time: Duration) -> String {
        self.number(time.as_nanos() as f64)
    }
}

/// Which units to use: ones that fit, or the smallest for exact numbers.
#[derive(Clone, Copy)]
pub enum Style {
    Fitting,
    Raw { delimiter: Option<char> },
}

impl Style {
    fn scale(self, value: f64, units: Units) -> Scale {
        match self {
            Self::Fitting => Scale::fitting(value, units),
            Self::Raw { delimiter } => Scale::raw(units, delimiter),
        }
    }

    pub fn time_scale(self, time: Duration) -> Scale {
        self.scale(time.as_nanos() as f64, TIME)
    }

    /// E.g. "45.1 ms"
    pub fn time(self, time: Duration) -> String {
        let scale = self.time_scale(time);
        format!("{} {}", scale.time(time), scale.unit)
    }

    /// E.g. "12.8 MB"
    pub fn bytes(self, bytes: u64) -> String {
        let scale = self.scale(bytes as f64, BYTES);
        format!("{} {}", scale.number(bytes as f64), scale.unit)
    }
}

fn grouped(value: u64, delimiter: Option<char>) -> String {
    let digits = value.to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.extend(delimiter);
        }
        grouped.push(digit);
    }
    grouped
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::Style;

    #[test]
    fn times_have_three_digits() {
        let time = |nanos| Style::Fitting.time(Duration::from_nanos(nanos));
        assert_eq!(time(0), "0 ns");
        assert_eq!(time(999), "999 ns");
        assert_eq!(time(1_234), "1.23 µs");
        assert_eq!(time(45_101_047), "45.1 ms");
        assert_eq!(time(255_499_000), "255 ms");
        assert_eq!(time(9_996_000), "10.0 ms");
        assert_eq!(time(999_900_000), "1.00 s");
        assert_eq!(time(65_770_000_000), "65.8 s");
    }

    #[test]
    fn sizes_are_decimal() {
        assert_eq!(Style::Fitting.bytes(500), "500 B");
        assert_eq!(Style::Fitting.bytes(8_000_000), "8.00 MB");
        assert_eq!(Style::Fitting.bytes(249_000), "249 KB");
    }

    #[test]
    fn raw_numbers_are_exact() {
        let delimiter = Some(',');
        let raw = Style::Raw { delimiter };
        assert_eq!(raw.time(Duration::from_nanos(45_101_047)), "45,101,047 ns");
        assert_eq!(raw.bytes(500), "500 B");
        let delimiter = None;
        assert_eq!(Style::Raw { delimiter }.bytes(8_000_000), "8000000 B");
    }

    #[test]
    fn numbers_that_belong_together_share_a_unit() {
        let scale = Style::Fitting.time_scale(Duration::from_millis(45));
        assert_eq!(scale.time(Duration::from_micros(400)), "0.40");
        assert_eq!(scale.time(Duration::from_secs(2)), "2000");
    }
}
