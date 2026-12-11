use crate::grammar::{CliError, GlobalArgs, emit, parse_string};
use crate::tmux::wrapper;
use crate::types::{SessionId, is_valid_session_id};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;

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
    /// Send keys to a session
    SendKeys(SendKeysArgs),
    /// Capture the current screen of a session
    GetScreen(GetScreenArgs),
    /// Kill a session
    DeleteSession(DeleteSessionArgs),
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
}

#[derive(Args, Debug, Clone)]
pub struct DeleteSessionArgs {
    /// Session ID printed by create-session
    #[arg(long, value_name = "STRING", value_parser = parse_string)]
    pub session_id: Option<String>,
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

fn validated_session_id(value: Option<String>) -> Result<String, CliError> {
    let session_id = required(value, "session-id")?;
    if !is_valid_session_id(&session_id) {
        return Err(CliError::Param(format!(
            "--session-id must be 8 lowercase hex characters (0-9, a-f), got: {session_id:?}"
        )));
    }
    Ok(session_id)
}

fn target(err: anyhow::Error) -> CliError {
    CliError::Target(format!("{err:#}"))
}

fn print_output<T: Serialize>(global: &GlobalArgs, output: &T) -> Result<(), CliError> {
    let value = serde_json::to_value(output).map_err(|err| CliError::Other(err.to_string()))?;
    emit(global, &value);
    Ok(())
}

const IMMEDIATE_EXIT_CHECK_DELAY: std::time::Duration = std::time::Duration::from_millis(50);

fn immediate_exit_error(command: &str) -> CliError {
    CliError::Target(format!("command exited immediately: {command}"))
}

pub fn run_client(cli: Cli) -> Result<(), CliError> {
    wrapper::ensure_tmux_available().map_err(target)?;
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
            let current =
                std::env::current_dir().map_err(|err| CliError::Other(err.to_string()))?;
            let cwd = current
                .join(args.cwd.as_deref().unwrap_or("."))
                .canonicalize()
                .map_err(|err| CliError::Target(format!("--cwd: {err}")))?;
            let cwd_str = cwd.to_string_lossy().to_string();

            let session_id = SessionId::new();

            wrapper::create_session(&session_id.0, &command, &cwd_str).map_err(target)?;
            if !wrapper::set_session_option(&session_id.0, wrapper::OPTION_COMMAND, &command)
                .map_err(target)?
            {
                return Err(immediate_exit_error(&command));
            }
            if !wrapper::set_session_option(&session_id.0, wrapper::OPTION_CWD, &cwd_str)
                .map_err(target)?
            {
                return Err(immediate_exit_error(&command));
            }
            std::thread::sleep(IMMEDIATE_EXIT_CHECK_DELAY);
            if !wrapper::session_exists(&session_id.0).map_err(target)? {
                return Err(immediate_exit_error(&command));
            }
            print_output(
                &global,
                &CreateSessionOutput {
                    session_id: session_id.0,
                },
            )
        }
        SessionCommand::SendKeys(args) => {
            let session_id = validated_session_id(args.session_id)?;
            if let Some(text) = args.text {
                wrapper::send_text(&session_id, &text).map_err(target)?;
            } else {
                for key in required(args.keys, "keys or --text")? {
                    wrapper::send_keys(&session_id, &key).map_err(target)?;
                }
            }
            if !args.no_newline {
                wrapper::send_keys(&session_id, "Enter").map_err(target)?;
            }
            Ok(())
        }
        SessionCommand::ListSessions(_) => {
            let session_ids = wrapper::list_sessions().map_err(target)?;
            let mut sessions = Vec::with_capacity(session_ids.len());
            for session_id in session_ids {
                let Some(command) =
                    wrapper::get_session_option(&session_id, wrapper::OPTION_COMMAND)
                        .map_err(target)?
                else {
                    continue;
                };
                let Some(cwd) = wrapper::get_session_option(&session_id, wrapper::OPTION_CWD)
                    .map_err(target)?
                else {
                    continue;
                };
                sessions.push(SessionSummary {
                    session_id,
                    command,
                    cwd,
                });
            }
            print_output(&global, &ListSessionsOutput { sessions })
        }
        SessionCommand::GetScreen(args) => {
            let session_id = validated_session_id(args.session_id)?;
            let screen =
                wrapper::capture_pane_with_color(&session_id, !args.no_color).map_err(target)?;
            print_output(&global, &GetScreenOutput { session_id, screen })
        }
        SessionCommand::DeleteSession(args) => {
            let session_id = validated_session_id(args.session_id)?;
            let exists = wrapper::session_exists(&session_id).map_err(target)?;
            if !exists {
                return Err(CliError::Target(format!("session not found: {session_id}")));
            }
            wrapper::kill_session(&session_id).map_err(target)?;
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
}
