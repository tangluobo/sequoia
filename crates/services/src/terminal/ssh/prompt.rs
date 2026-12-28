use std::fmt::Write;
use std::time::Duration;
use tokio::time::Instant;
use tomato_core::ssh_terminal::environment::Environment;
use tomato_core::ssh_terminal::{
    AnsiColor, BashPrompt, BashStartup, Options, PromptAttributes, PromptStyle,
};
mod environment;

const MAX_STARTUP_OUTPUT: usize = 32 * 1024;
const MAX_MARKER_SUFFIX: usize = 64;

pub(super) struct StartupOutput {
    echo_tag: String,
    marker: String,
    deadline: Instant,
    buffer: Vec<u8>,
    original_prompt: String,
    wrapped_rows: u16,
    environment: Option<environment::Transfer>,
}

pub(super) enum Progress {
    SendEnvironment(Vec<u8>),
    Finished(Completed),
}

pub(super) struct Completed {
    pub(super) bytes: Vec<u8>,
    pub(super) environment_failed: bool,
}

pub(super) fn startup_command(
    options: &Options,
    environment: &Environment,
    startup: BashStartup,
) -> Option<(String, StartupOutput)> {
    let mut settings = Vec::new();
    if options.prompt_style == PromptStyle::Bracketed
        && let BashPrompt::Conventional(attributes) = startup.prompt
    {
        settings.push(bracketed_prompt(attributes));
    }
    if !options.highlight_bash_paste {
        // Keep bracketed paste enabled for safe multiline input. Only disable Readline's active region.
        settings.push("builtin bind 'set enable-active-region off' 2>/dev/null || :".into());
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let id = &id[..16];
    let (left, right) = id.split_at(8);
    let echo_tag = format!(": tomato-{id};");
    let (acknowledge, environment) =
        if let Some((script, transfer)) = environment::prepare(environment, id) {
            settings.push(script);
            (String::new(), Some(transfer))
        } else {
            if settings.is_empty() {
                return None;
            }
            // The shell already received the entire setup line. Acknowledge before
            // the cosmetic settings run so typeahead can follow on the same channel.
            // Keep this outside the Bash guard so other POSIX shells acknowledge too.
            // Split the token so the command echo cannot count as a reply.
            (
                format!("command printf '<%s%s>\\n' '{left}' '{right}'; "),
                None,
            )
        };
    let command = format!(
        " {echo_tag} {acknowledge}if [ -n \"${{BASH_VERSION-}}\" ]; then {}; {}; fi\r",
        remove_startup_history(id, &echo_tag),
        settings.join("; ")
    );
    let timeout = if environment.is_some() { 8 } else { 2 };
    let output = StartupOutput {
        echo_tag,
        marker: format!("<{id}>"),
        deadline: Instant::now() + Duration::from_secs(timeout),
        buffer: Vec::new(),
        original_prompt: startup.text,
        wrapped_rows: startup.wrapped_rows.min(8),
        environment,
    };
    Some((command, output))
}

fn remove_startup_history(id: &str, echo_tag: &str) -> String {
    // Bash may already have ignored the leading space. Match the unique echo
    // tag at the start of the latest entry before removing its numeric index.
    let function = format!("__tomato_history_{id}");
    format!(
        "{function}() {{ local number entry; \
         entry=$(HISTTIMEFORMAT= builtin history 1 2>/dev/null) || return 0; \
         entry=${{entry#\"${{entry%%[^[:blank:]]*}}\"}}; \
         number=${{entry%%[[:blank:]]*}}; entry=${{entry#\"$number\"}}; \
         entry=${{entry#\"${{entry%%[^[:blank:]]*}}\"}}; \
         case $number in ''|*[^0-9]*) return 0;; esac; \
         case $entry in '{echo_tag}'*) builtin history -d \"$number\" 2>/dev/null || :;; esac; \
         }}; {function} 2>/dev/null; builtin unset -f {function}"
    )
}

impl StartupOutput {
    pub(super) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(super) fn flush(mut self) -> Completed {
        self.fallback()
    }

    pub(super) fn receive(&mut self, bytes: &[u8]) -> Option<Progress> {
        let start = self
            .buffer
            .len()
            .saturating_sub(self.marker.len() + 1 + MAX_MARKER_SUFFIX);
        self.buffer.extend_from_slice(bytes);
        if let Some((end, tail)) = find_marker(&self.buffer, start, &self.marker) {
            return Some(Progress::Finished(Completed {
                bytes: self.hide_exchange(end, tail),
                environment_failed: false,
            }));
        }
        if let Some(environment) = &mut self.environment {
            if let Some((end, tail)) = find_marker(&self.buffer, start, &environment.failed) {
                return Some(Progress::Finished(Completed {
                    bytes: self.hide_exchange(end, tail),
                    environment_failed: true,
                }));
            }
            if find_marker(&self.buffer, start, &environment.ready).is_some()
                && let Some(payload) = environment.payload.take()
            {
                self.deadline = Instant::now() + Duration::from_secs(7);
                return Some(Progress::SendEnvironment(payload));
            }
        }
        (self.buffer.len() >= MAX_STARTUP_OUTPUT).then(|| Progress::Finished(self.fallback()))
    }

    fn fallback(&mut self) -> Completed {
        let bytes = if self.environment.is_some() {
            // Keep unsolicited text before the app's echo without releasing private input
            // or control markers if the exchange was interrupted.
            let text = visible_bytes(&self.buffer);
            let end = self.echo_start(&text).unwrap_or(0);
            self.buffer[..end].to_vec()
        } else {
            std::mem::take(&mut self.buffer)
        };
        Completed {
            bytes,
            environment_failed: self.environment.is_some(),
        }
    }

    fn echo_start(&self, text: &[(usize, u8)]) -> Option<usize> {
        text.windows(self.echo_tag.len())
            .find(|part| part.iter().map(|(_, byte)| *byte).eq(self.echo_tag.bytes()))
            .map(|part| part[0].0)
    }

    fn hide_exchange(&self, end: usize, tail: usize) -> Vec<u8> {
        let mut output = Vec::new();
        let before = &self.buffer[..end];
        let text = visible_bytes(before);
        let echo = self.echo_start(&text);
        let prefix = &before[..echo.unwrap_or(end)];
        let visible_prefix: Vec<_> = text
            .iter()
            .take_while(|(index, _)| *index < prefix.len())
            .map(|&(_, byte)| byte)
            .collect();
        let visible_prefix = visible_prefix.trim_ascii();
        if !visible_prefix.is_empty() && visible_prefix != self.original_prompt.trim().as_bytes() {
            let prefix = if echo.is_some() {
                prefix.strip_suffix(b" ").unwrap_or(prefix)
            } else {
                prefix
            };
            output.extend_from_slice(prefix);
            if echo.is_some() && !prefix.ends_with(b"\n") {
                output.extend_from_slice(b"\r\n");
            }
        } else {
            // The first prompt is visible, but the echoed command never reaches the terminal.
            output.extend_from_slice(b"\r\x1b[2K");
            for _ in 0..self.wrapped_rows {
                output.extend_from_slice(b"\x1b[A\x1b[2K");
            }
        }
        output.extend_from_slice(&self.buffer[tail..]);
        output
    }
}

fn find_marker(buffer: &[u8], start: usize, marker: &str) -> Option<(usize, usize)> {
    buffer[start..]
        .windows(marker.len())
        .enumerate()
        .find_map(|(index, part)| {
            if part != marker.as_bytes() {
                return None;
            }
            let end = start + index;
            let after = end + marker.len();
            marker_line_end(&buffer[after..]).map(|extra| (end, after + extra))
        })
}

fn marker_line_end(bytes: &[u8]) -> Option<usize> {
    // ConPTY can emit Erase Characters or Erase in Line before the newline.
    let limit = bytes.len().min(MAX_MARKER_SUFFIX);
    let mut offset = 0;
    while offset < limit {
        match bytes[offset] {
            b'\n' => return Some(offset + 1),
            b'\r' | b' ' => offset += 1,
            27 if bytes.get(offset + 1) == Some(&b'[') => {
                offset += 2;
                while offset < limit && (bytes[offset].is_ascii_digit() || bytes[offset] == b';') {
                    offset += 1;
                }
                if offset >= limit || !matches!(bytes[offset], b'X' | b'K') {
                    return None;
                }
                offset += 1;
            }
            _ => return None,
        }
    }
    None
}

// Readline and ConPTY can insert cursor controls and line breaks into the echoed command.
fn visible_bytes(data: &[u8]) -> Vec<(usize, u8)> {
    let mut text = Vec::new();
    let mut bytes = data.iter().copied().enumerate();
    while let Some((index, byte)) = bytes.next() {
        match byte {
            b'\x1b' => match bytes.next() {
                Some((_, b'[')) => {
                    bytes
                        .by_ref()
                        .find(|&(_, byte)| (0x40..=0x7e).contains(&byte));
                }
                Some((_, b']')) => {
                    while let Some((_, byte)) = bytes.next() {
                        if byte == 7
                            || (byte == 27 && bytes.next().is_some_and(|(_, b)| b == b'\\'))
                        {
                            break;
                        }
                    }
                }
                _ => {}
            },
            0..=31 | 127 => {}
            _ => text.push((index, byte)),
        }
    }
    text
}

fn bracketed_prompt(attributes: PromptAttributes) -> String {
    let mut command = String::from("PS1='");
    let mut previous = attributes.input;
    // Use only fixed Bash escapes and numeric SGR codes. Do not interpolate remote text.
    for (text, style) in [
        ("[", Default::default()),
        (r"\u@", attributes.username),
        (r"\h ", attributes.hostname),
        (r"\w", attributes.directory),
        (r"]\$", attributes.suffix),
        (" ", attributes.input),
    ] {
        if style != previous {
            // Bash needs nonprinting delimiters so Readline can place the cursor correctly.
            command.push_str(r"\[\e[0");
            for (active, code) in [
                (style.bold, ";1"),
                (style.italic, ";3"),
                (style.underline, ";4"),
                (style.inverse, ";7"),
            ] {
                if active {
                    command.push_str(code);
                }
            }
            color(&mut command, style.foreground, 30);
            color(&mut command, style.background, 40);
            command.push_str(r"m\]");
            previous = style;
        }
        command.push_str(text);
    }
    command.push('\'');
    command
}

fn color(command: &mut String, color: AnsiColor, base: u8) {
    match color {
        AnsiColor::Default => {}
        AnsiColor::Indexed(index @ 0..=7) => {
            let _ = write!(command, ";{}", base + index);
        }
        AnsiColor::Indexed(index @ 8..=15) => {
            let _ = write!(command, ";{}", base + 60 + index - 8);
        }
        AnsiColor::Indexed(index) => {
            let _ = write!(command, ";{};5;{index}", base + 8);
        }
        AnsiColor::Rgb(red, green, blue) => {
            let _ = write!(command, ";{};2;{red};{green};{blue}", base + 8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_startup_acknowledgement_replaces_only_the_original_prompt() {
        let (command, mut output) = startup_command(
            &Options::default(),
            &Environment::default(),
            BashStartup {
                prompt: BashPrompt::Conventional(PromptAttributes::default()),
                text: "user@host:~$ ".into(),
                wrapped_rows: 1,
            },
        )
        .unwrap();
        let acknowledgement = command
            .find("command printf")
            .expect("portable acknowledgement");
        assert!(acknowledgement < command.find("BASH_VERSION").unwrap());
        assert!(!command.contains(&output.marker));
        let marker = output.marker.clone();
        let echo = format!("\x1b[?25l\x1b[Huser@host:~$ {command}{marker}\x1b[58X\r");
        assert!(output.receive(echo.as_bytes()).is_none());
        let Some(Progress::Finished(result)) = output.receive(b"\n[user@host ~]$ ") else {
            panic!("startup did not finish");
        };
        assert_eq!(result.bytes, b"\r\x1b[2K\x1b[A\x1b[2K[user@host ~]$ ");
    }

    #[test]
    fn preserves_output_before_a_wrapped_startup_echo() {
        let (command, mut output) = startup_command(
            &Options::default(),
            &Environment::default(),
            BashStartup {
                prompt: BashPrompt::Bracketed,
                text: "[user@host ~]$ ".into(),
                wrapped_rows: 0,
            },
        )
        .unwrap();
        let wrapped = format!("{}\r\n\x1b[1G{}", &command[..17], &command[17..]);
        let frame = format!(
            "background output\r\n{wrapped}{}\r\n[user@host ~]$ ",
            output.marker
        );
        let Some(Progress::Finished(result)) = output.receive(frame.as_bytes()) else {
            panic!("startup did not finish");
        };
        assert_eq!(result.bytes, b"background output\r\n[user@host ~]$ ");
    }

    #[test]
    fn environment_is_sent_only_after_a_complete_silent_read_marker() {
        let config = Environment {
            enabled: true,
            variables: vec![tomato_core::ssh_terminal::environment::Variable {
                name: "SETUP_TOKEN".into(),
                value: "a'\n".into(),
            }],
        };
        let (command, mut output) = startup_command(
            &Options {
                prompt_style: PromptStyle::Remote,
                highlight_bash_paste: true,
                ..Default::default()
            },
            &config,
            BashStartup {
                prompt: BashPrompt::Bracketed,
                text: "[user@host ~]$ ".into(),
                wrapped_rows: 0,
            },
        )
        .unwrap();
        assert!(!command.contains("SETUP_TOKEN"));
        let transfer = output.environment.as_ref().unwrap();
        let ready = transfer.ready.clone();
        let failed = transfer.failed.clone();
        assert!(!command.contains(&ready));
        assert!(output.receive(command.as_bytes()).is_none());
        assert!(output.receive(ready.as_bytes()).is_none());
        let Some(Progress::SendEnvironment(payload)) = output.receive(b"\r\n") else {
            panic!("silent read was not acknowledged");
        };
        assert_eq!(payload, br"SETUP_TOKEN=\x61\x27\x0a;");
        let frame = format!("{failed}\r\n[user@host ~]$ ");
        let Some(Progress::Finished(result)) = output.receive(frame.as_bytes()) else {
            panic!("failed startup was not reported");
        };
        assert!(result.environment_failed);
        assert_eq!(result.bytes, b"\r\x1b[2K[user@host ~]$ ");
    }
}
