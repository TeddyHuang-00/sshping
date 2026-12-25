//! A screen that follows the latency until the user has seen enough.

use std::{
    future::Future,
    io::{self, IsTerminal},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        canvas::{Canvas, Line as Stroke},
        Paragraph,
    },
    DefaultTerminal, Frame,
};
use russh::client;
use tokio::sync::{mpsc, watch};

use crate::{
    cli::Options,
    progress::Progress,
    summary::Latencies,
    tests::{run_speed_test, EchoChannel, TestError, Transfers, ECHO_CHARS},
    transfer::Transfer,
    units::{Scale, Style as Units},
};

/// Wait this long from one echo to the next, unless the echo itself takes
/// longer.
const INTERVAL: Duration = Duration::from_millis(100);

/// How far back the chart goes.
const HISTORY: Duration = Duration::from_secs(300);

/// Say so if there was no echo for this long.
const SILENCE: Duration = Duration::from_secs(2);

/// Wait this long for an echo before giving up, since a connection can recover.
const PATIENCE: Duration = Duration::from_secs(120);

const REDRAW: Duration = Duration::from_millis(100);

/// What there is to show.
pub struct State {
    host: String,
    size: u64,
    pub latencies: Latencies,
    /// When each echo came back.
    times: Vec<Instant>,
    /// How long the echo test was running, except for the time since `resumed`.
    ran: Duration,
    resumed: Option<Instant>,
    paused: bool,
    testing_speed: bool,
    pub transfers: Transfers,
    error: Option<String>,
}

impl State {
    pub fn new(host: &str, size: u64) -> Self {
        Self {
            host: host.to_string(),
            size,
            latencies: Latencies::default(),
            times: Vec::new(),
            ran: Duration::ZERO,
            resumed: Some(Instant::now()),
            paused: false,
            testing_speed: false,
            transfers: Transfers::default(),
            error: None,
        }
    }

    /// Echoes would only wait behind the data of a speed test.
    const fn pinging(&self) -> bool {
        !self.paused && !self.testing_speed
    }

    /// Stops or restarts the clock after `paused` or `testing_speed` changed.
    fn update_clock(&mut self) {
        if self.pinging() {
            self.resumed.get_or_insert_with(Instant::now);
        } else if let Some(resumed) = self.resumed.take() {
            self.ran += resumed.elapsed();
        }
    }

    fn running_time(&self) -> Duration {
        self.ran
            + self
                .resumed
                .map_or(Duration::ZERO, |resumed| resumed.elapsed())
    }

    fn add(&mut self, latency: Duration) {
        self.latencies.push(latency);
        self.times.push(Instant::now());
    }

    fn reset(&mut self) {
        self.latencies = Latencies::default();
        self.times.clear();
        self.ran = Duration::ZERO;
        self.resumed = self.pinging().then(Instant::now);
    }
}

#[derive(Debug)]
pub enum WatchError {
    Test(TestError),
    Terminal(io::Error),
}

impl std::fmt::Display for WatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Test(e) => write!(f, "{e}"),
            Self::Terminal(e) => write!(f, "Can't use the terminal: {e}"),
        }
    }
}

impl std::error::Error for WatchError {}

impl From<TestError> for WatchError {
    fn from(error: TestError) -> Self {
        Self::Test(error)
    }
}

impl From<io::Error> for WatchError {
    fn from(error: io::Error) -> Self {
        Self::Terminal(error)
    }
}

/// Whether there is a terminal to show the screen on and to read keys from.
pub fn has_terminal() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

type SpeedTest<'a> = Pin<Box<dyn Future<Output = Result<(), TestError>> + Send + 'a>>;

/// Shows the latency until the user quits. Whatever ends it, `state` has
/// everything that was measured.
pub async fn run<H: client::Handler>(
    session: &client::Handle<H>,
    opts: &Options,
    state: &mut State,
) -> Result<(), WatchError> {
    let limit = Duration::from_secs_f64(opts.ssh_timeout);
    let mut echo = EchoChannel::open(session, &opts.echo_cmd, limit).await?;
    echo.timeout = PATIENCE;
    let (pinging, may_ping) = watch::channel(true);
    let mut echoes = ping(echo, may_ping);

    let mut screen = Screen::open()?;
    let mut keys = Keys::listen();
    let mut redraw = tokio::time::interval(REDRAW);
    let transfers = watch::Sender::new(Transfers::default());
    let hidden = Progress::hidden();
    let mut speed_test: Option<SpeedTest> = None;

    state.reset();
    loop {
        tokio::select! {
            _ = redraw.tick() => {}
            echo = echoes.recv() => match echo {
                Some(Ok(latency)) => {
                    state.add(latency);
                    continue;
                }
                Some(Err(e)) => return Err(e.into()),
                None => return Err(TestError::ChannelClosed.into()),
            },
            key = keys.0.recv() => match key {
                Some(Key::Quit) => return Ok(()),
                Some(Key::Pause) => state.paused = !state.paused,
                Some(Key::Reset) => state.reset(),
                Some(Key::SpeedTest) if speed_test.is_some() => speed_test = None,
                Some(Key::SpeedTest) => {
                    state.error = None;
                    transfers.send_replace(Transfers::default());
                    speed_test = Some(Box::pin(run_speed_test(
                        session,
                        opts.size,
                        opts.chunk_size,
                        &opts.remote_file,
                        opts.ssh_timeout,
                        &hidden,
                        &transfers,
                    )));
                }
                Some(Key::Redraw) => {}
                None => return Err(io::Error::other("no more keys to read").into()),
            },
            result = running(&mut speed_test) => {
                speed_test = None;
                state.error = result.err().map(|e| e.to_string());
            }
        }
        state.testing_speed = speed_test.is_some();
        state.transfers = *transfers.borrow();
        state.update_clock();
        pinging.send_if_modified(|pinging| {
            std::mem::replace(pinging, state.pinging()) != state.pinging()
        });
        screen.0.draw(|frame| draw(frame, state))?;
    }
}

/// Waits for the speed test, or forever if there is none.
async fn running(speed_test: &mut Option<SpeedTest<'_>>) -> Result<(), TestError> {
    match speed_test {
        Some(speed_test) => speed_test.await,
        None => std::future::pending().await,
    }
}

/// Keeps echoing while it may. This happens in a task of its own, so that
/// nothing else gets in the way of the measurement.
fn ping(
    mut echo: EchoChannel,
    mut may_ping: watch::Receiver<bool>,
) -> mpsc::UnboundedReceiver<Result<Duration, TestError>> {
    let (sender, receiver) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        for char in ECHO_CHARS.chunks(1).cycle() {
            if may_ping.wait_for(|may| *may).await.is_err() {
                return;
            }
            let start = tokio::time::Instant::now();
            let latency = echo.round_trip(char).await;
            let failed = latency.is_err();
            if sender.send(latency).is_err() || failed {
                return;
            }
            tokio::time::sleep_until(start + INTERVAL).await;
        }
    });
    receiver
}

/// The terminal, which gets its old content back in the end.
struct Screen(DefaultTerminal);

impl Screen {
    fn open() -> io::Result<Self> {
        ratatui::try_init().map(Self)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

enum Key {
    Quit,
    Pause,
    Reset,
    SpeedTest,
    /// Nothing to do, but the window may have another size.
    Redraw,
}

impl Key {
    fn from_event(event: &Event) -> Option<Self> {
        let key = match event {
            Event::Resize(..) => return Some(Self::Redraw),
            // Windows also reports when a key is let go.
            Event::Key(key) if key.kind == KeyEventKind::Press => key,
            _ => return None,
        };
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Self::Quit),
            KeyCode::Char('q') | KeyCode::Esc => Some(Self::Quit),
            KeyCode::Char('p' | ' ') => Some(Self::Pause),
            KeyCode::Char('r') => Some(Self::Reset),
            KeyCode::Char('s') => Some(Self::SpeedTest),
            _ => None,
        }
    }
}

/// Reads keys in a thread, because that blocks, until it is dropped.
struct Keys(
    mpsc::UnboundedReceiver<Key>,
    Arc<AtomicBool>,
    Option<JoinHandle<()>>,
);

impl Keys {
    fn listen() -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        let done = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&done);
        let thread = thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match event::poll(REDRAW) {
                    Ok(false) => continue,
                    Ok(true) => {}
                    Err(_) => return,
                }
                let Ok(event) = event::read() else { return };
                if let Some(key) = Key::from_event(&event)
                    && sender.send(key).is_err()
                {
                    return;
                }
            }
        });
        Self(receiver, done, Some(thread))
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        self.1.store(true, Ordering::Relaxed);
        if let Some(thread) = self.2.take() {
            // It may not take keys that are meant for whatever comes next.
            let _ = thread.join();
        }
    }
}

const PLAIN: Color = Color::Cyan;
const SLOW: Color = Color::Yellow;

/// Echoes slower than this many medians stand out.
const SLOW_FACTOR: f64 = 2.0;

fn draw(frame: &mut Frame, state: &State) {
    let lower = if frame.area().height < 18 { 0 } else { 7 };
    let [head, _, numbers, _, caption, chart, axis, _, lower, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(lower),
        Constraint::Length(1),
    ])
    .horizontal_margin(1)
    .areas(frame.area());

    draw_head(frame, head, state);
    let latencies = &state.latencies;
    if latencies.is_empty() {
        frame.render_widget(Line::from("waiting for the first echo").dim(), numbers);
    } else {
        let scale = Units::Fitting.time_scale(latencies.median());
        draw_numbers(frame, numbers, latencies, scale);
        draw_chart(frame, [caption, chart, axis], state, scale);
        let [left, right] =
            Layout::horizontal([Constraint::Fill(5), Constraint::Fill(4)]).areas(lower);
        draw_distribution(frame, left, latencies, scale);
        draw_transfers(frame, right, state);
    }

    let pause = if state.paused { "resume" } else { "pause" };
    let speed = if state.testing_speed {
        "stop the speed test"
    } else {
        "speed test"
    };
    let help = format!("q quit   p {pause}   r reset   s {speed}");
    frame.render_widget(Line::from(help).dim(), keys);
}

fn draw_head(frame: &mut Frame, area: Rect, state: &State) {
    let silence = state
        .times
        .last()
        .map(Instant::elapsed)
        .zip(state.resumed.map(|resumed| resumed.elapsed()))
        .map_or(Duration::ZERO, |(echo, resumed)| echo.min(resumed));
    let status = if state.paused {
        "paused".fg(SLOW)
    } else if state.testing_speed {
        "testing the speed".fg(SLOW)
    } else if silence > SILENCE {
        format!("no echo for {} s", silence.as_secs()).fg(SLOW)
    } else {
        let count = state.latencies.count();
        format!("{count} echoes in {}", rough(state.running_time())).dim()
    };
    let width = status.width() as u16;
    let [host, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(width + 2)]).areas(area);
    frame.render_widget(Line::from(state.host.as_str()).bold(), host);
    frame.render_widget(Line::from(status).right_aligned(), right);
}

fn draw_numbers(frame: &mut Frame, area: Rect, latencies: &Latencies, scale: Scale) {
    let mut line = vec![
        format!("{} {}", scale.time(latencies.last()), scale.unit)
            .fg(PLAIN)
            .bold(),
        " now".dim(),
    ];
    for (name, time) in [
        ("median", latencies.median()),
        ("p95", latencies.percentile(95)),
        ("p99", latencies.percentile(99)),
        ("max", latencies.max()),
        ("jitter", latencies.jitter()),
    ] {
        line.push(format!("   {name} ").dim());
        line.push(scale.time(time).into());
    }
    frame.render_widget(Line::from(line), area);
}

/// The slowest and the quickest echo of each moment, joined by a line.
fn draw_chart(frame: &mut Frame, [caption, chart, axis]: [Rect; 3], state: &State, scale: Scale) {
    let samples = state.latencies.samples();
    let median = state.latencies.median().as_nanos() as f64;
    let now = Instant::now();
    let shown = state
        .times
        .first()
        .map_or(Duration::ZERO, |first| now - *first)
        .clamp(Duration::from_secs(10), HISTORY);

    let [labels, plot] =
        Layout::horizontal([Constraint::Length(7), Constraint::Min(1)]).areas(chart);
    if plot.is_empty() {
        return;
    }
    // A character of the chart is two dots wide
    let mut columns: Vec<Option<(f64, f64)>> = vec![None; usize::from(plot.width) * 2];
    let from = state.times.partition_point(|time| now - *time > shown);
    for (time, latency) in state.times[from..].iter().zip(&samples[from..]) {
        let position = 1.0 - (now - *time).as_secs_f64() / shown.as_secs_f64();
        let last = columns.len() - 1;
        let column = &mut columns[((position * last as f64) as usize).min(last)];
        let latency = latency.as_nanos() as f64;
        let (low, high) = column.unwrap_or((latency, latency));
        *column = Some((low.min(latency), high.max(latency)));
    }
    let highest = columns.iter().flatten().fold(0.0, |a: f64, b| a.max(b.1));
    let step = nice_step(highest / 4.0);
    let top = (highest / step).ceil().max(1.0) * step;

    frame.render_widget(
        Line::from(vec![
            format!("echo latency in {}", scale.unit).dim(),
            "   ● ".fg(SLOW),
            "over twice the median".dim(),
        ]),
        caption,
    );
    let bottom = labels.height.saturating_sub(1);
    for (row, value) in [(0, top), (bottom / 2, top / 2.0), (bottom, 0.0)] {
        // The label is for the middle of the row, which is what a reader
        // expects
        let value = if row == 0 || row == bottom {
            value
        } else {
            top * (1.0 - (f64::from(row) + 0.5) / f64::from(labels.height))
        };
        let area = Rect {
            y: labels.y + row,
            height: 1,
            ..labels
        };
        let label = format!("{:>5} ┤", scale.number(value));
        frame.render_widget(Line::from(label).dim(), area);
    }
    let bounds = [0.0, columns.len() as f64 - 1.0];
    let canvas = Canvas::default()
        .marker(Marker::Braille)
        .x_bounds(bounds)
        .y_bounds([0.0, top])
        .paint(|context| {
            for (x, column) in columns.iter().enumerate() {
                if let Some((low, high)) = *column {
                    let x = x as f64;
                    let slow = high > SLOW_FACTOR * median;
                    let color = if slow { SLOW } else { PLAIN };
                    context.draw(&Stroke::new(x, low, x, high, color));
                }
            }
        });
    frame.render_widget(canvas, plot);

    let [_, axis] = Layout::horizontal([Constraint::Length(7), Constraint::Min(1)]).areas(axis);
    frame.render_widget(Line::from(format!("{} ago", rough(shown))).dim(), axis);
    frame.render_widget(Line::from("now").right_aligned().dim(), axis);
}

fn draw_distribution(frame: &mut Frame, area: Rect, latencies: &Latencies, scale: Scale) {
    const BINS: usize = 6;
    let quickest = latencies.min().as_nanos() as f64;
    let most = latencies.percentile(95).as_nanos() as f64;
    let step = nice_step((most - quickest) / (BINS - 2) as f64);
    let start = (quickest / step).floor() * step;

    let mut lines = vec![Line::from("distribution").dim()];
    let room = usize::from(area.width).saturating_sub(23);
    let mut below = latencies.count_below(Duration::from_nanos(start as u64));
    for bin in 0..BINS {
        let from = step.mul_add(bin as f64, start);
        let to = from + step;
        let (label, end) = if bin + 1 < BINS {
            let label = format!("{:>5}–{:<5}", scale.number(from), scale.number(to));
            (
                label,
                latencies.count_below(Duration::from_nanos(to as u64)),
            )
        } else {
            (
                format!("{:>5}+     ", scale.number(from)),
                latencies.count(),
            )
        };
        let share = (end - below) as f64 / latencies.count() as f64;
        below = end;
        let bar = "█".repeat((share * room as f64).round() as usize);
        lines.push(Line::from(vec![
            format!("{label} ").dim(),
            Span::styled(bar, Style::new().fg(PLAIN)),
            format!(" {:.1}%", share * 100.0).into(),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_transfers(frame: &mut Frame, area: Rect, state: &State) {
    let Transfers { upload, download } = state.transfers;
    let mut lines = vec![Line::from("speed test").dim()];
    let line = |name: &str, transfer: Transfer| {
        let speed = Units::Fitting.bytes(transfer.bytes_per_second());
        let mut line = format!("{name:<8} {:>9}", speed + "/s");
        if transfer.bytes < state.size {
            line += &format!("  {}%", transfer.bytes * 100 / state.size);
        }
        Line::from(line)
    };
    lines.extend(upload.map(|transfer| line("upload", transfer)));
    lines.extend(download.map(|transfer| line("download", transfer)));
    if let Some(error) = &state.error {
        lines.push(Line::from(error.as_str()).fg(Color::Red));
    } else if upload.is_none() && !state.testing_speed {
        lines.push(Line::from("press s to start one").dim());
    }
    let paragraph = Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: true });
    frame.render_widget(paragraph, area);
}

/// Rounds up to 1, 2, or 5 of some power of ten.
fn nice_step(step: f64) -> f64 {
    let step = step.max(1.0);
    let magnitude = 10_f64.powf(step.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * magnitude)
        .find(|nice| *nice >= step * 0.999)
        .unwrap_or(10.0 * magnitude)
}

fn rough(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
    }
}

#[cfg(test)]
mod unit_tests {
    use std::time::Duration;

    use ratatui::{backend::TestBackend, Terminal};

    use super::{draw, nice_step, rough, State};
    use crate::transfer::Transfer;

    fn screen(state: &State, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, state)).unwrap();
        terminal.backend().to_string()
    }

    fn state(echoes: usize) -> State {
        let mut state = State::new("alice@devbox:22", 8_000_000);
        for i in 0..echoes {
            let slow = i % 50 == 49;
            state.add(Duration::from_millis(if slow { 120 } else { 45 }));
        }
        state
    }

    #[test]
    fn screen_shows_the_statistics() {
        let mut state = state(100);
        state.transfers.upload = Some(Transfer {
            bytes: 4_000_000,
            elapsed: Duration::from_secs(1),
        });
        let screen = screen(&state, 90, 24);
        for text in [
            "alice@devbox:22",
            "100 echoes",
            "median 45.0",
            "p99 120",
            "98.0%",
            "4.00 MB/s  50%",
            "q quit",
        ] {
            assert!(screen.contains(text), "{text} is missing:\n{screen}");
        }
    }

    #[test]
    fn screen_fits_any_size() {
        for (width, height) in [(1, 1), (10, 3), (30, 10), (80, 17), (300, 100)] {
            screen(&state(0), width, height);
            screen(&state(1), width, height);
            screen(&state(500), width, height);
        }
    }

    #[test]
    fn reset_starts_over() {
        let mut state = state(10);
        state.reset();
        assert!(state.latencies.is_empty());
        assert!(screen(&state, 80, 24).contains("waiting for the first echo"));
    }

    #[test]
    fn steps_are_easy_to_read() {
        assert!((nice_step(34.0) - 50.0).abs() < 1e-9);
        assert!((nice_step(1.1e6) - 2e6).abs() < 1e-3);
        assert!((nice_step(0.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn times_are_rough() {
        assert_eq!(rough(Duration::from_millis(59_900)), "59 s");
        assert_eq!(rough(Duration::from_secs(125)), "2 min 5 s");
        assert_eq!(rough(Duration::from_secs(7_300)), "2 h 1 min");
    }
}
