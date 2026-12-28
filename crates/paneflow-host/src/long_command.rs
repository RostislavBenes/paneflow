use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use paneflow_terminal_ghostty::program_status::MAX_TITLE_BYTES;
use paneflow_terminal_ghostty::{ProgramStatusReport, ProgramStatusState};

const UNKNOWN_COMMAND: &str = "Command";
const CUT_MARK: &str = "…";
const INTERRUPTED: [i32; 3] = [130, 148, 0xC000_013A_u32.cast_signed()];

#[derive(Debug)]
pub(crate) struct RunningCommand {
    started_at: Instant,
    reports_before: u64,
    title: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct LongCommands {
    settings: Option<PathBuf>,
    running: Option<RunningCommand>,
}

impl LongCommands {
    pub(crate) fn configured_by(settings: Option<&Path>) -> Self {
        Self {
            settings: settings.map(Path::to_path_buf),
            running: None,
        }
    }

    pub(crate) fn started(&mut self, now: Instant, reports_before: u64) {
        self.running = Some(RunningCommand {
            started_at: now,
            reports_before,
            title: None,
        });
    }

    pub(crate) fn forget(&mut self) {
        self.running = None;
    }

    pub(crate) fn wants_a_title(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.title.is_none())
    }

    pub(crate) fn name(&mut self, command: Option<&str>) {
        if let Some(running) = &mut self.running {
            running.title = Some(
                command
                    .and_then(title_of)
                    .unwrap_or_else(|| UNKNOWN_COMMAND.to_owned()),
            );
        }
    }

    pub(crate) fn ended(
        &mut self,
        now: Instant,
        exit_code: Option<i32>,
        reports: u64,
    ) -> Option<ProgramStatusReport> {
        let running = self.running.take()?;
        let elapsed = now.saturating_duration_since(running.started_at);
        if elapsed < paneflow_config::schema::SHORTEST_LONG_COMMAND
            || running.reports_before != reports
            || exit_code.is_some_and(was_interrupted)
            || elapsed < self.threshold()?
        {
            return None;
        }
        let failed = exit_code.filter(|code| *code != 0);
        let lasted = duration_text(elapsed);
        Some(ProgramStatusReport {
            state: if failed.is_some() {
                ProgramStatusState::Error
            } else {
                ProgramStatusState::Done
            },
            kind: None,
            progress: None,
            id: String::new(),
            app: String::new(),
            title: running.title.unwrap_or_else(|| UNKNOWN_COMMAND.to_owned()),
            message: failed
                .map_or_else(|| lasted.clone(), |code| format!("exit {code} · {lasted}")),
        })
    }

    fn threshold(&self) -> Option<Duration> {
        paneflow_config::loader::load_config_from_path(self.settings.as_deref()?)
            .notifications
            .long_command_after()
    }

    #[cfg(test)]
    pub(crate) fn backdate(&mut self, by: Duration) {
        let running = self.running.as_mut().expect("a running command");
        running.started_at = running.started_at.checked_sub(by).expect("an earlier time");
    }
}

pub(crate) fn was_interrupted(exit_code: i32) -> bool {
    INTERRUPTED.contains(&exit_code)
}

fn title_of(command: &str) -> Option<String> {
    let mut lines = command.trim().lines();
    let first = crate::program_status::one_line(lines.next()?)?;
    let room = MAX_TITLE_BYTES - CUT_MARK.len();
    if first.len() <= room && lines.next().is_none() {
        return Some(first);
    }
    let end = first.floor_char_boundary(room);
    Some(format!("{}{CUT_MARK}", first[..end].trim_end()))
}

pub fn duration_text(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => format!("{rest}s"),
        (0, _) => format!("{minutes}m {rest}s"),
        _ => format!("{hours}h {minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended_after(
        seconds: u64,
        exit_code: Option<i32>,
        config: &str,
    ) -> Option<ProgramStatusReport> {
        let home = tempfile::tempdir().unwrap();
        let settings = home.path().join("paneflow.json");
        std::fs::write(&settings, config).unwrap();
        let mut commands = LongCommands::configured_by(Some(&settings));
        let now = Instant::now();
        commands.started(now, 3);
        commands.name(Some("cargo build"));
        commands.ended(now + Duration::from_secs(seconds), exit_code, 3)
    }

    #[test]
    fn a_command_is_reported_from_the_configured_length_on() {
        assert_eq!(ended_after(29, Some(0), "{}"), None);
        let done = ended_after(30, Some(0), "{}").expect("a report");
        assert_eq!(done.state, ProgramStatusState::Done);
        assert_eq!(
            (done.title.as_str(), done.message.as_str()),
            ("cargo build", "30s")
        );
        let ten = r#"{"notifications": {"long_command_seconds": 10}}"#;
        assert!(ended_after(10, None, ten).is_some());
        let off = r#"{"notifications": {"long_commands": false}}"#;
        assert_eq!(ended_after(3000, Some(0), off), None);
    }

    #[test]
    fn a_failure_names_its_code_and_an_interruption_stays_silent() {
        let failed = ended_after(134, Some(101), "{}").expect("a report");
        assert_eq!(failed.state, ProgramStatusState::Error);
        assert_eq!(failed.message, "exit 101 · 2m 14s");
        for code in INTERRUPTED {
            assert_eq!(ended_after(134, Some(code), "{}"), None, "{code}");
        }
    }

    #[test]
    fn a_program_that_reported_its_own_status_is_not_reported_again() {
        let home = tempfile::tempdir().unwrap();
        let mut commands = LongCommands::configured_by(Some(&home.path().join("none.json")));
        let now = Instant::now();
        commands.started(now, 3);
        assert_eq!(
            commands.ended(now + Duration::from_secs(90), Some(0), 4),
            None
        );
        assert_eq!(
            commands.ended(now + Duration::from_secs(90), Some(0), 3),
            None,
            "an end without a start"
        );
    }

    #[test]
    fn a_title_is_one_bounded_line() {
        assert_eq!(title_of("  make -j8 \n").as_deref(), Some("make -j8"));
        assert_eq!(title_of("for a in b\ndo").as_deref(), Some("for a in b…"));
        let long = title_of(&"ž".repeat(300)).expect("a title");
        assert!(long.len() <= MAX_TITLE_BYTES && long.ends_with(CUT_MARK));
        assert_eq!(title_of(" \n"), None);
    }

    #[test]
    fn a_duration_shows_its_two_largest_units() {
        let text = |seconds| duration_text(Duration::from_secs(seconds));
        assert_eq!(
            [text(45), text(134), text(7_260)],
            ["45s", "2m 14s", "2h 1m"]
        );
    }
}
