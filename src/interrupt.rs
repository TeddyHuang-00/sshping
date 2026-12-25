//! Lets Ctrl-C end the tests without losing what they measured.

use std::{future::Future, process, time::Duration};

use tokio::{signal, sync::watch, time::sleep};

/// The status that shells report for a program ended by Ctrl-C.
pub const EXIT_STATUS: u8 = 130;

/// A signal this soon after the first is the same Ctrl-C. Programs like
/// `timeout` send it to the process and then to its group.
const SAME: Duration = Duration::from_millis(300);

pub struct Interrupt(watch::Receiver<bool>);

impl Interrupt {
    /// From here on, the first Ctrl-C ends the tests and a second one the
    /// program.
    pub fn listen() -> Self {
        let (sender, receiver) = watch::channel(false);
        tokio::spawn(async move {
            if signal::ctrl_c().await.is_ok() {
                sender.send_replace(true);
                sleep(SAME).await;
                if signal::ctrl_c().await.is_ok() {
                    process::exit(EXIT_STATUS.into());
                }
            }
        });
        Self(receiver)
    }

    pub fn happened(&self) -> bool {
        *self.0.borrow()
    }

    /// Runs `test` to its end, or returns `None` as soon as Ctrl-C is pressed.
    pub async fn or<T>(&mut self, test: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            Ok(_) = self.0.wait_for(|pressed| *pressed) => None,
            result = test => Some(result),
        }
    }
}
