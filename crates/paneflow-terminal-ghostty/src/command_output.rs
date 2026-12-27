use paneflow_libghostty_sys as sys;

use crate::engine::DisplayTerminal;
use crate::handles::check;
use crate::selection::empty_selection;
use crate::snapshot_ffi::{TerminalCursorAtPrompt, TerminalCursorY, TerminalRows, terminal_get};
use crate::{GhosttyError, Point, Result, SelectionRange};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutput {
    pub range: SelectionRange,
    pub text: String,
}

impl DisplayTerminal {
    pub fn output_at(&self, line: i32) -> Result<Option<CommandOutput>> {
        let Some(output) = self.derive_output(line)? else {
            return Ok(None);
        };
        let range = self.selection_range_of(&output)?;
        if line < range.start.line || line > range.end.line {
            return Ok(None);
        }
        self.read_output(&output).map(Some)
    }

    pub fn last_output(&self) -> Result<Option<CommandOutput>> {
        if self.shows_alternate_screen()? {
            return Ok(None);
        }
        let Some(line) = self.last_output_line()? else {
            return Ok(None);
        };
        self.derive_output(line)?
            .map(|output| self.read_output(&output))
            .transpose()
    }

    pub fn mark_output_start(&mut self) -> Result<()> {
        self.last_output_start = None;
        if !self.shows_alternate_screen()? {
            let cursor = i32::from(terminal_get::<TerminalCursorY>(self.terminal.raw())?);
            self.last_output_start = Some(self.track(Point::new(cursor, 0))?);
        }
        Ok(())
    }

    fn last_output_line(&self) -> Result<Option<i32>> {
        let oldest = self.oldest_line()?;
        let prompt = self.current_prompt_line()?;
        let Some(start) = &self.last_output_start else {
            return match prompt {
                Some(prompt) => Ok((prompt > oldest).then(|| prompt - 1)),
                None => {
                    let rows = terminal_get::<TerminalRows>(self.terminal.raw())?;
                    Ok(Some(i32::from(rows) - 1))
                }
            };
        };
        let start = match start.now()? {
            Some(start) => self.point_from_grid_ref(&start)?.line,
            None => oldest,
        };
        let cursor = i32::from(terminal_get::<TerminalCursorY>(self.terminal.raw())?);
        let screen_was_cleared = start > prompt.unwrap_or(cursor);
        Ok(Some(if screen_was_cleared { 0 } else { start }))
    }

    fn current_prompt_line(&self) -> Result<Option<i32>> {
        let raw = self.terminal.raw();
        if !terminal_get::<TerminalCursorAtPrompt>(raw)? {
            return Ok(None);
        }
        let cursor = i32::from(terminal_get::<TerminalCursorY>(raw)?);
        Ok(Some(cursor - i32::from(self.prompt_rows_above_cursor()?)))
    }

    fn oldest_line(&self) -> Result<i32> {
        i32::try_from(self.scrollback_rows()?)
            .map(|rows| -rows)
            .map_err(|_| GhosttyError::AbiMismatch("scrollback does not fit i32".into()))
    }

    fn derive_output(&self, line: i32) -> Result<Option<sys::GhosttySelection>> {
        let reference = self.grid_ref(Point::new(line, 0))?;
        let mut output = empty_selection();
        let result = unsafe {
            sys::ghostty_terminal_select_output(self.terminal.raw(), &reference, &mut output)
        };
        if result == sys::GhosttyResult_GHOSTTY_NO_VALUE {
            return Ok(None);
        }
        check("terminal_select_output", result)?;
        Ok(Some(output))
    }

    fn read_output(&self, output: &sys::GhosttySelection) -> Result<CommandOutput> {
        Ok(CommandOutput {
            range: self.selection_range_of(output)?,
            text: self.bounded_text_of(output)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navigation::MAX_SELECTION_BYTES;
    use crate::{SnapshotDecoder, SnapshotRestore, TerminalAppearance, WindowSize};

    const PROMPT: &str = "\x1b]133;A;redraw=last\x07$ ";
    const OUTPUT: &str = "\x1b]133;C\x07";

    struct Shell(DisplayTerminal);

    impl Shell {
        fn new(cols: usize, rows: usize) -> Self {
            let size = WindowSize::new(cols, rows, 8, 16).expect("valid terminal size");
            let mut shell = Self(
                DisplayTerminal::new(size, 10_000, TerminalAppearance::default())
                    .expect("terminal must initialize"),
            );
            shell.feed(PROMPT);
            shell
        }

        fn feed(&mut self, output: &str) {
            self.0.feed(output.as_bytes()).expect("output must parse");
        }

        fn start(&mut self, command: &str) {
            self.feed(&format!("{command}\r\n{OUTPUT}"));
            self.0.mark_output_start().expect("mark the output");
        }

        fn run(&mut self, command: &str, output: &str) {
            self.start(command);
            self.feed(&format!("{output}{PROMPT}"));
        }

        fn at(&self, line: i32) -> Option<String> {
            self.0
                .output_at(line)
                .expect("output at a line")
                .map(|output| output.text)
        }

        fn last(&self) -> Option<String> {
            self.0
                .last_output()
                .expect("last output")
                .map(|output| output.text)
        }

        fn resize(&mut self, cols: usize, rows: usize) {
            self.0
                .resize(WindowSize::new(cols, rows, 8, 16).expect("valid terminal size"))
                .expect("resize");
        }

        fn reopened(&self) -> Self {
            let snapshot = self.0.encode_snapshot().expect("snapshot");
            let mut decoder = SnapshotDecoder::from_bytes(&snapshot).expect("decoder");
            decoder
                .decode(SnapshotRestore {
                    cell_width: 8,
                    cell_height: 16,
                    max_scrollback: None,
                    appearance: TerminalAppearance::default(),
                })
                .expect("snapshot decodes");
            Self(decoder.into_terminal().expect("restored terminal"))
        }
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_owned())
    }

    #[test]
    fn a_line_gives_the_output_of_its_own_command() {
        let mut shell = Shell::new(16, 12);
        shell.run("one", "1a\r\n");
        shell.run("two", "2a\r\n\r\n2b\r\n");
        shell.run("three", "3a\r\n");
        for shell in [&shell, &shell.reopened()] {
            assert_eq!(shell.at(1), some("1a"));
            for line in 3..=5 {
                assert_eq!(shell.at(line), some("2a\n\n2b"), "line {line}");
            }
            assert_eq!(shell.at(7), some("3a"));
        }
    }

    #[test]
    fn prompts_and_empty_rows_give_nothing() {
        let mut shell = Shell::new(16, 8);
        shell.run("one", "1a\r\n");
        shell.run("cd x", "");
        for line in [0, 2, 3, 4, 7] {
            assert_eq!(shell.at(line), None, "line {line}");
        }
        shell.start("run");
        shell.feed("part");
        assert_eq!(shell.at(4), some("part"));
        assert_eq!(shell.at(6), None);
    }

    #[test]
    fn a_terminal_without_marks_has_no_output() {
        let mut shell = Shell(
            DisplayTerminal::new(
                WindowSize::new(16, 6, 8, 16).expect("valid terminal size"),
                100,
                TerminalAppearance::default(),
            )
            .expect("terminal must initialize"),
        );
        shell.feed("$ ls\r\nfile\r\n$ ");
        assert_eq!(shell.at(1), None);
        assert_eq!(shell.last(), None);
    }

    #[test]
    fn the_last_output_skips_empty_prompts_but_never_a_silent_command() {
        let mut shell = Shell::new(16, 8);
        assert_eq!(shell.last(), None);
        shell.run("one", "1a\r\n1b\r\n");
        assert_eq!(shell.last(), some("1a\n1b"));
        shell.feed(&format!("\r\n{PROMPT}\r\n{PROMPT}ls"));
        assert_eq!(shell.last(), some("1a\n1b"));
        shell.run("cd x", "");
        assert_eq!(shell.last(), None);
        shell.feed(&format!("\r\n{PROMPT}"));
        assert_eq!(shell.last(), None);
    }

    #[test]
    fn a_running_command_gives_what_it_printed_so_far() {
        let mut shell = Shell::new(16, 8);
        shell.run("one", "1a\r\n");
        shell.start("run");
        assert_eq!(shell.last(), None);
        shell.feed("r1\r\npart");
        assert_eq!(shell.last(), some("r1\npart"));
        assert_eq!(shell.reopened().last(), some("r1\npart"));
    }

    #[test]
    fn a_reopened_window_finds_the_last_output_above_the_prompt() {
        let mut shell = Shell::new(16, 8);
        shell.run("one", "1a\r\n");
        assert_eq!(shell.reopened().last(), some("1a"));
        shell.run("cd x", "");
        let mut reopened = shell.reopened();
        assert_eq!(reopened.last(), None);
        reopened.run("two", "2a\r\n");
        reopened.feed(&format!("\r\n{PROMPT}"));
        assert_eq!(reopened.last(), some("2a"));
    }

    #[test]
    fn the_last_output_follows_a_resize_and_a_full_history() {
        let mut shell = Shell::new(16, 6);
        shell.run("one", "1a\r\n");
        shell.run("two", "abcdefghijklm\r\n2b\r\n");
        shell.resize(5, 4);
        assert_eq!(shell.last(), some("abcdefghijklm\n2b"));
        shell.resize(20, 8);
        assert_eq!(shell.last(), some("abcdefghijklm\n2b"));

        let rows: String = (0..20_000).map(|row| format!("row {row}\r\n")).collect();
        shell.run("seq", &rows);
        let kept = shell.last().expect("the rows still in history");
        assert!(kept.starts_with("row "), "{:?}", &kept[..20]);
        assert!(!kept.contains("row 0\n"));
        assert!(kept.ends_with("row 19999"));
        shell.run("cd x", "");
        assert_eq!(shell.last(), None);
    }

    #[test]
    fn a_cleared_screen_never_brings_back_an_older_output() {
        for clear in ["\x1b[H\x1b[2J", "\x1b[H\x1b[2J\x1b[3J"] {
            let mut shell = Shell::new(16, 5);
            shell.run("one", "1a\r\n1b\r\n1c\r\n1d\r\n1e\r\n");
            shell.run("clear", clear);
            assert_eq!(shell.last(), None, "{clear:?}");
            shell.feed(&format!("\r\n{PROMPT}\r\n{PROMPT}"));
            assert_eq!(shell.last(), None, "{clear:?}");
        }
        let mut shell = Shell::new(16, 5);
        shell.run("one", "1a\r\n1b\r\n1c\r\n1d\r\n1e\r\n");
        shell.run("clear; ls", "\x1b[H\x1b[2J\x1b[3Ja\r\nb\r\n");
        assert_eq!(shell.last(), some("a\nb"));
    }

    #[test]
    fn a_full_screen_program_has_no_output() {
        let mut shell = Shell::new(16, 6);
        shell.run("one", "1a\r\n");
        shell.start("vim");
        shell.feed("\x1b[?1049hfull\r\nscreen");
        assert_eq!(shell.last(), None);
        assert_eq!(shell.at(1), None);
        shell.feed(&format!("\x1b[?1049l{PROMPT}"));
        assert_eq!(shell.last(), None);
        assert_eq!(shell.at(1), some("1a"));
    }

    #[test]
    fn an_output_over_the_copy_limit_is_reported() {
        let mut shell = Shell::new(200, 6);
        shell
            .0
            .set_scrollback_max_bytes(Some(64 * 1024 * 1024))
            .expect("room for the history");
        let line = format!("{}\r\n", "x".repeat(199));
        shell.run("big", &line.repeat(MAX_SELECTION_BYTES / 200 + 10));
        for output in [shell.0.last_output(), shell.0.output_at(0)] {
            assert!(
                matches!(
                    output,
                    Err(GhosttyError::LimitExceeded {
                        limit: MAX_SELECTION_BYTES,
                        ..
                    })
                ),
                "{output:?}"
            );
        }
    }
}
