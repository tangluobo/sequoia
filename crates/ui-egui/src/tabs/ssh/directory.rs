//! Track the remote shell's directory from OSC 7 or a conventional shell prompt.
use tomato_core::ssh_terminal::{
    AnsiColor, BashPrompt, BashStartup, PromptAttributes, TextAttributes,
};

#[derive(Default)]
pub(super) struct Follow {
    path: Option<String>,
    prompt_host: Option<String>,
    reported: bool,
    pub(super) changed: bool,
    pub(super) request: Option<u64>,
}

impl Follow {
    pub(super) fn observe(
        &mut self,
        reported: Option<String>,
        parser: &mut vt100::Parser,
        username: &str,
    ) -> bool {
        let path = if reported.is_some() {
            self.reported = true;
            reported
        } else if !self.reported && !parser.screen().alternate_screen() {
            let scrollback = parser.screen().scrollback();
            parser.set_scrollback(0);
            let parsed = self.prompt(parser.screen(), username);
            parser.set_scrollback(scrollback);
            parsed
        } else {
            None
        };
        if let Some(path) = path
            && self.path.as_ref() != Some(&path)
        {
            self.path = Some(path);
            self.changed = true;
            return true;
        }
        false
    }

    pub(super) fn take(&mut self, current: &str) -> Option<String> {
        if std::mem::take(&mut self.changed) {
            self.path.as_ref().filter(|path| *path != current).cloned()
        } else {
            None
        }
    }

    fn prompt(&mut self, screen: &vt100::Screen, username: &str) -> Option<String> {
        let line = prompt_line(screen);
        let (host, path) = parse_prompt(&line, username)?;
        if self
            .prompt_host
            .as_deref()
            .is_some_and(|known| known != host)
        {
            return None;
        }
        if self.prompt_host.is_none() {
            self.prompt_host = Some(host.to_owned());
        }
        Some(
            path.strip_prefix('~')
                .map_or_else(|| path.to_owned(), |home| format!(".{home}")),
        )
    }
}

pub(crate) fn idle_bash_prompt(screen: &vt100::Screen, username: &str) -> Option<BashPrompt> {
    if screen.alternate_screen() || screen.scrollback() != 0 || screen.hide_cursor() {
        return None;
    }
    let (row, col) = screen.cursor_position();
    // After Home, a prompt can end at the cursor while a command is still on its right.
    if screen.row_wrapped(row)
        || !screen
            .contents_between(row, col, row, screen.size().1)
            .is_empty()
    {
        return None;
    }
    let line = prompt_line(screen);
    let mark = line.strip_suffix(' ')?.chars().next_back()?;
    if !matches!(mark, '#' | '$') {
        return None;
    }
    let (host, path) = parse_prompt(&line, username).or_else(|| {
        if mark == '#' {
            parse_prompt(&line, "root")
        } else {
            None
        }
    })?;
    if line.starts_with('[') {
        return Some(BashPrompt::Bracketed);
    }
    let mark_offset = line.len() - 2;
    let path_offset = mark_offset - path.len();
    let [username, hostname, directory, suffix] = prompt_attributes(
        screen,
        [0, path_offset - 1 - host.len(), path_offset, mark_offset],
    );
    Some(BashPrompt::Conventional(PromptAttributes {
        username,
        hostname,
        directory,
        suffix,
        input: TextAttributes {
            foreground: ansi_color(screen.fgcolor()),
            background: ansi_color(screen.bgcolor()),
            bold: screen.bold(),
            italic: screen.italic(),
            underline: screen.underline(),
            inverse: screen.inverse(),
        },
    }))
}

fn prompt_attributes(screen: &vt100::Screen, offsets: [usize; 4]) -> [TextAttributes; 4] {
    let mut found = [TextAttributes::default(); 4];
    let mut next = 0;
    let mut offset = 0;
    let (row, col) = screen.cursor_position();
    for y in prompt_start_row(screen, row)..=row {
        let end = if y == row { col } else { screen.size().1 };
        // Like contents_between, ignore unwritten cells after the last character of a row.
        let Some(last) = (0..end).rfind(|&x| screen.cell(y, x).is_some_and(|c| c.has_contents()))
        else {
            continue;
        };
        for cell in (0..=last)
            .filter_map(|x| screen.cell(y, x))
            .filter(|cell| !cell.is_wide_continuation())
        {
            if offset == offsets[next] {
                found[next] = TextAttributes {
                    foreground: ansi_color(cell.fgcolor()),
                    background: ansi_color(cell.bgcolor()),
                    bold: cell.bold(),
                    italic: cell.italic(),
                    underline: cell.underline(),
                    inverse: cell.inverse(),
                };
                next += 1;
                if next == found.len() {
                    return found;
                }
            }
            offset += cell.contents().len().max(1);
        }
    }
    found
}

fn ansi_color(color: vt100::Color) -> AnsiColor {
    match color {
        vt100::Color::Default => AnsiColor::Default,
        vt100::Color::Idx(index) => AnsiColor::Indexed(index),
        vt100::Color::Rgb(red, green, blue) => AnsiColor::Rgb(red, green, blue),
    }
}

fn prompt_start_row(screen: &vt100::Screen, row: u16) -> u16 {
    let mut start = row;
    while start > 0 && row - start < 8 && screen.row_wrapped(start - 1) {
        start -= 1;
    }
    start
}

pub(crate) fn bash_startup(screen: &vt100::Screen, prompt: BashPrompt) -> BashStartup {
    let (row, _) = screen.cursor_position();
    BashStartup {
        prompt,
        text: prompt_line(screen),
        wrapped_rows: row - prompt_start_row(screen, row),
    }
}

fn prompt_line(screen: &vt100::Screen) -> String {
    let (row, col) = screen.cursor_position();
    let start = prompt_start_row(screen, row);
    let mut line = screen.contents_between(start, 0, row, col);
    // Some PTYs use a cursor move instead of writing the prompt's trailing space.
    if line.ends_with(['$', '#', '%'])
        && col.checked_sub(2).is_some_and(|mark| {
            screen
                .cell(row, mark)
                .is_some_and(|cell| cell.contents().ends_with(['$', '#', '%']))
                && screen
                    .cell(row, mark + 1)
                    .is_some_and(|cell| !cell.has_contents())
        })
    {
        line.push(' ');
    }
    line
}

fn parse_prompt<'a>(line: &'a str, username: &str) -> Option<(&'a str, &'a str)> {
    let body = line.strip_suffix(' ')?.strip_suffix(['$', '#', '%'])?;
    let (body, separator) = if let Some(bracketed) = body.strip_prefix('[') {
        (bracketed.strip_suffix(']')?, ' ')
    } else {
        (body, ':')
    };
    let (host, path) = body
        .strip_prefix(username)?
        .strip_prefix('@')?
        .split_once(separator)?;
    if host.is_empty()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        || ["$ ", "# ", "% "]
            .into_iter()
            .any(|mark| path.contains(mark))
        || path.chars().any(char::is_control)
        || !(path == "~" || path.starts_with("~/") || path.starts_with('/'))
    {
        return None;
    }
    Some((host, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_completed_color_prompt_and_keeps_only_the_latest_directory() {
        let mut follow = Follow::default();
        let mut terminal = vt100::Parser::new(8, 23, 10);
        terminal.process(b"\x1b[32mroot@juishi:~\x1b[0m# ");
        assert!(follow.observe(None, &mut terminal, "root"));
        assert_eq!(follow.take("/elsewhere").as_deref(), Some("."));

        terminal.process(b"cd /\r\n\x1b[32mroot@juishi:/#");
        assert!(!follow.observe(None, &mut terminal, "root"));
        terminal.process(b" ");
        assert!(follow.observe(None, &mut terminal, "root"));
        terminal.process("cd example\r\nroot@juishi:~/projects/中文 文件夹# ".as_bytes());
        assert!(follow.observe(None, &mut terminal, "root"));
        assert_eq!(
            follow.take("/root").as_deref(),
            Some("./projects/中文 文件夹")
        );
        assert!(follow.take("/root").is_none());

        terminal.process(b"echo ignored$ \r\nroot@other:/unrelated# ");
        assert!(!follow.observe(None, &mut terminal, "root"));
    }

    #[test]
    fn live_prompt_ignores_an_editor_and_osc7_remains_authoritative() {
        let mut follow = Follow::default();
        let mut terminal = vt100::Parser::new(6, 60, 4);
        terminal.process(b"\x1b[?1049hroot@host:/in-an-editor# ");
        assert!(!follow.observe(None, &mut terminal, "root"));
        terminal.process(b"\x1b[?1049lroot@host:/from-prompt# ");
        assert!(follow.observe(Some("/from-osc7".into()), &mut terminal, "root"));
        assert_eq!(follow.take(".").as_deref(), Some("/from-osc7"));
        assert!(!follow.observe(None, &mut terminal, "root"));
    }

    #[test]
    fn bracketed_root_and_user_prompts_keep_following_the_shell_directory() {
        let mut follow = Follow::default();
        let mut terminal = vt100::Parser::new(8, 22, 8);
        terminal.process(b"[root@host ~]# ");
        assert!(follow.observe(None, &mut terminal, "root"));
        assert_eq!(follow.take("/tmp").as_deref(), Some("."));

        terminal.process("cd test\r\n[user@host ~/中文 目录]$ ".as_bytes());
        assert!(follow.observe(None, &mut terminal, "user"));
        assert_eq!(follow.take(".").as_deref(), Some("./中文 目录"));
    }

    #[test]
    fn identifies_the_style_only_at_an_empty_live_prompt() {
        let mut terminal = vt100::Parser::new(6, 45, 4);
        terminal.process(b"\x1b[32muser@host:~\x1b[0m$ ");
        assert!(matches!(
            idle_bash_prompt(terminal.screen(), "user"),
            Some(BashPrompt::Conventional(_))
        ));
        terminal.process(b"ls\x1b[2D");
        assert_eq!(idle_bash_prompt(terminal.screen(), "user"), None);
        terminal.process(b"\r\x1b[2K[root@host /tmp]# ");
        assert_eq!(
            idle_bash_prompt(terminal.screen(), "root"),
            Some(BashPrompt::Bracketed)
        );
        terminal.process(b"\r\x1b[2Kroot@host:/tmp# ");
        let plain = Some(BashPrompt::Conventional(PromptAttributes::default()));
        assert_eq!(idle_bash_prompt(terminal.screen(), "root"), plain);
        assert_eq!(idle_bash_prompt(terminal.screen(), "user"), plain);
        terminal.process(b"\r\x1b[2Kroot@host:/tmp#\x1b[C");
        assert_eq!(idle_bash_prompt(terminal.screen(), "root"), plain);
        terminal.process(b"\x1b[?1049hroot@host:/tmp# ");
        assert_eq!(idle_bash_prompt(terminal.screen(), "root"), None);
    }

    #[test]
    fn keeps_colors_across_prompt_wrapping_and_wide_directory_names() {
        let mut terminal = vt100::Parser::new(6, 17, 0);
        terminal.process(
            "\x1b[1;32muser@\x1b[0;38;5;39mhost:\x1b[38;2;9;80;130m~/中文\x1b[33m$\x1b[0m "
                .as_bytes(),
        );
        assert!(terminal.screen().row_wrapped(0));
        assert_eq!(
            idle_bash_prompt(terminal.screen(), "user"),
            Some(BashPrompt::Conventional(PromptAttributes {
                username: TextAttributes {
                    foreground: AnsiColor::Indexed(2),
                    bold: true,
                    ..Default::default()
                },
                hostname: TextAttributes {
                    foreground: AnsiColor::Indexed(39),
                    ..Default::default()
                },
                directory: TextAttributes {
                    foreground: AnsiColor::Rgb(9, 80, 130),
                    ..Default::default()
                },
                suffix: TextAttributes {
                    foreground: AnsiColor::Indexed(3),
                    ..Default::default()
                },
                input: Default::default(),
            }))
        );
    }
}
