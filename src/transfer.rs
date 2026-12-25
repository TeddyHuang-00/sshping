//! Moves a file over SFTP at the pace of the link.
//!
//! Requests go out ahead of the answers to earlier ones, as they do in scp and
//! sftp, or each would cost a round trip. How far ahead depends on the link:
//! too little leaves a long one idle, and too much piles up on a slow one until
//! the answers are overdue.

use std::{
    future::Future,
    time::{Duration, Instant},
};

use futures_util::{stream::FuturesUnordered, StreamExt};
use russh_sftp::{
    client::{error::Error, RawSftpSession},
    protocol::{FileAttributes, OpenFlags},
};

/// The most bytes that every SFTP server takes in one request.
const MAX_BLOCK: u64 = 32 * 1024;

/// The random data to upload is this long, and repeats after that.
const PATTERN: u64 = 1024 * 1024;

/// Bytes that arrived at the other end, and how long that took.
#[derive(Clone, Copy, Debug, Default)]
pub struct Transfer {
    pub bytes: u64,
    pub elapsed: Duration,
}

impl Transfer {
    pub fn bytes_per_second(&self) -> u64 {
        (u128::from(self.bytes) * 1_000_000_000)
            .checked_div(self.elapsed.as_nanos())
            .unwrap_or_default() as u64
    }
}

/// Writes `size` bytes to `path`, reporting after each block the server has
/// confirmed.
pub async fn upload(
    sftp: &RawSftpSession,
    path: &str,
    size: u64,
    block: u64,
    confirmed: impl FnMut(Transfer),
) -> Result<(), Error> {
    let block = block.min(MAX_BLOCK);
    let mut pattern = vec![0_u8; (size.min(PATTERN) + block) as usize];
    rand::fill(&mut pattern);

    let flags = OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE;
    let file = sftp.open(path, flags, FileAttributes::empty()).await?;
    let write = |offset: u64, len: u64| {
        let data = &pattern[(offset % PATTERN) as usize..][..len as usize];
        let written = sftp.write_nowait(&file.handle, offset, data);
        async move { written?.await.map(drop) }
    };
    run(size, block, write, confirmed).await?;
    sftp.close(file.handle).await.map(drop)
}

/// Reads the first `size` bytes of `path`, reporting after each block received.
pub async fn download(
    sftp: &RawSftpSession,
    path: &str,
    size: u64,
    block: u64,
    received: impl FnMut(Transfer),
) -> Result<(), Error> {
    let block = block.min(MAX_BLOCK);
    let file = sftp
        .open(path, OpenFlags::READ, FileAttributes::empty())
        .await?;
    let handle = &file.handle;
    let read = |offset: u64, len: u64| async move {
        let mut done = 0;
        // A server may answer with less than it was asked for.
        while done < len {
            let part = sftp
                .read(handle.clone(), offset + done, (len - done) as u32)
                .await?;
            if part.data.is_empty() {
                return Err(Error::UnexpectedBehavior("empty read".to_string()));
            }
            done += part.data.len() as u64;
        }
        Ok(())
    };
    run(size, block, read, received).await?;
    sftp.close(file.handle).await.map(drop)
}

/// Covers `size` bytes with one request per block, keeping as many of them in
/// flight as the link takes without queueing.
async fn run<F>(
    size: u64,
    block: u64,
    request: impl Fn(u64, u64) -> F,
    mut progress: impl FnMut(Transfer),
) -> Result<(), Error>
where
    F: Future<Output = Result<(), Error>>,
{
    let mut window = Window::default();
    let mut in_flight = FuturesUnordered::new();
    let (mut next, mut bytes) = (0, 0);
    let start = Instant::now();
    while bytes < size {
        while next < size && in_flight.len() < window.size {
            let len = block.min(size - next);
            let sent = Instant::now();
            let answer = request(next, len);
            in_flight.push(async move { answer.await.map(|()| (len, sent.elapsed())) });
            next += len;
        }
        if let Some(answer) = in_flight.next().await {
            let (len, latency) = answer?;
            window.answered_after(latency);
            bytes += len;
            progress(Transfer {
                bytes,
                elapsed: start.elapsed(),
            });
        }
    }
    Ok(())
}

/// How many requests to keep in flight.
#[derive(Debug)]
struct Window {
    size: usize,
    /// The quickest answer so far, taken as the time without any queueing.
    fastest: Duration,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            size: Self::MIN,
            fastest: Duration::MAX,
        }
    }
}

impl Window {
    const MIN: usize = 2;
    /// With full blocks 2 MiB, as much as OpenSSH lets a peer send ahead.
    const MAX: usize = 64;
    /// Grow while requests wait for less than this behind earlier ones, and
    /// shrink once they wait for twice as long.
    const QUEUE: Duration = Duration::from_millis(250);

    fn answered_after(&mut self, latency: Duration) {
        self.fastest = self.fastest.min(latency);
        let queued = latency - self.fastest;
        if queued < Self::QUEUE {
            self.size = (self.size + 1).min(Self::MAX);
        } else if queued > 2 * Self::QUEUE {
            self.size = (self.size - 1).max(Self::MIN);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, future::ready, time::Duration};

    use russh_sftp::client::error::Error;

    use super::{run, Transfer, Window};

    /// The window after `answers` on a link that takes `round_trip` plus
    /// `per_block` for every block in flight.
    fn window_on(round_trip: Duration, per_block: Duration, answers: usize) -> usize {
        let mut window = Window::default();
        for _ in 0..answers {
            window.answered_after(round_trip + per_block * window.size as u32);
        }
        window.size
    }

    #[test]
    fn speed_handles_any_duration() {
        let speed = |nanos| {
            let elapsed = Duration::from_nanos(nanos);
            let bytes = 1024;
            Transfer { bytes, elapsed }.bytes_per_second()
        };
        assert_eq!(speed(0), 0);
        assert_eq!(speed(1), 1_024_000_000_000);
    }

    #[test]
    fn window_opens_on_a_long_fast_link() {
        let size = window_on(Duration::from_millis(600), Duration::from_micros(30), 100);
        assert_eq!(size, Window::MAX);
    }

    #[test]
    fn window_stays_small_on_a_slow_link() {
        // 250 KB/s, then 5 KB/s
        let size = window_on(Duration::from_millis(60), Duration::from_millis(131), 500);
        assert!((3..=6).contains(&size), "{size}");
        let size = window_on(Duration::from_millis(60), Duration::from_millis(6500), 500);
        assert!(size <= 3, "{size}");
    }

    #[tokio::test]
    async fn requests_cover_the_file_once() {
        let requests = RefCell::new(Vec::new());
        let mut confirmed = Vec::new();
        run(
            25,
            10,
            |offset, len| {
                requests.borrow_mut().push((offset, len));
                ready(Ok(()))
            },
            |so_far| confirmed.push(so_far.bytes),
        )
        .await
        .unwrap();
        assert_eq!(requests.into_inner(), [(0, 10), (10, 10), (20, 5)]);
        assert_eq!(confirmed.last(), Some(&25));
    }

    #[tokio::test]
    async fn an_error_ends_the_transfer() {
        let mut confirmed = 0;
        let result = run(
            100,
            10,
            |offset, _| {
                ready(if offset < 30 {
                    Ok(())
                } else {
                    Err(Error::Timeout)
                })
            },
            |so_far| confirmed = so_far.bytes,
        )
        .await;
        assert!(matches!(result, Err(Error::Timeout)));
        assert_eq!(confirmed, 30);
    }
}
