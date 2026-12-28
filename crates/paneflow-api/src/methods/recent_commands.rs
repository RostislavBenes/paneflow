use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecentCommandsParams {
    #[schemars(description = "The session id")]
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Return only this command, with its full text and its place")]
    pub id: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "interrupted: Ctrl+C or Ctrl+Z ended it. unknown: the shell showed its prompt again without an exit code."
)]
pub enum CommandOutcome {
    Running,
    Succeeded,
    Failed,
    Interrupted,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecentCommand {
    #[schemars(description = "Counts up within one launch of the session")]
    pub id: u64,
    #[schemars(
        description = "The command as typed; cut in the list, where `cut` says so, and whole when asked for by id"
    )]
    pub command: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[schemars(description = "Whether `command` holds only the start of the command")]
    pub cut: bool,
    pub outcome: CommandOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[schemars(description = "When it started, in Unix milliseconds by the server's clock")]
    pub started_at_ms: u64,
    #[schemars(description = "How long it ran, or has been running")]
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The directory it started in; absent when the shell reports none")]
    pub cwd: Option<String>,
    #[schemars(description = "Whether the terminal still holds the command")]
    pub shown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "How many prompts the terminal holds below the command; only when asked for by id"
    )]
    pub prompts_below: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecentCommandsResult {
    #[schemars(description = "Newest first")]
    pub commands: Vec<RecentCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "The directory the shell is in; absent when it reports none")]
    pub cwd: Option<String>,
}
