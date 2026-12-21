use std::time::{Duration, Instant};
use tomato_core::ssh_terminal::BashPrompt;

#[derive(Default)]
pub(crate) enum Startup {
    #[default]
    WaitingForConnection,
    WaitingForPrompt(Instant),
    Complete,
}

impl Startup {
    pub(crate) fn observe(
        &mut self,
        screen: &vt100::Screen,
        username: &str,
        new_output: bool,
    ) -> Option<BashPrompt> {
        let now = Instant::now();
        match *self {
            Self::WaitingForConnection => *self = Self::WaitingForPrompt(now),
            Self::WaitingForPrompt(since)
                if now.duration_since(since) > Duration::from_secs(20) =>
            {
                *self = Self::Complete;
                return None;
            }
            Self::WaitingForPrompt(_) if new_output => {}
            Self::WaitingForPrompt(_) | Self::Complete => return None,
        }
        let prompt = crate::tabs::ssh::idle_bash_prompt(screen, username)?;
        *self = Self::Complete;
        Some(prompt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_the_first_complete_login_prompt_and_initializes_once() {
        let mut startup = Startup::default();
        let mut parser = vt100::Parser::new(6, 60, 0);
        parser.process(b"Last login\r\n\x1b[32muser@host:~\x1b[0m$");
        assert_eq!(startup.observe(parser.screen(), "user", true), None);
        parser.process(b" ");
        assert!(matches!(
            startup.observe(parser.screen(), "user", true),
            Some(BashPrompt::Conventional(_))
        ));
        parser.process(b"\r\nuser@host:/tmp$ ");
        assert_eq!(startup.observe(parser.screen(), "user", true), None);

        startup = Startup::default();
        assert!(matches!(
            startup.observe(parser.screen(), "user", false),
            Some(BashPrompt::Conventional(_))
        ));
    }
}
