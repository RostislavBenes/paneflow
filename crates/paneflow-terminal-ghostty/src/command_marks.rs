use std::collections::{BTreeMap, BTreeSet};

use crate::client_pointer::TrackedCell;
use crate::command_output::PromptRows;
use crate::engine::DisplayTerminal;
use crate::screen_format::PromptRow;
use crate::{CommandText, Point, Result, SelectionRange, TextEnds};

const NEARBY_PROMPTS: usize = 3;

#[derive(Default)]
pub(crate) struct CommandMarks(BTreeMap<u64, TrackedCell>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundCommand {
    pub range: SelectionRange,
    output: Option<SelectionRange>,
}

impl DisplayTerminal {
    pub fn mark_running_command(&mut self, id: u64) -> Result<Option<String>> {
        if self.shows_alternate_screen()? {
            return Ok(None);
        }
        let Some((_, command)) = self.last_command()? else {
            return Ok(None);
        };
        let mark = self.track(command.range.start)?;
        self.command_marks.0.insert(id, mark);
        Ok(Some(command.text))
    }

    pub fn forget_command_marks_before(&mut self, id: u64) {
        self.command_marks.0 = self.command_marks.0.split_off(&id);
    }

    pub fn command_places(&self) -> Result<Vec<(u64, Point)>> {
        let mut places = Vec::new();
        for (id, mark) in &self.command_marks.0 {
            if let Some(cell) = mark.now()? {
                places.push((*id, self.point_from_grid_ref(&cell)?));
            }
        }
        Ok(places)
    }

    pub fn mark_commands_at(&mut self, places: &[(u64, Point)]) -> Result<()> {
        for (id, point) in places {
            let mark = self.track(*point)?;
            self.command_marks.0.insert(*id, mark);
        }
        Ok(())
    }

    pub fn shown_commands<'a>(
        &self,
        commands: impl DoubleEndedIterator<Item = (u64, &'a str)>,
    ) -> Result<BTreeMap<u64, i32>> {
        let mut shown = BTreeMap::new();
        if self.shows_alternate_screen()? {
            return Ok(shown);
        }
        let mut taken = BTreeSet::new();
        for (id, text) in commands.rev() {
            let Some(cell) = self
                .command_marks
                .0
                .get(&id)
                .map(TrackedCell::now)
                .transpose()?
                .flatten()
            else {
                continue;
            };
            let line = self.point_from_grid_ref(&cell)?.line;
            if self.prompt_row(line)? == PromptRow::None {
                continue;
            }
            let Some(rows) = self.prompt_rows_at_or_above(line)? else {
                continue;
            };
            let holds = self
                .typed_in(&rows)?
                .is_some_and(|command| command.text == text);
            if holds && taken.insert(rows.first) {
                shown.insert(id, rows.first);
            }
        }
        Ok(shown)
    }

    pub fn prompts_below(&self, line: i32) -> Result<usize> {
        let mut prompts = 0;
        for below in line + 1..self.screen_rows()? {
            if self.prompt_row(below)? == PromptRow::Start {
                prompts += 1;
            }
        }
        Ok(prompts)
    }

    pub fn find_command(&self, prompts_below: usize, text: &str) -> Result<Option<FoundCommand>> {
        if self.shows_alternate_screen()? {
            return Ok(None);
        }
        let mut nearest: Option<(usize, PromptRows, CommandText)> = None;
        let mut prompts = 0;
        let mut line = self.screen_rows()? - 1;
        let oldest = self.oldest_line()?;
        while line >= oldest && prompts <= prompts_below + NEARBY_PROMPTS {
            if self.prompt_row(line)? == PromptRow::Start {
                let distance = prompts.abs_diff(prompts_below);
                let is_nearer = nearest
                    .as_ref()
                    .is_none_or(|(nearest, ..)| distance < *nearest);
                if distance <= NEARBY_PROMPTS
                    && is_nearer
                    && let Some(rows) = self.prompt_rows_at_or_above(line)?
                    && let Some(command) = self.typed_in(&rows)?
                    && command.text == text
                {
                    nearest = Some((distance, rows, command));
                }
                prompts += 1;
            }
            line -= 1;
        }
        nearest
            .map(|(_, rows, command)| {
                Ok(FoundCommand {
                    range: command.range,
                    output: self.output_below(&rows)?,
                })
            })
            .transpose()
    }

    fn output_below(&self, rows: &PromptRows) -> Result<Option<SelectionRange>> {
        let below = rows.last + 1;
        if below >= self.screen_rows()? || self.prompt_row(below)? != PromptRow::None {
            return Ok(None);
        }
        self.derive_output(below)?
            .map(|output| self.selection_range_of(&output))
            .transpose()
    }

    pub fn output_of(&self, command: &FoundCommand) -> Result<Option<CommandText>> {
        let Some(range) = &command.output else {
            return Ok(None);
        };
        let Some(output) = self.derive_output(range.start.line)? else {
            return Ok(None);
        };
        let output = self.read_output(&output)?;
        Ok((!output.text.trim().is_empty()).then_some(output))
    }

    pub fn output_ends_of(&self, command: &FoundCommand) -> Result<Option<TextEnds>> {
        command
            .output
            .clone()
            .map(|range| self.ends_of(range))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TerminalAppearance, WindowSize};

    const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

    struct Shell {
        server: DisplayTerminal,
        window: DisplayTerminal,
        commands: Vec<(u64, String)>,
    }

    impl Shell {
        fn new(rows: usize, history: usize) -> Self {
            let terminal = || {
                let size = WindowSize::new(40, rows, 8, 16).expect("valid terminal size");
                DisplayTerminal::new(size, history, TerminalAppearance::default())
                    .expect("terminal must initialize")
            };
            let mut shell = Self {
                server: terminal(),
                window: terminal(),
                commands: Vec::new(),
            };
            shell.feed(PROMPT);
            shell
        }

        fn feed(&mut self, output: &str) {
            self.server.feed(output.as_bytes()).expect("server output");
            self.window.feed(output.as_bytes()).expect("window output");
        }

        fn run(&mut self, command: &str, output: &str) {
            self.feed(&format!("{command}\r\n\x1b]133;C\x07"));
            let id = self.commands.len() as u64;
            let text = self
                .server
                .mark_running_command(id)
                .expect("mark the command")
                .expect("a command");
            assert_eq!(text, command);
            self.commands.push((id, text));
            self.feed(&format!("{output}\x1b]133;D;0\x07{PROMPT}"));
        }

        fn shown(&self) -> BTreeMap<u64, i32> {
            let commands = self.commands.iter().map(|(id, text)| (*id, text.as_str()));
            self.server.shown_commands(commands).expect("the places")
        }

        fn found(&self, id: u64) -> Option<(i32, Option<String>)> {
            let line = *self.shown().get(&id)?;
            let below = self.server.prompts_below(line).expect("prompts");
            let text = &self.commands[id as usize].1;
            let command = self.window.find_command(below, text).expect("a search")?;
            let output = self.window.output_of(&command).expect("an output");
            Some((command.range.start.line, output.map(|output| output.text)))
        }
    }

    #[test]
    fn a_window_finds_each_run_of_a_command_with_its_own_output() {
        let mut shell = Shell::new(6, 1_000);
        shell.run("make", "one\r\n");
        shell.run("cd x", "");
        shell.feed(&format!("\r\n{PROMPT}"));
        shell.run("make", "two\r\nthree\r\n");
        let outputs: Vec<_> = (0..3)
            .map(|id| shell.found(id).expect("still shown").1)
            .collect();
        assert_eq!(
            outputs,
            [Some("one".into()), None, Some("two\nthree".into())]
        );
        assert!(shell.found(0).unwrap().0 < shell.found(2).unwrap().0);
    }

    #[test]
    fn a_cleared_command_is_gone_and_does_not_point_at_the_next_run() {
        let mut shell = Shell::new(6, 1_000);
        shell.run("ls", "old\r\n");
        shell.run("clear", "\x1b[H\x1b[2J\x1b[3J");
        shell.run("ls", "new\r\n");
        assert_eq!(shell.shown().keys().copied().collect::<Vec<_>>(), [2]);
        assert_eq!(shell.found(2).unwrap().1.as_deref(), Some("new"));
    }

    #[test]
    fn a_command_pushed_out_of_the_history_is_gone() {
        let mut shell = Shell::new(5, 10);
        shell.run("first", "a\r\n");
        shell.run("flood", &"row\r\n".repeat(3_000));
        shell.run("last", "b\r\n");
        assert_eq!(shell.shown().keys().copied().collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn marks_put_back_at_their_places_still_find_their_commands() {
        let mut shell = Shell::new(6, 1_000);
        shell.run("one", "1\r\n");
        shell.run("two", "2\r\n");
        let places = shell.server.command_places().expect("places");
        let before = shell.shown();
        shell.server.forget_command_marks_before(u64::MAX);
        assert!(shell.shown().is_empty());
        shell.server.mark_commands_at(&places).expect("marks");
        assert_eq!(shell.shown(), before);
    }

    #[test]
    fn a_window_one_prompt_behind_still_finds_the_command() {
        let mut shell = Shell::new(6, 1_000);
        shell.run("one", "1\r\n");
        shell.server
            .feed(format!("\r\n{PROMPT}").as_bytes())
            .expect("server output");
        assert_eq!(shell.found(0).unwrap().1.as_deref(), Some("1"));
    }
}
