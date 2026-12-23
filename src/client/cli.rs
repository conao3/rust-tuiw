use crate::grammar::{CliError, GlobalArgs, emit, parse_string};
use crate::tmux::wrapper::{self, CaptureOptions};
use crate::types::{SessionId, is_valid_session_id};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Parser, Debug)]
#[command(
    name = "tuiw",
    version,
    about = "TUI applications wrapper with tmux for headless operation",
    subcommand_required = true,
    arg_required_else_help = true
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// tmux sessions that run TUI applications
    #[command(subcommand)]
    Session(SessionCommand),
}

#[derive(Subcommand, Debug)]
pub enum SessionCommand {
    /// Start a command in a new tmux session and print its session ID
    CreateSession(CreateSessionArgs),
    /// List tuiw sessions
    ListSessions(ListSessionsArgs),
    /// Show a session's metadata and active-window dimensions
    DescribeSession(SessionTargetArgs),
    /// Resize the active window of a session
    ResizeSession(ResizeSessionArgs),
    /// Send keys to a session
    SendKeys(SendKeysArgs),
    /// Capture the current screen of a session
    GetScreen(GetScreenArgs),
    /// Wait until the session screen matches a condition
    ///
    /// On success, prints `SessionId` and `Screen`: the visible screen, with colors
    /// stripped, from the same capture that satisfied the conditions. Exits 254 on
    /// timeout or when the session ends, and prints the last captured screen to stderr.
    WaitForScreen(WaitForScreenArgs),
    /// Kill a session
    DeleteSession(SessionTargetArgs),
}

#[derive(Args, Debug, Clone)]
pub struct CreateSessionArgs {
    /// Shell command to run in the session
    #[arg(long, value_name = "STRING", value_parser = parse_string)]
    pub command: Option<String>,
    /// Working directory (default: current directory)
    #[arg(long, value_name = "STRING", value_parser = parse_string)]
    pub cwd: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct ListSessionsArgs {}

#[derive(Args, Debug, Clone)]
pub struct SendKeysArgs {
    /// Session ID printed by create-session
    #[arg(long, value_name = "STRING", value_parser = parse_string)]
    pub session_id: Option<String>,
    /// Keys passed to tmux send-keys in order (literal text or key names such as Escape, C-c)
    #[arg(long, value_name = "STRING", num_args = 1.., value_parser = parse_string, conflicts_with = "text")]
    pub keys: Option<Vec<String>>,
    /// Send text verbatim, including strings such as Down or --example
    #[arg(long, value_name = "STRING", allow_hyphen_values = true)]
    pub text: Option<String>,
    /// Send Enter after the keys (default)
    #[arg(long, overrides_with = "no_newline")]
    pub newline: bool,
    /// Do not send Enter after the keys
    #[arg(long, overrides_with = "newline")]
    pub no_newline: bool,
}

#[derive(Args, Debug, Clone)]
pub struct GetScreenArgs {
    /// Session ID printed by create-session
    #[arg(long, value_name = "STRING", value_parser = parse_string)]
    pub session_id: Option<String>,
    /// Keep the ANSI color escape sequences (default)
    #[arg(long, overrides_with = "no_color")]
    pub color: bool,
    /// Strip the ANSI color escape sequences
    #[arg(long, overrides_with = "color")]
    pub no_color: bool,
    /// Include scrollback history above the visible screen
    #[arg(long, overrides_with = "no_history")]
    pub history: bool,
    /// Capture only the visible screen (default)
    #[arg(long, overrides_with = "history")]
    pub no_history: bool,
    /// Join wrapped lines into a single line
    #[arg(long, overrides_with = "no_join_lines")]
    pub join_lines: bool,
    /// Preserve wrapped line breaks (default)
    #[arg(long, overrides_with = "join_lines")]
    pub no_join_lines: bool,
}

#[derive(Args, Debug, Clone)]
pub struct WaitForScreenArgs {
    /// Session ID printed by create-session
    #[arg(long, value_name = "STRING", value_parser = parse_string)]
    pub session_id: Option<String>,
    /// Wait until the scrollback plus the visible screen (wrapped lines joined, colors
    /// stripped) contains this literal substring. True at once when it is already there:
    /// the echoed command line and earlier output count (see --only-new)
    #[arg(long, value_name = "STRING", allow_hyphen_values = true)]
    pub contains: Option<String>,
    /// With --contains, wait until the text appears after this call started: succeed when
    /// a capture holds more occurrences than the lowest count seen since the start. Use it
    /// to send a command and then wait for its output
    #[arg(long, overrides_with = "no_only_new")]
    pub only_new: bool,
    /// --contains also matches text that was already there (default)
    #[arg(long, overrides_with = "only_new")]
    pub no_only_new: bool,
    /// Wait until the visible screen stays unchanged for this many milliseconds
    #[arg(long, value_name = "INTEGER")]
    pub idle_ms: Option<u64>,
    /// Maximum time to wait in milliseconds (default: 10000)
    #[arg(long, value_name = "INTEGER")]
    pub timeout_ms: Option<u64>,
}

#[derive(Args, Debug, Clone)]
pub struct SessionTargetArgs {
    /// Session ID printed by create-session
    #[arg(long, value_name = "STRING", value_parser = parse_string)]
    pub session_id: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct ResizeSessionArgs {
    #[command(flatten)]
    pub target: SessionTargetArgs,
    /// New window width in columns (1-1000)
    #[arg(long, value_name = "INTEGER", value_parser = clap::value_parser!(u16).range(1..=1000))]
    pub width: Option<u16>,
    /// New window height in rows (1-1000)
    #[arg(long, value_name = "INTEGER", value_parser = clap::value_parser!(u16).range(1..=1000))]
    pub height: Option<u16>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct CreateSessionOutput {
    pub session_id: String,
}

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct SessionSummary {
    pub session_id: String,
    pub command: String,
    pub cwd: String,
}

impl From<wrapper::SessionMetadata> for SessionSummary {
    fn from(meta: wrapper::SessionMetadata) -> Self {
        Self {
            session_id: meta.id,
            command: meta.command,
            cwd: meta.cwd,
        }
    }
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct DescribeSessionOutput {
    #[serde(flatten)]
    pub session: SessionSummary,
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct ListSessionsOutput {
    pub sessions: Vec<SessionSummary>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct GetScreenOutput {
    pub session_id: String,
    pub screen: String,
}

fn required<T>(value: Option<T>, name: &str) -> Result<T, CliError> {
    value.ok_or_else(|| CliError::Param(format!("--{name} is required")))
}

const ECHOED_VALUE_MAX_CHARS: usize = 64;

fn validated_session_id(value: Option<String>) -> Result<String, CliError> {
    let session_id = required(value, "session-id")?;
    if !is_valid_session_id(&session_id) {
        return Err(invalid_session_id_error(&session_id));
    }
    Ok(session_id)
}

fn invalid_session_id_error(session_id: &str) -> CliError {
    let shown: String = session_id.chars().take(ECHOED_VALUE_MAX_CHARS).collect();
    let note = if shown.len() < session_id.len() {
        format!(" (first {ECHOED_VALUE_MAX_CHARS} characters)")
    } else {
        String::new()
    };
    CliError::Param(format!(
        "--session-id must be 8 lowercase hex characters (0-9, a-f), got: {shown:?}{note}"
    ))
}

fn target(err: anyhow::Error) -> CliError {
    CliError::Target(format!("{err:#}"))
}

fn ensure_tmux_available() -> Result<(), CliError> {
    wrapper::ensure_tmux_available().map_err(target)
}

fn missing_session(session_id: &str) -> CliError {
    CliError::Target(format!("session not found: {session_id}"))
}

fn print_output<T: Serialize>(global: &GlobalArgs, output: &T) -> Result<(), CliError> {
    let value = serde_json::to_value(output).map_err(|err| CliError::Other(err.to_string()))?;
    emit(global, &value);
    Ok(())
}

/// How long the command must stay blocked before `create-session` reports success.
const COMMAND_SETTLE_TIME: Duration = Duration::from_millis(50);
/// A command that is still alive after this long did not exit immediately, even
/// if it never blocks (provisional).
const COMMAND_SETTLE_LIMIT: Duration = Duration::from_secs(2);
const COMMAND_POLL_INTERVAL: Duration = Duration::from_millis(25);
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(50);
const WAIT_DEFAULT_TIMEOUT_MS: u64 = 10_000;

fn immediate_exit_error(command: &str) -> CliError {
    CliError::Target(format!("command exited immediately: {command}"))
}

/// Waits until the command has settled or exited. `new-session` returns before
/// the pane process has run, so elapsed time alone cannot tell a running command
/// from one that has not had CPU time to fail yet.
fn command_stays_alive(session_id: &str) -> Result<bool, CliError> {
    let start = Instant::now();
    let mut blocked_since: Option<Instant> = None;
    loop {
        match wrapper::command_state(session_id).map_err(target)? {
            wrapper::CommandState::Exited => return Ok(false),
            wrapper::CommandState::Busy => blocked_since = None,
            wrapper::CommandState::Blocked => {
                let since = *blocked_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= COMMAND_SETTLE_TIME {
                    return Ok(true);
                }
            }
        }
        if start.elapsed() >= COMMAND_SETTLE_LIMIT {
            return Ok(true);
        }
        std::thread::sleep(COMMAND_POLL_INTERVAL);
    }
}

/// Everything `create-session` does after `new-session` succeeded.
fn finish_create_session(
    global: &GlobalArgs,
    session_id: &str,
    command: &str,
    cwd: &str,
) -> Result<(), CliError> {
    if !wrapper::set_session_metadata(session_id, command, cwd).map_err(target)? {
        return Err(immediate_exit_error(command));
    }
    if !command_stays_alive(session_id)? {
        return Err(immediate_exit_error(command));
    }
    print_output(
        global,
        &CreateSessionOutput {
            session_id: session_id.to_string(),
        },
    )
}

/// Tracks `--contains` with `--only-new`: the lowest occurrence count seen so far.
#[derive(Debug, Default)]
struct NewTextTracker {
    lowest: Option<usize>,
}

impl NewTextTracker {
    fn observe(&mut self, count: usize) -> bool {
        match self.lowest {
            Some(lowest) if count > lowest => true,
            Some(lowest) => {
                self.lowest = Some(lowest.min(count));
                false
            }
            None => {
                self.lowest = Some(count);
                false
            }
        }
    }
}

fn wait_for_screen(global: &GlobalArgs, args: WaitForScreenArgs) -> Result<(), CliError> {
    let session_id = validated_session_id(args.session_id)?;
    if args.contains.is_none() && args.idle_ms.is_none() {
        return Err(CliError::Param(
            "at least one of --contains or --idle-ms is required".to_string(),
        ));
    }
    if args.only_new && args.contains.is_none() {
        return Err(CliError::Param(
            "--only-new requires --contains".to_string(),
        ));
    }
    if args.contains.as_deref() == Some("") {
        return Err(CliError::Param("--contains must not be empty".to_string()));
    }
    ensure_tmux_available()?;
    let timeout = Duration::from_millis(args.timeout_ms.unwrap_or(WAIT_DEFAULT_TIMEOUT_MS));
    let start = Instant::now();
    let mut last_visible: Option<String> = None;
    let mut unchanged_since: Option<Instant> = None;
    let mut new_text = NewTextTracker::default();

    loop {
        let capture = match wrapper::capture_for_wait(&session_id, args.contains.is_some()) {
            Ok(capture) => capture,
            Err(wrapper::WaitCaptureError::SessionGone) => {
                return Err(match last_visible {
                    None => missing_session(&session_id),
                    Some(screen) => CliError::Target(format!(
                        "wait-for-screen stopped because session {session_id} ended\n{screen}"
                    )),
                });
            }
            Err(wrapper::WaitCaptureError::Other(err)) => return Err(target(err)),
        };

        if last_visible.as_deref() != Some(capture.visible.as_str()) {
            last_visible = Some(capture.visible.clone());
            unchanged_since = Some(Instant::now());
        }

        let idle_ok = match args.idle_ms {
            None => true,
            Some(ms) => unchanged_since.is_some_and(|t| t.elapsed() >= Duration::from_millis(ms)),
        };

        let contains_ok = match args.contains.as_deref() {
            None => true,
            Some(needle) if args.only_new => {
                new_text.observe(capture.joined.matches(needle).count())
            }
            Some(needle) => capture.joined.contains(needle),
        };

        if idle_ok && contains_ok {
            return print_output(
                global,
                &GetScreenOutput {
                    session_id,
                    screen: capture.visible,
                },
            );
        }

        let elapsed = start.elapsed();
        if elapsed >= timeout {
            return Err(CliError::Target(format!(
                "wait-for-screen timed out after {} ms\n{}",
                timeout.as_millis(),
                capture.visible
            )));
        }

        std::thread::sleep(WAIT_POLL_INTERVAL.min(timeout - elapsed));
    }
}

pub fn run_client(cli: Cli) -> Result<(), CliError> {
    let global = cli.global;
    let Command::Session(command) = cli.command;
    match command {
        SessionCommand::CreateSession(args) => {
            let command = required(args.command, "command")?;
            if command.trim().is_empty() {
                return Err(CliError::Param(
                    "--command must not be empty or whitespace-only".to_string(),
                ));
            }
            ensure_tmux_available()?;
            let current =
                std::env::current_dir().map_err(|err| CliError::Other(err.to_string()))?;
            let cwd = current
                .join(args.cwd.as_deref().unwrap_or("."))
                .canonicalize()
                .map_err(|err| CliError::Target(format!("--cwd: {err}")))?;
            if !cwd.is_dir() {
                return Err(CliError::Target("--cwd is not a directory".to_string()));
            }
            let cwd_str = cwd.to_str().ok_or_else(|| {
                CliError::Target("--cwd does not resolve to a UTF-8 path".to_string())
            })?;

            let session_id = SessionId::new();

            wrapper::create_session(&session_id.0, &command, cwd_str).map_err(target)?;
            let result = finish_create_session(&global, &session_id.0, &command, cwd_str);
            if result.is_err() {
                // The ID was never printed, so nobody else can reach this session.
                let _ = wrapper::kill_session(&session_id.0);
            }
            result
        }
        SessionCommand::SendKeys(args) => {
            let session_id = validated_session_id(args.session_id)?;
            let (keys, literal) = match args.text {
                Some(text) => (vec![text], true),
                None => (required(args.keys, "keys or --text")?, false),
            };
            ensure_tmux_available()?;
            wrapper::send_input(&session_id, &keys, literal, !args.no_newline).map_err(target)
        }
        SessionCommand::ListSessions(_) => {
            ensure_tmux_available()?;
            let sessions = wrapper::list_sessions()
                .map_err(target)?
                .into_iter()
                .map(SessionSummary::from)
                .collect();
            print_output(&global, &ListSessionsOutput { sessions })
        }
        SessionCommand::DescribeSession(args) => {
            let session_id = validated_session_id(args.session_id)?;
            ensure_tmux_available()?;
            let info = wrapper::describe_session(&session_id)
                .map_err(target)?
                .ok_or_else(|| missing_session(&session_id))?;
            print_output(
                &global,
                &DescribeSessionOutput {
                    session: info.metadata.into(),
                    width: info.width,
                    height: info.height,
                },
            )
        }
        SessionCommand::ResizeSession(args) => {
            let session_id = validated_session_id(args.target.session_id)?;
            let width = required(args.width, "width")?;
            let height = required(args.height, "height")?;
            ensure_tmux_available()?;
            if !wrapper::resize_session(&session_id, width, height).map_err(target)? {
                return Err(missing_session(&session_id));
            }
            Ok(())
        }
        SessionCommand::GetScreen(args) => {
            let session_id = validated_session_id(args.session_id)?;
            ensure_tmux_available()?;
            let screen = wrapper::capture_pane(
                &session_id,
                CaptureOptions {
                    with_color: !args.no_color,
                    history: args.history,
                    join_lines: args.join_lines,
                },
            )
            .map_err(target)?;
            print_output(&global, &GetScreenOutput { session_id, screen })
        }
        SessionCommand::WaitForScreen(args) => wait_for_screen(&global, args),
        SessionCommand::DeleteSession(args) => {
            let session_id = validated_session_id(args.session_id)?;
            ensure_tmux_available()?;
            if !wrapper::kill_session(&session_id).map_err(target)? {
                return Err(missing_session(&session_id));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammar::{EXIT_PARAM, Parsed, parse};
    use std::ffi::OsString;

    fn argv(args: &[&str]) -> Vec<OsString> {
        std::iter::once("tuiw")
            .chain(args.iter().copied())
            .map(OsString::from)
            .collect()
    }

    fn run(args: &[&str]) -> Cli {
        match parse::<Cli>(argv(args)) {
            Parsed::Run(cli) => cli,
            Parsed::Exit(code) => panic!("exited with {code}"),
        }
    }

    fn exit_code(args: &[&str]) -> i32 {
        match parse::<Cli>(argv(args)) {
            Parsed::Run(_) => panic!("expected exit"),
            Parsed::Exit(code) => code,
        }
    }

    #[test]
    fn send_keys_takes_a_list() {
        let cli = run(&[
            "session",
            "send-keys",
            "--session-id",
            "2a638ef5",
            "--keys",
            "i",
            "Escape",
            "--no-newline",
        ]);
        let Command::Session(SessionCommand::SendKeys(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert_eq!(args.session_id.as_deref(), Some("2a638ef5"));
        assert_eq!(args.keys, Some(vec!["i".to_string(), "Escape".to_string()]));
        assert!(args.no_newline);
    }

    #[test]
    fn send_keys_accepts_literal_text_with_leading_dashes() {
        let cli = run(&[
            "session",
            "send-keys",
            "--session-id",
            "2a638ef5",
            "--text",
            "--example",
            "--no-newline",
        ]);
        let Command::Session(SessionCommand::SendKeys(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert_eq!(args.text.as_deref(), Some("--example"));
        assert!(args.no_newline);
        assert_eq!(
            exit_code(&["session", "send-keys", "--keys", "Down", "--text", "Down"]),
            EXIT_PARAM
        );
    }

    #[test]
    fn rejects_the_positional_syntax() {
        assert_eq!(exit_code(&["create", "bash"]), EXIT_PARAM);
        assert_eq!(
            exit_code(&["session", "create-session", "bash"]),
            EXIT_PARAM
        );
    }

    #[test]
    fn help_at_every_level() {
        assert_eq!(exit_code(&["help"]), 0);
        assert_eq!(exit_code(&["session", "help"]), 0);
        assert_eq!(exit_code(&["session", "get-screen", "help"]), 0);
    }

    #[test]
    fn output_keys_are_pascal_case() {
        let output = ListSessionsOutput {
            sessions: vec![SessionSummary {
                session_id: "2a638ef5".to_string(),
                command: "vim".to_string(),
                cwd: "/tmp".to_string(),
            }],
        };
        assert_eq!(
            serde_json::to_value(output).unwrap(),
            serde_json::json!({"Sessions": [{"SessionId": "2a638ef5", "Command": "vim", "Cwd": "/tmp"}]})
        );
    }

    #[test]
    fn create_session_takes_named_parameters() {
        let cli = run(&[
            "session",
            "create-session",
            "--command",
            "vim",
            "--cwd",
            "/tmp",
        ]);
        let Command::Session(SessionCommand::CreateSession(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert_eq!(args.command.as_deref(), Some("vim"));
        assert_eq!(args.cwd.as_deref(), Some("/tmp"));
    }

    #[test]
    fn get_screen_paired_flags() {
        let cli = run(&["session", "get-screen", "--session-id", "2a638ef5"]);
        let Command::Session(SessionCommand::GetScreen(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert!(!args.no_color);
        assert!(!args.history);
        assert!(!args.join_lines);

        let cli = run(&[
            "session",
            "get-screen",
            "--session-id",
            "2a638ef5",
            "--history",
            "--join-lines",
        ]);
        let Command::Session(SessionCommand::GetScreen(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert!(args.history);
        assert!(args.join_lines);

        let cli = run(&[
            "session",
            "get-screen",
            "--session-id",
            "2a638ef5",
            "--history",
            "--no-history",
            "--join-lines",
            "--no-join-lines",
        ]);
        let Command::Session(SessionCommand::GetScreen(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert!(!args.history);
        assert!(!args.join_lines);

        let cli = run(&[
            "session",
            "get-screen",
            "--session-id",
            "2a638ef5",
            "--no-history",
            "--history",
            "--no-join-lines",
            "--join-lines",
        ]);
        let Command::Session(SessionCommand::GetScreen(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert!(args.history);
        assert!(args.join_lines);
    }

    #[test]
    fn wait_for_screen_parses_options() {
        let cli = run(&[
            "session",
            "wait-for-screen",
            "--session-id",
            "2a638ef5",
            "--contains",
            "--ready",
            "--idle-ms",
            "200",
            "--timeout-ms",
            "5000",
        ]);
        let Command::Session(SessionCommand::WaitForScreen(args)) = cli.command else {
            panic!("unexpected command");
        };
        assert_eq!(args.session_id.as_deref(), Some("2a638ef5"));
        assert_eq!(args.contains.as_deref(), Some("--ready"));
        assert_eq!(args.idle_ms, Some(200));
        assert_eq!(args.timeout_ms, Some(5000));
        assert!(!args.only_new);
    }

    #[test]
    fn wait_for_screen_only_new_paired_flags() {
        let base = ["session", "wait-for-screen", "--session-id", "2a638ef5"];
        let parse_only_new = |extra: &[&str]| {
            let args: Vec<&str> = base.iter().chain(extra).copied().collect();
            let Command::Session(SessionCommand::WaitForScreen(args)) = run(&args).command else {
                panic!("unexpected command");
            };
            args.only_new
        };
        assert!(!parse_only_new(&["--contains", "x"]));
        assert!(parse_only_new(&["--contains", "x", "--only-new"]));
        assert!(!parse_only_new(&[
            "--contains",
            "x",
            "--only-new",
            "--no-only-new"
        ]));
        assert!(parse_only_new(&[
            "--contains",
            "x",
            "--no-only-new",
            "--only-new"
        ]));
    }

    #[test]
    fn only_new_without_contains_is_a_parameter_error() {
        let cli = run(&[
            "session",
            "wait-for-screen",
            "--session-id",
            "2a638ef5",
            "--idle-ms",
            "10",
            "--only-new",
        ]);
        let Command::Session(SessionCommand::WaitForScreen(args)) = cli.command else {
            panic!("unexpected command");
        };
        let global = cli.global;
        assert!(matches!(
            wait_for_screen(&global, args),
            Err(CliError::Param(message)) if message.contains("--only-new")
        ));
    }

    #[test]
    fn new_text_tracker_compares_with_the_lowest_count() {
        let mut tracker = NewTextTracker::default();
        assert!(!tracker.observe(2));
        assert!(!tracker.observe(2));
        assert!(!tracker.observe(0));
        assert!(!tracker.observe(0));
        assert!(tracker.observe(1));

        let mut tracker = NewTextTracker::default();
        assert!(!tracker.observe(1));
        assert!(tracker.observe(2));
    }

    #[test]
    fn invalid_session_id_is_echoed_with_at_most_64_characters() {
        let long = "a".repeat(5000);
        let CliError::Param(message) = invalid_session_id_error(&long) else {
            panic!("expected a parameter error");
        };
        assert!(message.contains(&"a".repeat(64)));
        assert!(!message.contains(&"a".repeat(65)));

        let CliError::Param(message) = invalid_session_id_error("日本語ab") else {
            panic!("expected a parameter error");
        };
        assert!(message.contains("\"日本語ab\""));
        assert!(!message.contains("first 64"));
    }
}
