//! A channel-local timer. Background transfers never receive the idle text.
use anyhow::Result;
use std::time::Duration;
use tokio::time::Instant;
use tomato_core::ssh_terminal::{AntiIdle, decode_sequence};

pub(super) struct Timer(Option<TextTimer>);

struct TextTimer {
    data: Vec<u8>,
    interval: Duration,
    deadline: Instant,
    idle_only: bool,
}

impl Timer {
    pub(super) fn new(config: &AntiIdle, shell: bool) -> Result<Self> {
        let timer = match config {
            AntiIdle::Text {
                seconds,
                idle_only,
                sequence,
            } if shell => {
                let interval = Duration::from_secs((*seconds).into());
                Some(TextTimer {
                    data: decode_sequence(sequence)?,
                    interval,
                    deadline: Instant::now() + interval,
                    idle_only: *idle_only,
                })
            }
            _ => None,
        };
        Ok(Self(timer))
    }

    pub(super) async fn wait(&self) {
        match &self.0 {
            Some(timer) => tokio::time::sleep_until(timer.deadline).await,
            None => std::future::pending().await,
        }
    }

    pub(super) fn activity(&mut self) {
        if let Some(timer) = &mut self.0
            && timer.idle_only
        {
            timer.deadline = Instant::now() + timer.interval;
        }
    }

    pub(super) fn tick(&mut self) -> Option<&[u8]> {
        let timer = self.0.as_mut()?;
        timer.deadline = Instant::now() + timer.interval;
        Some(&timer.data)
    }
}
