use std::collections::VecDeque;
use std::time::Instant;

use paneflow_api::methods::recent_commands::{CommandOutcome, RecentCommand, RecentCommandsResult};
use paneflow_terminal_ghostty as ghostty;

const MAX_COMMANDS: usize = 200;
const MAX_COMMAND_BYTES: usize = 16 * 1024;
const MAX_LISTED_BYTES: usize = 160;

#[derive(Debug)]
struct Kept {
    id: u64,
    text: String,
    outcome: CommandOutcome,
    exit_code: Option<i32>,
    started_at: Instant,
    started_at_ms: u64,
    ended_at: Option<Instant>,
    cwd: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct RecentCommands {
    kept: VecDeque<Kept>,
    next: u64,
    places: Vec<(u64, ghostty::Point)>,
}

impl RecentCommands {
    pub(crate) fn started(&mut self, terminal: &mut ghostty::DisplayTerminal) {
        self.end(CommandOutcome::Unknown, None);
        let id = self.next;
        let text = match terminal.mark_running_command(id) {
            Ok(Some(text)) if text.len() <= MAX_COMMAND_BYTES => text,
            Ok(_) => return,
            Err(error) => {
                log::warn!("paneflow-host: a command could not be kept in the list: {error}");
                return;
            }
        };
        self.next += 1;
        self.kept.push_back(Kept {
            id,
            text,
            outcome: CommandOutcome::Running,
            exit_code: None,
            started_at: Instant::now(),
            started_at_ms: crate::manifest::now_ms(),
            ended_at: None,
            cwd: terminal.program_facts().working_directory,
        });
        if self.kept.len() > MAX_COMMANDS {
            self.kept.pop_front();
        }
        if let Some(oldest) = self.kept.front() {
            terminal.forget_command_marks_before(oldest.id);
        }
    }

    pub(crate) fn ended(&mut self, exit_code: Option<i32>) {
        let outcome = match exit_code {
            None => CommandOutcome::Unknown,
            Some(0) => CommandOutcome::Succeeded,
            Some(code) if crate::long_command::was_interrupted(code) => CommandOutcome::Interrupted,
            Some(_) => CommandOutcome::Failed,
        };
        self.end(outcome, exit_code);
    }

    fn end(&mut self, outcome: CommandOutcome, exit_code: Option<i32>) {
        if let Some(running) = self
            .kept
            .back_mut()
            .filter(|command| command.outcome == CommandOutcome::Running)
        {
            running.outcome = outcome;
            running.exit_code = exit_code;
            running.ended_at = Some(Instant::now());
        }
    }

    pub(crate) fn keep_places(&mut self, terminal: &ghostty::DisplayTerminal) {
        self.places = terminal.command_places().unwrap_or_default();
    }

    pub(crate) fn put_back(&mut self, terminal: &mut ghostty::DisplayTerminal) {
        if let Err(error) = terminal.mark_commands_at(&std::mem::take(&mut self.places)) {
            log::warn!("paneflow-host: the listed commands lost their places: {error}");
        }
    }

    pub(crate) fn list(
        &self,
        terminal: &ghostty::DisplayTerminal,
        only: Option<u64>,
        redact: impl Fn(&mut String),
    ) -> ghostty::Result<RecentCommandsResult> {
        let texts = self
            .kept
            .iter()
            .map(|command| (command.id, command.text.as_str()));
        let shown = terminal.shown_commands(texts)?;
        let mut commands = Vec::new();
        for kept in self.kept.iter().rev() {
            if only.is_some_and(|only| only != kept.id) {
                continue;
            }
            let line = shown.get(&kept.id).copied();
            let mut command = kept.text.clone();
            redact(&mut command);
            let cut = only.is_none() && command.len() > MAX_LISTED_BYTES;
            if cut {
                command.truncate(command.floor_char_boundary(MAX_LISTED_BYTES));
            }
            let prompts_below = match (only, line) {
                (Some(_), Some(line)) => Some(terminal.prompts_below(line)? as u64),
                _ => None,
            };
            let lasted = kept
                .ended_at
                .unwrap_or_else(Instant::now)
                .saturating_duration_since(kept.started_at);
            commands.push(RecentCommand {
                id: kept.id,
                command,
                cut,
                outcome: kept.outcome,
                exit_code: kept.exit_code,
                started_at_ms: kept.started_at_ms,
                duration_ms: u64::try_from(lasted.as_millis()).unwrap_or(u64::MAX),
                cwd: kept.cwd.clone(),
                shown: line.is_some(),
                prompts_below,
            });
        }
        Ok(RecentCommandsResult {
            commands,
            cwd: terminal.program_facts().working_directory,
        })
    }
}
