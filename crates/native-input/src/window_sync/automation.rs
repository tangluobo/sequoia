use super::{HWND, Result, Shortcut, Window, ensure, input};
use std::time::{Duration, Instant};
use tomato_core::window_sync::automation::{MAX_INTERVAL, MIN_INTERVAL, SLOT_COUNT};

pub struct AutomationRule {
    pub key: Shortcut,
    pub every: Duration,
    pub targets: Vec<Window>,
}

pub(super) struct Run {
    rules: Vec<(Instant, AutomationRule)>,
    background: bool,
    sent: u64,
}

impl Run {
    pub(super) fn start(
        rules: Vec<AutomationRule>,
        background: bool,
        now: Instant,
    ) -> Result<Self> {
        ensure!(
            !rules.is_empty() && rules.len() <= SLOT_COUNT,
            "请启用至少一个定时按键"
        );
        ensure!(
            rules.iter().all(|rule| !rule.targets.is_empty()
                && rule.targets.len() <= super::MAX_WINDOWS
                && (MIN_INTERVAL..=MAX_INTERVAL).contains(&rule.every)),
            "定时按键的间隔或目标无效"
        );
        ensure!(
            rules
                .iter()
                .any(|rule| rule.targets.iter().any(Window::live)),
            "没有仍打开的目标窗口"
        );
        Ok(Self {
            rules: rules
                .into_iter()
                .map(|rule| (now + rule.every, rule))
                .collect(),
            background,
            sent: 0,
        })
    }

    pub(super) fn tick(&mut self, now: Instant, foreground: HWND) -> Option<(Option<u64>, bool)> {
        let live_targets = self.rules.iter().flat_map(|(_, rule)| &rule.targets);
        if !live_targets.clone().any(Window::live) {
            return None;
        }
        if !self.background
            && !live_targets
                .clone()
                .any(|target| target.hwnd() == foreground && target.live())
        {
            return Some((None, false));
        }
        let before = self.sent;
        let mut failed = false;
        for (due, rule) in &mut self.rules {
            if now < *due {
                continue;
            }
            // A pause or a suspended computer should never produce a burst of missed presses.
            *due = now + rule.every;
            rule.targets.retain(Window::live);
            for target in &rule.targets {
                if input::send_key(target, rule.key, true).is_ok() {
                    self.sent = self.sent.saturating_add(1);
                } else {
                    failed = true;
                }
            }
        }
        Some(((before != self.sent).then_some(self.sent), failed))
    }
}
