use std::time::Duration;

use num_format::{Buffer, CustomFormat};
use size::{Base, Size, Style};

/// Unit sizes in nanoseconds, largest first. Days and up fold into hours.
const DURATION_UNITS: [(u64, &str); 6] = [
    (3_600_000_000_000, "h"),
    (60_000_000_000, "m"),
    (1_000_000_000, "s"),
    (1_000_000, "ms"),
    (1_000, "us"),
    (1, "ns"),
];

/// The two largest non-zero components of a duration, e.g. "49ms 775us".
fn human_duration(time: Duration) -> String {
    let mut nanos = time.as_nanos();
    let parts: Vec<String> = DURATION_UNITS
        .iter()
        .filter_map(|&(size, unit)| {
            let count = nanos / u128::from(size);
            nanos %= u128::from(size);
            (count > 0).then(|| format!("{count}{unit}"))
        })
        .take(2)
        .collect();
    if parts.is_empty() {
        "0s".to_owned()
    } else {
        parts.join(" ")
    }
}

pub struct Formatter {
    // Formatter style for large number
    // Only used when human_readable is false
    format: Option<CustomFormat>,
}

impl Formatter {
    pub fn new(human_readable: bool, delimit: Option<char>) -> Self {
        let format = (!human_readable).then(|| {
            CustomFormat::builder()
                .separator(delimit.map(|ch| ch.to_string()).unwrap_or_default())
                .build()
                .unwrap()
        });

        Self { format }
    }

    pub fn format_duration(&self, time: Duration) -> String {
        self.format.as_ref().map_or_else(
            || human_duration(time),
            |format| {
                let mut buffer = Buffer::new();
                buffer.write_formatted(&time.as_nanos(), format);
                buffer.as_str().to_string() + "ns"
            },
        )
    }

    pub fn format_size(&self, size: u64) -> String {
        self.format.as_ref().map_or_else(
            || {
                Size::from_bytes(size)
                    .format()
                    .with_base(Base::Base10)
                    .with_style(Style::Abbreviated)
                    .to_string()
            },
            |format| {
                let mut buffer = Buffer::new();
                buffer.write_formatted(&size, format);
                buffer.as_str().to_string() + " B"
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{human_duration, Formatter};

    #[test]
    fn zero_duration_is_zero_seconds() {
        assert_eq!(human_duration(Duration::ZERO), "0s");
    }

    #[test]
    fn single_component() {
        assert_eq!(human_duration(Duration::from_nanos(999)), "999ns");
        assert_eq!(human_duration(Duration::from_micros(1)), "1us");
        assert_eq!(human_duration(Duration::from_secs(60)), "1m");
    }

    #[test]
    fn keeps_two_largest_components() {
        assert_eq!(
            human_duration(Duration::from_nanos(49_775_123)),
            "49ms 775us"
        );
        assert_eq!(human_duration(Duration::from_nanos(270_020)), "270us 20ns");
    }

    #[test]
    fn skips_zero_components() {
        assert_eq!(
            human_duration(Duration::from_nanos(1_000_005_000)),
            "1s 5us"
        );
    }

    #[test]
    fn folds_days_into_hours() {
        assert_eq!(human_duration(Duration::from_secs(90_000)), "25h");
    }

    #[test]
    fn machine_readable_mode_prints_nanoseconds() {
        let formatter = Formatter::new(false, Some(','));
        assert_eq!(
            formatter.format_duration(Duration::from_nanos(12_345)),
            "12,345ns"
        );
    }
}
