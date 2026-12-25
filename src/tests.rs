use std::{
    fmt,
    path::Path,
    time::{Duration, Instant},
};

use indicatif::{ProgressBar, ProgressState, ProgressStyle};
use log::{debug, info, log_enabled, trace, warn, Level};
use rand::{
    distr::{Distribution, Uniform},
    rng,
};
use russh::{client, Channel, ChannelMsg};
use russh_sftp::client::SftpSession;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{
    summary::{EchoTestSummary, SpeedTestResult, SpeedTestSummary},
    util::Formatter,
};

#[derive(Debug)]
pub enum TestError {
    Ssh(String),
    ChannelClosed,
    InvalidRemotePath,
    NoEcho(Duration),
    EchoCommandExited { status: u32, stderr: String },
    EmptyEchoResult,
    EmptyRemoteFile,
    SummaryCreation(String),
}

impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ssh(msg) => write!(f, "{msg}"),
            Self::ChannelClosed => write!(f, "Channel closed unexpectedly"),
            Self::InvalidRemotePath => write!(f, "Invalid remote file path"),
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
            Self::EmptyRemoteFile => write!(f, "Remote file is empty"),
            Self::SummaryCreation(msg) => write!(f, "Failed to summarize test result: {msg}"),
        }
    }
}

impl std::error::Error for TestError {}

impl From<String> for TestError {
    fn from(value: String) -> Self {
        Self::Ssh(value)
    }
}

fn get_progress_bar_style(test_name: &str) -> ProgressStyle {
    ProgressStyle::default_bar()
        .template(
            &format!(
                "{name} {{spinner:.green}} [{{elapsed_precise}}] [{{wide_bar:.cyan/blue}}] {{bytes}}/{{total_bytes}} ({{eta}})",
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
        let channel = session
            .channel_open_session()
            .await
            .map_err(|e| TestError::Ssh(e.to_string()))?;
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
        let start = Instant::now();
        self.channel
            .data(bytes)
            .await
            .map_err(|e| TestError::Ssh(e.to_string()))?;
        tokio::time::timeout(self.timeout, self.wait_for(bytes))
            .await
            .map_err(|_| TestError::NoEcho(self.timeout))??;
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

pub async fn run_echo_test<H: client::Handler>(
    session: &client::Handle<H>,
    echo_cmd: &str,
    char_count: usize,
    time_limit: Option<f64>,
    timeout: f64,
    formatter: &Formatter,
) -> Result<EchoTestSummary, TestError> {
    info!("Running echo latency test");
    debug!("Running echo test with command: {echo_cmd:?}");
    debug!("Number of characters to echo: {char_count:?}");
    debug!("Time limit for echo: {time_limit:?} seconds");

    trace!("Starting the echo command");
    let mut echo = EchoChannel::open(session, echo_cmd, Duration::from_secs_f64(timeout)).await?;
    echo.round_trip(WARM_UP).await?;

    trace!("Testing echo latency");
    let mut latencies = Vec::new();
    let progress_bar = ProgressBar::new(char_count as u64);
    progress_bar.set_style(get_progress_bar_style("Echo test"));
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
    progress_bar.finish_and_clear();

    // Calculate latency statistics
    if latencies.is_empty() {
        return Err(TestError::EmptyEchoResult);
    }
    latencies.sort();
    let result = EchoTestSummary::from_latencies(&latencies, formatter)
        .map_err(TestError::SummaryCreation)?;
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
    Ok(result)
}

async fn run_upload_test<H: client::Handler>(
    session: &client::Handle<H>,
    size: u64,
    chunk_size: u64,
    remote_file: &Path,
    formatter: &Formatter,
) -> Result<SpeedTestResult, TestError> {
    info!("Running upload speed test");

    // Establish SFTP channel
    trace!("Establishing SFTP channel");
    let channel = session
        .channel_open_session()
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;

    // Generate random data to upload in streaming chunks
    trace!("Generating random data in chunks");
    let dist = Uniform::try_from(0..128_u8).unwrap();

    // Open remote file for writing
    let remote_path = remote_file.to_str().ok_or(TestError::InvalidRemotePath)?;
    let mut file = sftp
        .create(remote_path)
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;

    // Preparing logging variables
    let mut total_bytes_sent = 0;
    let mut transfer_time = Duration::ZERO;
    let progress_bar = ProgressBar::new(size);
    progress_bar.set_style(get_progress_bar_style("Upload test"));

    // Starting uploading file
    trace!("Sending file in chunks");
    while total_bytes_sent < size {
        let to_send = chunk_size.min(size - total_bytes_sent) as usize;
        let chunk: Vec<u8> = dist
            .sample_iter(rng())
            .take(to_send)
            .map(|v| (v & 0x3f) + 32)
            .collect();
        let start = Instant::now();
        file.write_all(&chunk)
            .await
            .map_err(|e| TestError::Ssh(e.to_string()))?;
        transfer_time += start.elapsed();
        total_bytes_sent += chunk.len() as u64;
        progress_bar.set_position(total_bytes_sent);
    }
    progress_bar.finish_and_clear();

    // Close the file
    file.shutdown()
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;

    let result = SpeedTestResult::new(total_bytes_sent, transfer_time, formatter);
    info!(
        "Sent {}, Time Elapsed: {}, Average Speed: {}",
        result.size, result.time, result.speed
    );

    Ok(result)
}

async fn run_download_test<H: client::Handler>(
    session: &client::Handle<H>,
    chunk_size: u64,
    remote_file: &Path,
    formatter: &Formatter,
) -> Result<SpeedTestResult, TestError> {
    info!("Running download speed test");

    // Establish SFTP channel
    trace!("Establishing SFTP channel");
    let channel = session
        .channel_open_session()
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;

    // Get file size
    let remote_path = remote_file.to_str().ok_or(TestError::InvalidRemotePath)?;
    let metadata = sftp
        .metadata(remote_path)
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;
    let size = metadata.len();

    if size == 0 {
        return Err(TestError::EmptyRemoteFile);
    }

    // Open remote file for reading
    let mut file = sftp
        .open(remote_path)
        .await
        .map_err(|e| TestError::Ssh(e.to_string()))?;

    // Prepare buffer for downloading
    trace!("Preparing buffer for downloading");
    let mut buffer = vec![0; chunk_size as usize];
    // Preparing logging variables
    let mut total_bytes_recv = 0;
    let mut transfer_time = Duration::ZERO;
    let progress_bar = ProgressBar::new(size);
    progress_bar.set_style(get_progress_bar_style("Download test"));

    // Starting downloading file
    trace!("Receiving file in chunks");
    while size - total_bytes_recv > chunk_size {
        let start = Instant::now();
        file.read_exact(&mut buffer)
            .await
            .map_err(|e| TestError::Ssh(e.to_string()))?;
        transfer_time += start.elapsed();
        total_bytes_recv += chunk_size;
        progress_bar.set_position(total_bytes_recv);
    }
    if size - total_bytes_recv > 0 {
        let mut remaining = vec![0; (size - total_bytes_recv) as usize];
        let start = Instant::now();
        file.read_exact(&mut remaining)
            .await
            .map_err(|e| TestError::Ssh(e.to_string()))?;
        transfer_time += start.elapsed();
        total_bytes_recv += remaining.len() as u64;
        progress_bar.set_position(total_bytes_recv);
    }
    progress_bar.finish_and_clear();

    let result = SpeedTestResult::new(total_bytes_recv, transfer_time, formatter);
    info!(
        "Received {}, Time Elapsed: {}, Average Speed: {}",
        result.size, result.time, result.speed
    );

    Ok(result)
}

pub async fn run_speed_test<H: client::Handler>(
    session: &client::Handle<H>,
    size: u64,
    chunk_size: u64,
    remote_file: &Path,
    formatter: &Formatter,
) -> Result<SpeedTestSummary, TestError> {
    info!("Running speed test");
    debug!(
        "Running speed test with file size: {}",
        formatter.format_size(size)
    );
    debug!("Remote file path: {remote_file:?}");

    let upload_result = run_upload_test(session, size, chunk_size, remote_file, formatter).await?;
    let download_result = run_download_test(session, chunk_size, remote_file, formatter).await?;
    Ok(SpeedTestSummary {
        upload: upload_result,
        download: download_result,
    })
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
