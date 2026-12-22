use crate::tabs::ssh::idle_bash_prompt;

pub(crate) fn display(parser: &mut vt100::Parser, username: &str, bytes: &[u8]) {
    let screen = parser.screen();
    let (row, column) = screen.cursor_position();
    let idle = idle_bash_prompt(screen, username).is_some();
    let blank = column == 0
        && screen.scrollback() == 0
        && !screen.alternate_screen()
        && screen
            .contents_between(row, 0, row, screen.size().1)
            .is_empty();
    let prompt = if idle && (row == 0 || !screen.row_wrapped(row - 1)) {
        screen
            .rows_formatted(0, column)
            .nth(usize::from(row))
            .map(|line| (line, screen.attributes_formatted()))
    } else {
        None
    };
    let output = if idle || blank {
        bytes.strip_prefix(b"\r\n").unwrap_or(bytes)
    } else {
        bytes
    };
    parser.process(output);
    if let Some((line, input_attributes)) = prompt {
        // Restore the live shell's prompt on the next line using its original cell colors.
        parser.process(b"\x1b[0m");
        parser.process(&line);
        let remaining = column.saturating_sub(parser.screen().cursor_position().1);
        if remaining > 0 {
            parser.process(format!("\x1b[{remaining}C").as_bytes());
        }
        parser.process(&input_attributes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_echo_follows_the_prompt_and_restores_it_for_the_next_command() {
        let mut parser = vt100::Parser::new(6, 60, 10);
        parser.process(b"\x1b[32m[root@host ~]\x1b[0m# ");
        let column = parser.screen().cursor_position().1;
        for (command, result) in [("ls", "notes.txt"), ("date", "today")] {
            display(
                &mut parser,
                "root",
                format!("\r\n{command}\r\n{result}\r\n").as_bytes(),
            );
            let (row, cursor) = parser.screen().cursor_position();
            assert_eq!(cursor, column);
            let contents = parser.screen().contents();
            assert!(
                contents.trim_end_matches(' ').ends_with(&format!(
                    "[root@host ~]# {command}\n{result}\n[root@host ~]#"
                )),
                "{contents:?}"
            );
            assert_eq!(
                parser.screen().cell(row, 0).unwrap().fgcolor(),
                vt100::Color::Idx(2)
            );
        }
    }

    #[test]
    fn diagnostic_echo_does_not_append_to_unsubmitted_shell_input() {
        let mut parser = vt100::Parser::new(5, 60, 0);
        parser.process(b"user@host:~$ unfinished\x1b[10D");
        display(&mut parser, "user", b"\r\nls\r\nnotes.txt\r\n");
        assert_eq!(
            parser.screen().contents(),
            "user@host:~$ unfinished\nls\nnotes.txt"
        );
    }
}
