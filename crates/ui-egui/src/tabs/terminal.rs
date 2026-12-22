mod bash;
pub mod control;
pub mod cursor;
pub(crate) mod diagnostics;
pub(crate) mod key_actions;
pub(crate) mod local_ports;
#[derive(Default)]
pub struct TerminalViewState {
    pub control: control::Control,
    pub cursor: cursor::CursorBlink,
    pub font_size: Option<f32>,
    pub composition: String,
    pub focused_once: bool,
    pub input_line: String,
    pub answers: Vec<String>,
    pub selection: Option<Selection>,
    pub selection_snapshot: Option<String>,
    pub selection_anchor: Option<Selection>,
    pub paused_output: bool,
    pub next_drag_scroll: f64,
    pub alternate: bool,
    pub ssh: Option<Box<super::ssh::Workspace>>,
    pub(crate) local_ports: Option<Box<local_ports::State>>,
    pub initial_command: Option<String>,
    pub(crate) ssh_appearance: Option<Box<tomato_core::ssh_terminal::Appearance>>,
    pub(crate) ssh_options: Option<Box<tomato_core::ssh_terminal::Options>>,
    pub(crate) pending_paste: Option<String>,
    pub(crate) mouse: crate::panels::terminal::mouse::State,
    pub(crate) graphics: crate::panels::terminal::graphics::Display,
    pub(crate) key_actions: key_actions::State,
    pub(crate) bash_startup: bash::Startup,
    pub(crate) zmodem_rate: Option<(std::time::Instant, crate::panels::transfer_progress::Rate)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternate_history_browses_cached_shell_and_editor_rows() {
        let mut parser = vt100::Parser::new(3, 24, 8);
        parser.enable_alternate_history();
        parser.process(b"shell 1\r\nshell 2\r\nshell 3\r\nshell 4\r\n");
        let shell = parser.screen().contents();
        parser.process(b"\x1b[?1049hfirst\r\nsecond\r\nstatus\x1b[1;2r\x1b[H\x1b[M\x1b[2;1Hthird");
        let cursor = parser.screen().cursor_position();
        assert_eq!(parser.screen().contents(), "second\nthird\nstatus");

        parser.set_scrollback(1);
        assert_eq!(parser.screen().contents(), "first\nsecond\nthird");
        parser.set_scrollback(usize::MAX);
        assert_eq!(parser.screen().contents(), "shell 1\nshell 2\nshell 3");
        assert_eq!(parser.screen().cursor_position(), cursor);
        assert!(parser.screen().alternate_screen());

        parser.process(b"\x1b[H\x1b[M\x1b[2;1Hfourth");
        assert_eq!(parser.screen().contents(), "shell 1\nshell 2\nshell 3");
        parser.set_scrollback(0);
        assert_eq!(parser.screen().contents(), "third\nfourth\nstatus");
        parser.process(b"\x1b[?1049l");
        assert_eq!(parser.screen().contents(), shell);
        parser.process(b"\x1b[?1049hnew editor");
        assert_eq!(parser.screen().contents(), "new editor");
        assert_eq!(parser.screen().history_len(), 4);
    }

    #[test]
    fn alternate_history_joins_the_shell_prompt_without_viewport_padding() {
        let mut parser = vt100::Parser::new(24, 40, 100);
        parser.enable_alternate_history();
        parser.process(b"earlier output\r\n\r\n$ vi notes\r\n   ");
        let shell = parser.screen().contents();
        parser.process(b"\x1b[?1049heditor first line\r\neditor second line");
        let cursor = parser.screen().cursor_position();

        assert_eq!(parser.screen().history_len(), 3);
        parser.set_scrollback(1);
        assert_eq!(
            parser.screen().contents(),
            "$ vi notes\neditor first line\neditor second line"
        );

        parser.set_scrollback(usize::MAX);
        parser.set_size(28, 40);
        assert_eq!(
            parser.screen().contents(),
            "earlier output\n\n$ vi notes\neditor first line\neditor second line"
        );
        assert_eq!(parser.screen().cursor_position(), cursor);
        parser.process(b"\x1b[?1049l");
        assert_eq!(parser.screen().contents(), shell);
    }

    #[test]
    fn reconnect_discards_the_old_editor_screen_and_parser_state() {
        let mut parser = vt100::Parser::new(48, 174, 30);
        let mut view = TerminalViewState {
            font_size: Some(16.0),
            paused_output: true,
            alternate: true,
            input_line: "old draft".into(),
            selection_snapshot: Some("old selection".into()),
            ..Default::default()
        };
        view.control.process(
            b"\x1b[?1049h\x1b[?2004h\x1b[18;1Heditor contents\x1b]7;file://old",
            &mut parser,
        );
        assert!(parser.screen().alternate_screen());
        view.reconnected(&mut parser, 30);
        assert_eq!(parser.screen().size(), (48, 174));
        assert_eq!(view.font_size, Some(16.0));
        assert!(!parser.screen().alternate_screen());
        assert!(!parser.screen().bracketed_paste());
        assert!(!view.paused_output && !view.alternate && !view.has_selection());
        assert!(view.input_line.is_empty());
        view.control.process(b"new shell> ", &mut parser);
        assert_eq!(parser.screen().contents(), "new shell> ");
    }
}
#[derive(Clone, Debug)]
pub struct Selection {
    pub anchor: (u64, u16),
    pub end: (u64, u16),
}
impl TerminalViewState {
    pub fn reconnected(&mut self, parser: &mut vt100::Parser, scrollback: usize) {
        let (rows, cols) = parser.screen().size();
        *parser = vt100::Parser::new(rows, cols, scrollback);
        self.control = Default::default();
        self.cursor = Default::default();
        self.deactivate();
        self.input_line.clear();
        self.answers.clear();
        self.clear_selection();
        self.paused_output = false;
        self.next_drag_scroll = 0.0;
        self.alternate = false;
        self.initial_command = None;
        self.pending_paste = None;
        self.mouse = Default::default();
        self.graphics = Default::default();
        self.key_actions.cancel();
        self.bash_startup = Default::default();
        self.ssh_options = None;
        if let Some(workspace) = &mut self.ssh {
            workspace.reconnected();
        }
    }

    pub fn deactivate(&mut self) {
        self.focused_once = false;
        self.composition.clear();
    }
    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.selection_anchor = None;
        self.selection_snapshot = None;
    }
    pub fn has_selection(&self) -> bool {
        self.selection.is_some() || self.selection_snapshot.is_some()
    }
    pub(crate) fn appearance(&self) -> &tomato_core::ssh_terminal::Appearance {
        self.ssh_appearance
            .as_deref()
            .unwrap_or(&tomato_core::ssh_terminal::DEFAULT_APPEARANCE)
    }
}
