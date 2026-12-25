use std::{
    fmt,
    path::Path,
    time::{Duration, Instant},
};

use indicatif::{ProgressBar, ProgressState, ProgressStyle};
use log::{debug, info, log_enabled, trace, warn, Level};
use russh::{client, Channel, ChannelMsg};
use russh_sftp::client::{error as sftp, RawSftpSession};

use crate::{
    summary::{EchoTestSummary, SpeedTestResult, SpeedTestSummary},
    transfer::{self, Transfer},
    util::Formatter,
};

#[derive(Debug)]
pub enum TestError {
    Ssh(String),
    ChannelClosed,
    InvalidRemotePath,
    NoAnswer(Duration),
    NoEcho(Duration),
    EchoCommandExited {
        status: u32,
        stderr: String,
    },
    EmptyEchoResult,
    NoSftp,
    Transfer {
        action: &'static str,
        path: String,
        reason: String,
    },
}

impl TestError {
    fn transfer(action: &'static str, path: &str, error: &sftp::Error) -> Self {
        let reason = match error {
            // Servers mostly repeat the status here, so don't print both.
            sftp::Error::Status(status) if !status.error_message.is_empty() => {
                status.error_message.clone()
            }
            error => error.to_string(),
        };
        Self::Transfer {
            action,
            path: path.to_string(),
            reason,
        }
    }
}

impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ssh(msg) => write!(f, "{msg}"),
            Self::ChannelClosed => write!(f, "Channel closed unexpectedly"),
            Self::InvalidRemotePath => write!(f, "Invalid remote file path"),
            Self::NoAnswer(timeout) => write!(
                f,
                "No answer from the server within {} seconds",
                timeout.as_secs_f64()
            ),
            Self::NoEcho(timeout) => write!(
                f,
                "No echo came back within {} seconds",
                timeout.as_secs_f64()
            ),
            Self::EchoCommandExited { status, stderr } if stderr.is_empty() => {
                write!(f, "Echo command exited with status {status}")
            }
            Self::EchoCommandExited { status, stderr } => {
                write!(f, "Echo command exited with status {status}:\n{stderr}")
            }
            Self::EmptyEchoResult => write!(f, "Unable to get any echos in given time"),
            Self::NoSftp => write!(f, "The server does not offer SFTP"),
            Self::Transfer {
                action,
                path,
                reason,
            } => write!(f, "Could not {action} {path}: {reason}"),
        }
    }
}

impl std::error::Error for TestError {}

impl From<String> for TestError {
    fn from(value: String) -> Self {
        Self::Ssh(value)
    }
}

/// `count` is the template for how much is done, in the unit of the test.
fn get_progress_bar_style(test_name: &str, count: &str) -> ProgressStyle {
    ProgressStyle::default_bar()
        .template(
            &format!(
                "{name} {{spinner:.green}} [{{elapsed_precise}}] [{{wide_bar:.cyan/blue}}] {count} ({{eta}})",
                name = test_name
            )
        )
        .unwrap()
        .with_key("eta", |state: &ProgressState, w: &mut dyn std::fmt::Write|
            write!(w, "{:.1}s", state.eta().as_secs_f64()).unwrap()
        )
        .progress_chars("#>-")
}

/// The characters to echo, one at a time.
const ECHO_CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// Echoed once before the test and not counted, because the first echo also
/// waits for the remote shell and the echo command to start. A whole word, so
/// that nothing the shell prints on the way is mistaken for it.
const WARM_UP: &[u8] = b"sshpingWarmUp";

/// How much of a failing command's error output to keep, in bytes.
const MAX_STDERR: usize = 1024;

async fn open_channel<H: client::Handler>(
    session: &client::Handle<H>,
    limit: Duration,
) -> Result<Channel<client::Msg>, TestError> {
    tokio::time::timeout(limit, session.channel_open_session())
        .await
        .map_err(|_| TestError::NoAnswer(limit))?
        .map_err(|e| TestError::Ssh(e.to_string()))
}

/// A remote command that sends back everything it is sent.
struct EchoChannel {
    channel: Channel<client::Msg>,
    received: Vec<u8>,
    /// What the command printed on stderr, to explain why it exited.
    stderr: Vec<u8>,
    timeout: Duration,
}

impl EchoChannel {
    async fn open<H: client::Handler>(
        session: &client::Handle<H>,
        command: &str,
        timeout: Duration,
    ) -> Result<Self, TestError> {
        let channel = open_channel(session, timeout).await?;
        // Use exec mode (no PTY line discipline/noise).
        channel
            .exec(false, command)
            .await
            .map_err(|e| TestError::Ssh(e.to_string()))?;
        Ok(Self {
            channel,
            received: Vec::new(),
            stderr: Vec::new(),
            timeout,
        })
    }

    /// Sends `bytes` and returns how long they took to come back.
    async fn round_trip(&mut self, bytes: &[u8]) -> Result<Duration, TestError> {
        let limit = self.timeout;
        let start = Instant::now();
        let echo = async {
            // This waits as well, for the server to allow the data.
            self.channel
                .data(bytes)
                .await
                .map_err(|e| TestError::Ssh(e.to_string()))?;
            self.wait_for(bytes).await
        };
        tokio::time::timeout(limit, echo)
            .await
            .map_err(|_| TestError::NoEcho(limit))??;
        Ok(start.elapsed())
    }

    /// Waits for `bytes`, skipping anything else the remote side prints.
    async fn wait_for(&mut self, bytes: &[u8]) -> Result<(), TestError> {
        loop {
            if let Some(end) = end_of(&self.received, bytes) {
                self.received.drain(..end);
                return Ok(());
            }
            // Only the last few bytes can still turn out to start an echo.
            let stale = self.received.len().saturating_sub(bytes.len() - 1);
            self.received.drain(..stale);

            match self.channel.wait().await {
                Some(ChannelMsg::Data { data }) => self.received.extend_from_slice(&data),
                Some(ChannelMsg::ExtendedData { data, .. }) => {
                    self.stderr.extend_from_slice(&data);
                    self.stderr.truncate(MAX_STDERR);
                }
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    return Err(TestError::EchoCommandExited {
                        status: exit_status,
                        stderr: String::from_utf8_lossy(&self.stderr).trim().to_string(),
                    });
                }
                Some(ChannelMsg::Close) | None => return Err(TestError::ChannelClosed),
                // Including Eof: the exit status is still to come.
                Some(_) => {}
            }
        }
    }
}

/// Where the first occurrence of `needle` in `haystack` ends.
fn end_of(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|start| start + needle.len())
}

/// Adds the time of each echo to `latencies`, which keeps the ones so far if
/// the test ends early.
pub async fn run_echo_test<H: client::Handler>(
    session: &client::Handle<H>,
    echo_cmd: &str,
    char_count: usize,
    time_limit: Option<f64>,
    timeout: f64,
    latencies: &mut Vec<u128>,
) -> Result<(), TestError> {
    info!("Running echo latency test");
    debug!("Running echo test with command: {echo_cmd:?}");
    debug!("Number of characters to echo: {char_count:?}");
    debug!("Time limit for echo: {time_limit:?} seconds");

    trace!("Starting the echo command");
    let mut echo = EchoChannel::open(session, echo_cmd, Duration::from_secs_f64(timeout)).await?;
    echo.round_trip(WARM_UP).await?;

    trace!("Testing echo latency");
    let progress_bar = ProgressBar::new(char_count as u64);
    progress_bar.set_style(get_progress_bar_style("Echo test", "{pos}/{len}"));
    let measurement = async {
        for char in ECHO_CHARS.chunks(1).cycle().take(char_count) {
            latencies.push(echo.round_trip(char).await?.as_nanos());
            progress_bar.inc(1);
        }
        Ok::<_, TestError>(())
    };
    if let Some(limit) = time_limit {
        // Running out of time is not an error: the echoes so far count.
        tokio::time::timeout(Duration::from_secs_f64(limit), measurement)
            .await
            .unwrap_or(Ok(()))?;
    } else {
        measurement.await?;
    }
    if latencies.is_empty() {
        return Err(TestError::EmptyEchoResult);
    }
    Ok(())
}

/// Calculates the latency statistics, if there was any echo.
pub fn summarize_echo_test(
    mut latencies: Vec<u128>,
    char_count: usize,
    formatter: &Formatter,
) -> Option<EchoTestSummary> {
    latencies.sort_unstable();
    let result = EchoTestSummary::from_latencies(&latencies, formatter)?;
    if result.char_sent < 20 {
        warn!("Insufficient data points for accurate latency measurement");
    }

    if log_enabled!(Level::Info) {
        let p1_latency = Duration::from_nanos(
            latencies
                .iter()
                .rev()
                .nth(result.char_sent / 100)
                .unwrap()
                .to_owned() as u64,
        );
        let p5_latency = Duration::from_nanos(
            latencies
                .iter()
                .rev()
                .nth(result.char_sent / 20)
                .unwrap()
                .to_owned() as u64,
        );
        let p10_latency = Duration::from_nanos(
            latencies
                .iter()
                .rev()
                .nth(result.char_sent / 10)
                .unwrap()
                .to_owned() as u64,
        );
        info!(
            "Sent {}/{char_count}, Latency:\n\tMean:\t{}\n\tStd:\t{}\n\tMin:\t{}\n\tMedian:\t{}\n\tMax:\t{}\n\t1% High:\t{}\n\t5% High:\t{}\n\t10% High:\t{}",
            result.char_sent,
            result.avg_latency,
            result.std_latency,
            result.min_latency,
            result.med_latency,
            result.max_latency,
            formatter.format_duration(p1_latency),
            formatter.format_duration(p5_latency),
            formatter.format_duration(p10_latency)
        );
    }
    Some(result)
}

async fn open_sftp<H: client::Handler>(
    session: &client::Handle<H>,
    timeout: f64,
) -> Result<RawSftpSession, TestError> {
    trace!("Establishing SFTP channel");
    let limit = Duration::from_secs_f64(timeout);
    let mut channel = open_channel(session, limit).await?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;
    let reply = async {
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Failure) => return Err(TestError::NoSftp),
                Some(ChannelMsg::Close) | None => return Err(TestError::ChannelClosed),
                Some(_) => {}
            }
        }
    };
    tokio::time::timeout(limit, reply)
        .await
        .map_err(|_| TestError::NoAnswer(limit))??;
    let sftp = RawSftpSession::new(channel.into_stream());
    sftp.set_timeout(timeout.ceil() as u64);
    match sftp.init().await {
        Ok(_) => Ok(sftp),
        Err(sftp::Error::Timeout) => Err(TestError::NoAnswer(limit)),
        // The request was granted, but the program behind it is missing.
        Err(_) => Err(TestError::NoSftp),
    }
}

/// In decimal units, like the results.
const TRANSFER_COUNT: &str = "{decimal_bytes}/{decimal_total_bytes}";

/// What the speed test has moved so far.
#[derive(Default)]
pub struct Transfers {
    upload: Option<Transfer>,
    download: Option<Transfer>,
}

/// Keeps `transfers` up to date, also with how far one got if the test ends
/// early.
pub async fn run_speed_test<H: client::Handler>(
    session: &client::Handle<H>,
    size: u64,
    chunk_size: u64,
    remote_file: &Path,
    timeout: f64,
    transfers: &mut Transfers,
) -> Result<(), TestError> {
    info!("Running speed test");
    debug!("Running speed test with file size: {size} bytes");
    debug!("Remote file path: {remote_file:?}");

    let remote_path = remote_file.to_str().ok_or(TestError::InvalidRemotePath)?;
    let sftp = open_sftp(session, timeout).await?;

    info!("Running upload speed test");
    let progress_bar = ProgressBar::new(size);
    progress_bar.set_style(get_progress_bar_style("Upload test", TRANSFER_COUNT));
    transfer::upload(&sftp, remote_path, size, chunk_size, |so_far| {
        transfers.upload = Some(so_far);
        progress_bar.set_position(so_far.bytes);
    })
    .await
    .map_err(|e| TestError::transfer("upload to", remote_path, &e))?;
    progress_bar.finish_and_clear();

    info!("Running download speed test");
    let progress_bar = ProgressBar::new(size);
    progress_bar.set_style(get_progress_bar_style("Download test", TRANSFER_COUNT));
    transfer::download(&sftp, remote_path, size, chunk_size, |so_far| {
        transfers.download = Some(so_far);
        progress_bar.set_position(so_far.bytes);
    })
    .await
    .map_err(|e| TestError::transfer("download", remote_path, &e))
}

/// Calculates the speeds, if anything was moved.
pub fn summarize_speed_test(
    transfers: &Transfers,
    formatter: &Formatter,
) -> Option<SpeedTestSummary> {
    let result =
        |transfer: Transfer| SpeedTestResult::new(transfer.bytes, transfer.elapsed, formatter);
    let summary = SpeedTestSummary {
        upload: transfers.upload.map(result),
        download: transfers.download.map(result),
    };
    for (action, result) in [("Sent", &summary.upload), ("Received", &summary.download)] {
        if let Some(SpeedTestResult { size, time, speed }) = result {
            info!("{action} {size}, Time Elapsed: {time}, Average Speed: {speed}");
        }
    }
    (summary.upload.is_some() || summary.download.is_some()).then_some(summary)
}

#[cfg(test)]
mod unit_tests {
    use super::{end_of, WARM_UP};

    #[test]
    fn echoes_are_found_behind_shell_output() {
        assert_eq!(end_of(b"a", b"a"), Some(1));
        assert_eq!(end_of(b"Welcome!\nsshpingWarmUp", WARM_UP), Some(22));
        assert_eq!(end_of(b"sshping", WARM_UP), None);
        assert_eq!(end_of(b"", b"a"), None);
    }
}
