//! Shows on stderr what is going on, until the results are there.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};
use log::{log, Level, Log, Metadata, Record};

use crate::{report::bars, summary::Latencies, transfer::Transfer, units::Style};

/// Redraw this often, as far as there is news.
const REFRESH: Duration = Duration::from_millis(100);

/// Draw no more than the latest echoes, so that a long test isn't slowed down.
const RECENT: usize = 1000;

const LINE: &str = "{spinner:.green} {prefix:8} {wide_msg}";
#[allow(clippy::literal_string_with_formatting_args)]
const TRANSFER_LINE: &str = "{spinner:.green} {prefix:8} {msg}  {bar:20.cyan/blue}  {percent}%";

/// One line per step, which all vanish in the end.
#[derive(Clone, Default)]
pub struct Progress {
    all: MultiProgress,
    lines: Arc<Mutex<Vec<ProgressBar>>>,
    held: Arc<Mutex<Option<Vec<Message>>>>,
}

/// A log message that has to wait.
struct Message {
    level: Level,
    target: String,
    text: String,
}

impl Progress {
    pub fn hidden() -> Self {
        let progress = Self::default();
        progress.clear();
        progress
    }

    /// Adds a line for a step that starts now.
    pub fn step(&self, name: &'static str) -> ProgressBar {
        self.line(name, LINE)
    }

    fn transfer(&self, name: &'static str, size: u64) -> ProgressBar {
        let line = self.line(name, TRANSFER_LINE);
        line.set_length(size);
        line
    }

    fn line(&self, name: &'static str, template: &str) -> ProgressBar {
        let style = ProgressStyle::with_template(template)
            .expect("the templates are valid")
            // The last one is for finished lines
            .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏✓")
            .progress_chars("━╸─");
        let line = ProgressBar::new_spinner()
            .with_style(style)
            .with_prefix(name);
        let line = self.all.add(line);
        // Keep it, as indicatif loses track of where dropped lines are.
        self.lines().push(line.clone());
        line.enable_steady_tick(REFRESH);
        line
    }

    fn lines(&self) -> MutexGuard<'_, Vec<ProgressBar>> {
        lock(&self.lines)
    }

    /// Steps back over the "^C" that Unix terminals show for Ctrl-C. The cursor
    /// waits at the right edge, so it goes on a line of its own, which would
    /// throw off `clear`.
    pub fn interrupted(&self) {
        if cfg!(unix) && !self.all.is_hidden() && !self.lines().is_empty() {
            eprint!("\r\x1b[2K\x1b[A");
        }
    }

    /// Removes all lines for good.
    pub fn clear(&self) {
        for line in self.lines().drain(..) {
            line.finish_and_clear();
        }
        self.all.set_draw_target(ProgressDrawTarget::hidden());
    }

    /// Keeps log messages back while something else has the screen.
    pub fn hold_messages(&self) {
        *lock(&self.held) = Some(Vec::new());
    }

    /// Prints what was held back.
    pub fn release_messages(&self) {
        let messages = lock(&self.held).take();
        for Message {
            level,
            target,
            text,
        } in messages.into_iter().flatten()
        {
            log!(target: &target, level, "{text}");
        }
    }

    /// Keeps the messages of `logger` and the lines from getting mixed up.
    pub fn wrap(&self, logger: impl Log + 'static) -> Box<dyn Log> {
        Box::new(Logger {
            progress: self.clone(),
            logger,
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Logger<L> {
    progress: Progress,
    logger: L,
}

impl<L: Log> Log for Logger<L> {
    fn enabled(&self, metadata: &Metadata) -> bool {
        self.logger.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if let Some(held) = lock(&self.progress.held).as_mut() {
            held.push(Message {
                level: record.level(),
                target: record.target().to_string(),
                text: record.args().to_string(),
            });
        } else {
            self.progress.all.suspend(|| self.logger.log(record));
        }
    }

    fn flush(&self) {
        self.logger.flush();
    }
}

/// The echo test as it goes on.
pub struct EchoProgress {
    line: ProgressBar,
    requested: usize,
    limit: Option<Duration>,
    start: Option<Instant>,
    drawn: Option<Instant>,
}

impl EchoProgress {
    pub fn new(progress: &Progress, requested: usize, limit: Option<Duration>) -> Self {
        let line = progress.step("latency");
        line.set_message("starting the echo command");
        Self {
            line,
            requested,
            limit,
            start: None,
            drawn: None,
        }
    }

    pub fn update(&mut self, samples: &[Duration]) {
        let start = *self.start.get_or_insert_with(Instant::now);
        if samples.is_empty()
            || self.line.is_hidden()
            || self.drawn.is_some_and(|drawn| drawn.elapsed() < REFRESH)
        {
            return;
        }
        self.drawn = Some(Instant::now());

        let recent = &samples[samples.len().saturating_sub(RECENT)..];
        let latencies = Latencies::from(recent.to_vec());
        let elapsed = start.elapsed();
        let missing = self.requested.saturating_sub(samples.len());
        let left = Duration::try_from_secs_f64(
            elapsed.as_secs_f64() / samples.len() as f64 * missing as f64,
        )
        .unwrap_or(Duration::MAX);
        let left = self
            .limit
            .map_or(left, |limit| left.min(limit.saturating_sub(elapsed)));
        self.line.set_message(format!(
            "{:>9}  {}  {} echoes · {} · Ctrl-C to finish early",
            Style::Fitting.time(latencies.median()),
            bars(recent, 20),
            samples.len(),
            time_left(left),
        ));
    }

    pub fn finish(&self, samples: &[Duration]) {
        let latencies = Latencies::from(samples.to_vec());
        let median = (!latencies.is_empty()).then(|| Style::Fitting.time(latencies.median()));
        finish(&self.line, median);
    }
}

impl Drop for EchoProgress {
    fn drop(&mut self) {
        abandon(&self.line);
    }
}

/// A transfer as it goes on.
pub struct TransferProgress(ProgressBar);

impl TransferProgress {
    pub fn new(progress: &Progress, name: &'static str, size: u64) -> Self {
        Self(progress.transfer(name, size))
    }

    pub fn update(&self, so_far: Transfer) {
        self.0.set_position(so_far.bytes);
        let speed = Style::Fitting.bytes(so_far.bytes_per_second());
        self.0.set_message(format!("{:>9}", speed + "/s"));
    }

    /// Leaves the final speed.
    pub fn finish(&self) {
        finish(&self.0, Some(self.0.message()));
    }
}

impl Drop for TransferProgress {
    fn drop(&mut self) {
        abandon(&self.0);
    }
}

/// Removes the line of a step that ended early.
fn abandon(line: &ProgressBar) {
    if !line.is_finished() {
        line.finish_and_clear();
    }
}

/// Marks a step as done, or removes it if it came to nothing.
pub fn finish(line: &ProgressBar, result: Option<String>) {
    match result {
        Some(result) => {
            let style = line.style().template(LINE);
            line.set_style(style.expect("the template is valid"));
            line.finish_with_message(format!("{:>9}", result.trim_start()));
        }
        None => line.finish_and_clear(),
    }
}

fn time_left(time: Duration) -> String {
    let seconds = time.as_secs() + 1;
    if seconds > 3600 {
        "over an hour left".to_string()
    } else if seconds > 90 {
        format!("{} min left", seconds.div_ceil(60))
    } else {
        format!("{seconds} s left")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::time_left;

    #[test]
    fn time_left_is_rounded_up() {
        assert_eq!(time_left(Duration::ZERO), "1 s left");
        assert_eq!(time_left(Duration::from_millis(5200)), "6 s left");
        assert_eq!(time_left(Duration::from_secs(100)), "2 min left");
        assert_eq!(time_left(Duration::MAX / 2), "over an hour left");
    }
}
