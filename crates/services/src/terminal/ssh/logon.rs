//! A shell-local expect/send state machine. One reply consumes one prompt.
use anyhow::Result;
use std::{collections::VecDeque, time::Duration};
use tokio::time::Instant;
use tomato_core::ssh_terminal::logon::{Logon, Phase};

pub(super) struct Progress {
    steps: VecDeque<Rule>,
    filter: Filter,
    timeout: Duration,
    deadline: Instant,
}

struct Rule {
    expect: Vec<u8>,
    fallback: Vec<usize>,
    seen: usize,
    reply: Vec<u8>,
}

#[derive(Default)]
enum Filter {
    #[default]
    Text,
    Escape,
    Intermediate,
    Csi,
    String,
    StringEscape,
}

impl Filter {
    fn text(&mut self, byte: u8) -> Option<u8> {
        use Filter::*;
        *self = match (&*self, byte) {
            (Text, 27) => Escape,
            (Text, _) => return Some(byte),
            (Escape, b'[') => Csi,
            (Escape, b']' | b'P' | b'X' | b'^' | b'_') => String,
            (Escape | Intermediate, 0x20..=0x2f) => Intermediate,
            (Csi, 0x40..=0x7e) => Text,
            (Csi, 27) => Escape,
            (Csi, _) => Csi,
            (String | StringEscape, 7) | (StringEscape, b'\\') => Text,
            (String | StringEscape, 27) => StringEscape,
            (String | StringEscape, _) => String,
            (Escape | Intermediate, _) => Text,
        };
        None
    }
}

impl Progress {
    pub(super) fn new(config: Logon, shell: bool) -> Result<Self> {
        let timeout = Duration::from_secs(config.timeout_seconds.into());
        let mut steps = VecDeque::new();
        if config.enabled && config.phase == Phase::Shell && shell {
            for step in config.steps {
                let reply = step.reply()?;
                let expect = step.expect.into_bytes();
                let mut fallback = vec![0; expect.len()];
                for index in 1..expect.len() {
                    let mut prefix = fallback[index - 1];
                    while prefix > 0 && expect[index] != expect[prefix] {
                        prefix = fallback[prefix - 1];
                    }
                    fallback[index] = prefix + usize::from(expect[index] == expect[prefix]);
                }
                steps.push_back(Rule {
                    expect,
                    fallback,
                    seen: 0,
                    reply,
                });
            }
        }
        Ok(Self {
            steps,
            filter: Filter::default(),
            timeout,
            deadline: Instant::now() + timeout,
        })
    }

    pub(super) fn pending(&self) -> bool {
        !self.steps.is_empty()
    }

    pub(super) fn start(&mut self) {
        self.deadline = Instant::now() + self.timeout;
    }

    pub(super) fn observe(&mut self, data: &[u8]) {
        if let Some(step) = self.steps.front_mut() {
            for &byte in data {
                let Some(byte) = self.filter.text(byte) else {
                    continue;
                };
                if step.seen == step.expect.len() {
                    continue;
                }
                while step.seen > 0 && step.expect[step.seen] != byte {
                    step.seen = step.fallback[step.seen - 1];
                }
                step.seen += usize::from(step.expect[step.seen] == byte);
            }
        }
    }

    pub(super) fn reply(&mut self) -> Option<Vec<u8>> {
        let step = self.steps.front()?;
        if step.seen != step.expect.len() {
            return None;
        }
        self.start();
        self.steps.pop_front().map(|step| step.reply)
    }

    pub(super) async fn timed_out(&self) {
        if self.pending() {
            tokio::time::sleep_until(self.deadline).await;
        } else {
            std::future::pending().await
        }
    }

    pub(super) fn cancel(&mut self) {
        self.steps.clear();
    }
}

/// Match the entire challenge before providing any credential. An unexpected
/// challenge leaves authentication in the existing interactive prompt flow.
pub(super) struct Challenge {
    rules: VecDeque<tomato_core::ssh_terminal::logon::Step>,
    pub(super) enabled: bool,
}

impl Challenge {
    pub(super) fn new(config: Logon) -> Self {
        let enabled = config.enabled && config.phase == Phase::Authentication;
        let rules = if enabled {
            config.steps.into()
        } else {
            VecDeque::new()
        };
        Self { enabled, rules }
    }

    pub(super) fn answer<'a>(
        &mut self,
        prompts: impl ExactSizeIterator<Item = &'a str>,
    ) -> Option<Vec<String>> {
        let count = prompts.len();
        let fits = count <= self.rules.len()
            && prompts
                .zip(&self.rules)
                .all(|(prompt, step)| prompt.contains(&step.expect));
        if !fits {
            self.rules.clear();
            return None;
        }
        self.rules
            .drain(..count)
            .map(|step| step.authentication_reply().ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tomato_core::ssh_terminal::logon::Step;

    #[test]
    fn an_unexpected_authentication_prompt_stops_automatic_replies() {
        let mut challenge = Challenge::new(Logon {
            enabled: true,
            phase: Phase::Authentication,
            steps: vec![Step {
                expect: "Fixture:".into(),
                send: "fixture-secret".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(
            challenge.answer(["Different credential:"].into_iter()),
            None
        );
        assert_eq!(challenge.answer(["Fixture:"].into_iter()), None);
    }
}
