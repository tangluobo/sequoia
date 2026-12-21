use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(crate) struct Rate {
    sample: Option<(Instant, u64)>,
    bytes_per_second: u64,
}

impl Rate {
    pub(crate) fn update(&mut self, ctx: &egui::Context, transferred: u64) -> u64 {
        ctx.request_repaint_after(REFRESH);
        self.sample(Instant::now(), transferred)
    }

    fn sample(&mut self, now: Instant, transferred: u64) -> u64 {
        if let Some((last, bytes)) = self.sample {
            let elapsed = now.duration_since(last);
            if transferred < bytes {
                self.sample = Some((now, transferred));
                self.bytes_per_second = 0;
            } else if elapsed >= REFRESH {
                self.sample = Some((now, transferred));
                self.bytes_per_second =
                    ((transferred - bytes) as f64 / elapsed.as_secs_f64()) as u64;
            }
        } else {
            self.sample = Some((now, transferred));
        }
        self.bytes_per_second
    }
}

pub(super) fn detail(transferred: u64, total: Option<u64>, speed: u64) -> String {
    let rate = format!("{}/s", bytes(speed));
    match total {
        Some(total) if total > 0 => {
            let percent = transferred.min(total) as f64 * 100. / total as f64;
            format!(
                "{percent:.1}% · {} / {} · {rate}",
                bytes(transferred),
                bytes(total)
            )
        }
        _ => format!("{} · {rate}", bytes(transferred)),
    }
}

pub(super) fn bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024. * 1024. * 1024.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_rate_updates_with_payload_and_returns_to_zero_when_stalled() {
        let start = Instant::now();
        let mut rate = Rate::default();
        assert_eq!(rate.sample(start, 0), 0);
        assert_eq!(rate.sample(start + REFRESH, 1024), 4096);
        assert_eq!(
            detail(1024, Some(4096), 4096),
            "25.0% · 1.0 KB / 4.0 KB · 4.0 KB/s"
        );
        assert_eq!(rate.sample(start + REFRESH * 2, 1024), 0);
        assert_eq!(rate.sample(start + REFRESH * 3, 0), 0);
    }
}
