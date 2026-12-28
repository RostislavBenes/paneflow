use paneflow_libghostty_sys as sys;

use crate::engine::DisplayTerminal;
use crate::handles::check;
use crate::navigation::MAX_SELECTION_BYTES;
use crate::screen_format::{CellContent, PromptRow, cell_content, prompt_row, row_flag};
use crate::selection::empty_selection;
use crate::snapshot_ffi::{TerminalCursorAtPrompt, TerminalCursorY, TerminalRows, terminal_get};
use crate::{GhosttyError, Point, Result, SelectionRange};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandPart {
    Command,
    Output,
    CommandAndOutput,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandText {
    pub range: SelectionRange,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEnds {
    pub head: String,
    pub tail: String,
}

const MAX_CELL_BYTES: usize = 4;
const RIGHT_PROMPT_GAP: usize = 2;
const RIGHT_PROMPT_MARGIN: usize = 2;

pub(crate) struct PromptRows {
    pub(crate) first: i32,
    pub(crate) last: i32,
}

impl DisplayTerminal {
    pub fn command_part_at(&self, line: i32, part: CommandPart) -> Result<Option<CommandText>> {
        if part == CommandPart::Output {
            return self.output_at(line);
        }
        if self.shows_alternate_screen()? {
            return Ok(None);
        }
        let Some(command) = self.command_at(line)? else {
            return Ok(None);
        };
        self.with_output(command, part)
    }

    pub fn output_ends_at(&self, line: i32) -> Result<Option<TextEnds>> {
        self.output_range_at(line)?
            .map(|range| self.ends_of(range))
            .transpose()
    }

    pub fn selection_ends(&self) -> Result<Option<TextEnds>> {
        self.selection_range()?
            .map(|range| self.ends_of(range))
            .transpose()
    }

    pub(crate) fn ends_of(&self, range: SelectionRange) -> Result<TextEnds> {
        let columns = self.grid_geometry()?.cols;
        let rows = i32::try_from(MAX_SELECTION_BYTES / (columns * MAX_CELL_BYTES))
            .unwrap_or(i32::MAX)
            .max(1);
        let SelectionRange {
            start,
            end,
            rectangle,
        } = range;
        let head_end = start.line.saturating_add(rows - 1);
        let tail_start = end.line.saturating_sub(rows - 1);
        let read = |from: Point, to: Point| {
            self.bounded_text_of(&sys::GhosttySelection {
                start: self.grid_ref(from)?,
                end: self.grid_ref(to)?,
                rectangle,
            })
        };
        let last_column = if rectangle { end.column } else { columns - 1 };
        let first_column = if rectangle { start.column } else { 0 };
        Ok(TextEnds {
            head: if head_end >= end.line {
                read(start, end)?
            } else {
                read(start, Point::new(head_end, last_column))?
            },
            tail: if tail_start <= start.line {
                read(start, end)?
            } else {
                read(Point::new(tail_start, first_column), end)?
            },
        })
    }

    pub fn last_command_part(&self, part: CommandPart) -> Result<Option<CommandText>> {
        if part == CommandPart::Output {
            return self.last_output();
        }
        if self.shows_alternate_screen()? {
            return Ok(None);
        }
        let Some(command) = self.last_command()? else {
            return Ok(None);
        };
        self.with_output(command, part)
    }

    fn with_output(
        &self,
        (rows, command): (PromptRows, CommandText),
        part: CommandPart,
    ) -> Result<Option<CommandText>> {
        if part != CommandPart::CommandAndOutput {
            return Ok(Some(command));
        }
        let below = rows.last + 1;
        let output = if below < self.screen_rows()? && self.prompt_row(below)? == PromptRow::None {
            self.derive_output(below)?
        } else {
            None
        };
        let Some(output) = output else {
            return Ok(Some(command));
        };
        let output = self.read_output(&output)?;
        if output.text.is_empty() {
            return Ok(Some(command));
        }
        let text = format!("{}\n{}", command.text, output.text);
        if text.len() > MAX_SELECTION_BYTES {
            return Err(too_large());
        }
        Ok(Some(CommandText {
            range: SelectionRange {
                end: output.range.end,
                ..command.range
            },
            text,
        }))
    }

    fn command_at(&self, line: i32) -> Result<Option<(PromptRows, CommandText)>> {
        let on_prompt = self.prompt_row(line)? != PromptRow::None;
        if !on_prompt {
            let Some(output) = self.derive_output(line)? else {
                return Ok(None);
            };
            let range = self.selection_range_of(&output)?;
            if line < range.start.line || line > range.end.line {
                return Ok(None);
            }
            if self.last_output_start_line()?.is_some_and(|start| line >= start) {
                return self.last_command();
            }
        }
        let Some(rows) = self.prompt_rows_at_or_above(line)? else {
            return Ok(None);
        };
        if self.current_prompt_line()?.is_some_and(|current| rows.first >= current) {
            return Ok(None);
        }
        Ok(self.typed_in(&rows)?.map(|command| (rows, command)))
    }

    pub(crate) fn last_command(&self) -> Result<Option<(PromptRows, CommandText)>> {
        let oldest = self.oldest_line()?;
        if let Some(started) = &self.last_output_start {
            let Some(start) = started.now()? else {
                return Ok(None);
            };
            let above = self.point_from_grid_ref(&start)?.line - 1;
            if self.screen_was_cleared(above + 1)?
                || above < oldest
                || self.prompt_row(above)? == PromptRow::None
            {
                return Ok(None);
            }
            let Some(rows) = self.prompt_rows_at_or_above(above)? else {
                return Ok(None);
            };
            return Ok(self.typed_in(&rows)?.map(|command| (rows, command)));
        }
        let mut line = match self.current_prompt_line()? {
            Some(prompt) => prompt - 1,
            None => self.cursor_line()?,
        };
        while line >= oldest {
            let Some(rows) = self.prompt_rows_at_or_above(line)? else {
                return Ok(None);
            };
            line = rows.first - 1;
            if let Some(command) = self.typed_in(&rows)? {
                return Ok(Some((rows, command)));
            }
        }
        Ok(None)
    }

    pub(crate) fn prompt_rows_at_or_above(&self, line: i32) -> Result<Option<PromptRows>> {
        let oldest = self.oldest_line()?;
        let mut last = line;
        while self.prompt_row(last)? == PromptRow::None {
            if last == oldest {
                return Ok(None);
            }
            last -= 1;
        }
        let mut first = last;
        while self.prompt_row(first)? != PromptRow::Start {
            if first == oldest {
                return Ok(None);
            }
            first -= 1;
        }
        let rows = self.screen_rows()?;
        while last + 1 < rows && self.prompt_row(last + 1)? == PromptRow::Continuation {
            last += 1;
        }
        Ok(Some(PromptRows { first, last }))
    }

    pub(crate) fn typed_in(&self, rows: &PromptRows) -> Result<Option<CommandText>> {
        let mut text = String::new();
        let mut range: Option<SelectionRange> = None;
        let mut line = rows.first;
        while line <= rows.last {
            let unmarked = self.is_unmarked(line)?;
            let mut typed = self.typed_columns(line)?;
            let mut end = line;
            while end < rows.last && self.row_wraps(end)? {
                end += 1;
                if let Some((first, last)) = self.typed_columns(end)? {
                    let start = typed.map_or(first, |(start, _)| start);
                    typed = Some((start, last));
                }
            }
            line = end + 1;
            let part = match typed {
                Some((start, end)) => SelectionRange {
                    start,
                    end,
                    rectangle: false,
                },
                None if range.is_some() => {
                    text.push('\n');
                    continue;
                }
                None => continue,
            };
            if range.is_some() {
                text.push('\n');
            }
            let typed = self.bounded_text_of(&sys::GhosttySelection {
                start: self.grid_ref(part.start)?,
                end: self.grid_ref(part.end)?,
                rectangle: false,
            })?;
            text.push_str(if unmarked {
                without_drawn_prompt(&typed)
            } else {
                &typed
            });
            if text.len() > MAX_SELECTION_BYTES {
                return Err(too_large());
            }
            range = Some(SelectionRange {
                start: range.map_or(part.start, |range| range.start),
                ..part
            });
        }
        let text = without_padding(&text);
        Ok(range
            .filter(|_| !text.is_empty())
            .map(|range| CommandText {
                range,
                text,
            }))
    }

    fn typed_columns(&self, line: i32) -> Result<Option<(Point, Point)>> {
        let columns = self.grid_geometry()?.cols;
        let mut typed: Option<(usize, usize)> = None;
        let mut before_gap = None;
        let mut last_written = None;
        for column in 0..columns {
            let content = cell_content(&self.grid_ref(Point::new(line, column))?)?;
            match content {
                CellContent::Prompt => {
                    typed = None;
                    before_gap = None;
                }
                CellContent::Typed => {
                    if last_written.is_some_and(|last| column - last > RIGHT_PROMPT_GAP) {
                        before_gap = Some(typed);
                    }
                    typed = Some((typed.map_or(column, |(first, _)| first), column));
                }
                CellContent::Other => continue,
            }
            last_written = Some(column);
        }
        if let (Some(left), Some((_, last))) = (before_gap, typed)
            && last + RIGHT_PROMPT_MARGIN >= columns
        {
            typed = left;
        }
        Ok(typed.map(|(first, last)| (Point::new(line, first), Point::new(line, last))))
    }

    fn output_at(&self, line: i32) -> Result<Option<CommandText>> {
        self.output_around(line)?
            .map(|(output, _)| self.read_output(&output))
            .transpose()
    }

    pub(crate) fn output_range_at(&self, line: i32) -> Result<Option<SelectionRange>> {
        Ok(self.output_around(line)?.map(|(_, range)| range))
    }

    fn output_around(
        &self,
        line: i32,
    ) -> Result<Option<(sys::GhosttySelection, SelectionRange)>> {
        let Some(output) = self.derive_output(line)? else {
            return Ok(None);
        };
        let range = self.selection_range_of(&output)?;
        let around = line >= range.start.line && line <= range.end.line;
        Ok(around.then_some((output, range)))
    }

    fn last_output(&self) -> Result<Option<CommandText>> {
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
            let cursor = self.cursor_line()?;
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
                None => Ok(Some(self.screen_rows()? - 1)),
            };
        };
        let start = match start.now()? {
            Some(start) => self.point_from_grid_ref(&start)?.line,
            None => oldest,
        };
        Ok(Some(if self.screen_was_cleared(start)? {
            0
        } else {
            start
        }))
    }

    fn last_output_start_line(&self) -> Result<Option<i32>> {
        let Some(started) = &self.last_output_start else {
            return Ok(None);
        };
        started
            .now()?
            .map(|start| Ok(self.point_from_grid_ref(&start)?.line))
            .transpose()
    }

    fn screen_was_cleared(&self, last_output_start: i32) -> Result<bool> {
        let bottom = match self.current_prompt_line()? {
            Some(prompt) => prompt,
            None => self.cursor_line()?,
        };
        Ok(last_output_start > bottom)
    }

    fn cursor_line(&self) -> Result<i32> {
        terminal_get::<TerminalCursorY>(self.terminal.raw()).map(i32::from)
    }

    pub(crate) fn screen_rows(&self) -> Result<i32> {
        terminal_get::<TerminalRows>(self.terminal.raw()).map(i32::from)
    }

    pub(crate) fn prompt_row(&self, line: i32) -> Result<PromptRow> {
        let start = self.grid_ref(Point::new(line, 0))?;
        Ok(match prompt_row(&start)? {
            PromptRow::None if cell_content(&start)? == CellContent::Typed => {
                PromptRow::Continuation
            }
            row => row,
        })
    }

    fn is_unmarked(&self, line: i32) -> Result<bool> {
        prompt_row(&self.grid_ref(Point::new(line, 0))?).map(|row| row == PromptRow::None)
    }

    pub(crate) fn row_wraps(&self, line: i32) -> Result<bool> {
        row_flag(
            &self.grid_ref(Point::new(line, 0))?,
            sys::GhosttyRowData_GHOSTTY_ROW_DATA_WRAP,
        )
    }

    fn current_prompt_line(&self) -> Result<Option<i32>> {
        let raw = self.terminal.raw();
        if !terminal_get::<TerminalCursorAtPrompt>(raw)? {
            return Ok(None);
        }
        let cursor = i32::from(terminal_get::<TerminalCursorY>(raw)?);
        Ok(Some(cursor - i32::from(self.prompt_rows_above_cursor()?)))
    }

    pub(crate) fn oldest_line(&self) -> Result<i32> {
        i32::try_from(self.scrollback_rows()?)
            .map(|rows| -rows)
            .map_err(|_| GhosttyError::AbiMismatch("scrollback does not fit i32".into()))
    }

    pub(crate) fn derive_output(&self, line: i32) -> Result<Option<sys::GhosttySelection>> {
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

    pub(crate) fn read_output(&self, output: &sys::GhosttySelection) -> Result<CommandText> {
        Ok(CommandText {
            range: self.selection_range_of(output)?,
            text: self.bounded_text_of(output)?,
        })
    }
}

fn without_drawn_prompt(line: &str) -> &str {
    let (first, rest) = line.split_once(' ').unwrap_or((line, ""));
    let is_drawn = first == ">>" || (!first.is_empty() && first.chars().all(|c| !c.is_ascii()));
    if is_drawn { rest } else { line }
}

fn without_padding(text: &str) -> String {
    let padding = text.len() - text.trim_start_matches(' ').len();
    let unpadded = |line: &str| {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        line[spaces.min(padding)..].to_owned()
    };
    let lines: Vec<_> = text.lines().map(unpadded).collect();
    lines.join("\n").trim().to_owned()
}

fn too_large() -> GhosttyError {
    GhosttyError::LimitExceeded {
        resource: "command text",
        limit: MAX_SELECTION_BYTES,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
                .command_part_at(line, CommandPart::Output)
                .expect("output at a line")
                .map(|output| output.text)
        }

        fn last(&self) -> Option<String> {
            self.0
                .last_command_part(CommandPart::Output)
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
    fn the_ends_of_an_output_too_large_to_copy_are_its_first_and_last_rows() {
        let mut shell = Shell::new(100, 12);
        shell
            .0
            .set_scrollback_max_bytes(None)
            .expect("keep every row");
        let row = "x".repeat(90);
        let rows: String = (0..6_000).map(|at| format!("{at:05} {row}\r\n")).collect();
        shell.run("big", &rows);
        shell.run("after", "small\r\n");
        let line = -40;
        assert!(shell.0.command_part_at(line, CommandPart::Output).is_err());
        let ends = shell
            .0
            .output_ends_at(line)
            .expect("ends")
            .expect("an output");
        assert!(ends.head.starts_with("00000 x"));
        assert!(ends.head.lines().count() > 500);
        assert!(ends.tail.trim_end().ends_with(&format!("05999 {row}")));
        assert!(!ends.tail.contains("small"));

        shell.0.select_all().expect("select everything");
        let ends = shell
            .0
            .selection_ends()
            .expect("ends")
            .expect("a selection");
        assert!(ends.head.contains("big"));
        assert!(ends.tail.contains("small"));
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
        for output in [
            shell.0.last_command_part(CommandPart::Output),
            shell.0.command_part_at(0, CommandPart::Output),
        ] {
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

    const INPUT: &str = "\x1b]133;B\x07";

    fn command_and_both(shell: &Shell, line: i32) -> (Option<String>, Option<String>) {
        let part = |part| {
            shell
                .0
                .command_part_at(line, part)
                .expect("a part of the command")
                .map(|part| part.text)
        };
        (
            part(CommandPart::Command),
            part(CommandPart::CommandAndOutput),
        )
    }

    fn last_command_and_both(shell: &Shell) -> (Option<String>, Option<String>) {
        let part = |part| {
            shell
                .0
                .last_command_part(part)
                .expect("a part of the last command")
                .map(|part| part.text)
        };
        (
            part(CommandPart::Command),
            part(CommandPart::CommandAndOutput),
        )
    }

    fn typed(command: &str) -> String {
        format!("{INPUT}{command}")
    }

    fn both(command: &str, both: &str) -> (Option<String>, Option<String>) {
        (some(command), some(both))
    }

    #[test]
    fn a_command_is_copied_without_its_prompt_from_its_line_or_its_output() {
        let mut shell = Shell::new(30, 12);
        shell.run(&typed("echo one"), "1a\r\n1b\r\n");
        shell.run(&typed("cd x"), "");
        shell.feed(&typed("half"));
        for shell in [&shell, &shell.reopened()] {
            for line in 0..=2 {
                assert_eq!(
                    command_and_both(shell, line),
                    both("echo one", "echo one\n1a\n1b"),
                    "line {line}"
                );
            }
            assert_eq!(command_and_both(shell, 3), both("cd x", "cd x"));
            assert_eq!(last_command_and_both(shell), both("cd x", "cd x"));
            for line in [4, 5, 11] {
                assert_eq!(command_and_both(shell, line), (None, None), "line {line}");
            }
        }
        let range = shell
            .0
            .command_part_at(1, CommandPart::CommandAndOutput)
            .expect("the command")
            .expect("a command")
            .range;
        assert_eq!((range.start, range.end.line), (Point::new(0, 2), 2));
    }

    #[test]
    fn a_command_over_several_lines_keeps_its_line_breaks_only() {
        let mut shell = Shell::new(12, 14);
        shell.feed("\r\n~/work\r\n$ ");
        let next = "\r\n\x1b]133;P;k=s\x07> \x1b]133;B\x07";
        shell.run(
            &typed(&format!("for i in 1 2; do{next}  echo $i{next}done")),
            "1\r\n2\r\n",
        );
        let command = "for i in 1 2; do\n  echo $i\ndone";
        for shell in [&shell, &shell.reopened()] {
            for line in 0..=7 {
                assert_eq!(
                    command_and_both(shell, line),
                    both(command, &format!("{command}\n1\n2")),
                    "line {line}"
                );
            }
        }
        shell.resize(40, 14);
        assert_eq!(
            last_command_and_both(&shell),
            both(command, &format!("{command}\n1\n2"))
        );
    }

    #[test]
    fn powershell_lines_lose_the_continuation_prompt_it_draws_itself() {
        for drawn in [">>", "\u{2219}"] {
            let mut shell = Shell::new(24, 9);
            shell.run(
                &format!(
                    "{INPUT}foreach ($i in 1) {{\x1b[2;1H{drawn} echo '>> $i'\x1b[3;1H{drawn}\x1b[4;1H{drawn} }}"
                ),
                "1\r\n",
            );
            let command = "foreach ($i in 1) {\necho '>> $i'\n\n}";
            for line in 0..=4 {
                assert_eq!(
                    command_and_both(&shell, line),
                    both(command, &format!("{command}\n1")),
                    "line {line}"
                );
            }
        }
        let mut shell = Shell::new(24, 9);
        shell.run(&format!("{INPUT}ls |\x1b[2;1Hsort -Unique"), "");
        assert_eq!(last_command_and_both(&shell).0, some("ls |\nsort -Unique"));
    }

    #[test]
    fn lines_a_shell_aligned_under_its_prompt_lose_the_same_padding() {
        let mut shell = Shell::new(24, 9);
        let command = "  for i in 1\r\n      echo $i\r\n  end";
        shell.run(&typed(command), "1\r\n");
        assert_eq!(
            last_command_and_both(&shell).0,
            some("for i in 1\n    echo $i\nend")
        );
    }

    #[test]
    fn a_right_prompt_is_no_part_of_the_command() {
        let mut shell = Shell::new(30, 9);
        let right = "\x1b[25G12:00\r\x1b[2C";
        shell.run(&format!("{INPUT}{right}ls -l"), "a\r\n");
        shell.feed(&format!("{INPUT}{right}\r\n{PROMPT}"));
        shell.run(&format!("{INPUT}{right}echo a\x1b[4Cb"), "");
        assert_eq!(command_and_both(&shell, 0), both("ls -l", "ls -l\na"));
        assert_eq!(command_and_both(&shell, 2), (None, None));
        assert_eq!(command_and_both(&shell, 3).0, some("echo a    b"));
    }

    #[test]
    fn a_prompt_that_never_ends_gives_its_output_but_no_command() {
        let mut shell = Shell::new(30, 6);
        shell.run("ls", "a\r\n");
        assert_eq!(command_and_both(&shell, 1), (None, None));
        assert_eq!(last_command_and_both(&shell), (None, None));
        assert_eq!(shell.at(1), some("a"));
    }

    #[test]
    fn the_last_command_is_never_an_older_one() {
        let mut shell = Shell::new(20, 5);
        assert_eq!(last_command_and_both(&shell), (None, None));
        shell.run(&typed("one"), "1a\r\n1b\r\n1c\r\n1d\r\n1e\r\n");
        shell.feed(&format!("{INPUT}\r\n{PROMPT}{INPUT}\r\n{PROMPT}"));
        assert_eq!(
            last_command_and_both(&shell),
            both("one", "one\n1a\n1b\n1c\n1d\n1e")
        );
        assert_eq!(
            last_command_and_both(&shell.reopened()),
            last_command_and_both(&shell)
        );
        shell.run(&typed("clear; ls"), "\x1b[H\x1b[2J\x1b[3Ja\r\nb\r\n");
        assert_eq!(last_command_and_both(&shell), (None, None));
        shell.start(&typed("vim"));
        shell.feed("\x1b[?1049hfull");
        assert_eq!(last_command_and_both(&shell), (None, None));
        assert_eq!(command_and_both(&shell, 0), (None, None));
    }
}
