use anyhow::{Context, Result};
use std::borrow::Cow;
use std::process::Command;
use std::time::Duration;

use super::process;
use crate::types::is_valid_session_id;

pub const TMUX_NOT_FOUND_MESSAGE: &str = "tmux not found in PATH; install tmux (apt install tmux, brew install tmux, or nix profile install nixpkgs#tmux)";
pub const OPTION_COMMAND: &str = "@tuiw_command";
pub const OPTION_CWD: &str = "@tuiw_cwd";
/// Attempts of `tmux new-session` when it fails in a way that can pass on a rerun (provisional).
pub const NEW_SESSION_ATTEMPTS: u32 = 3;
/// Pause between two `tmux new-session` attempts (provisional).
pub const NEW_SESSION_RETRY_PAUSE: Duration = Duration::from_millis(100);

pub fn ensure_tmux_available() -> Result<()> {
    let found = std::env::var_os("PATH").is_some_and(|path_var| {
        std::env::split_paths(&path_var).any(|dir| {
            let candidate = dir.join("tmux");
            is_executable(&candidate)
        })
    });
    if !found {
        anyhow::bail!("{TMUX_NOT_FOUND_MESSAGE}");
    }
    Ok(())
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_file())
        .unwrap_or(false)
}

/// Every tmux call goes through here. `-u` marks the client as UTF-8 capable; without
/// it, a non-UTF-8 locale makes tmux replace tabs, newlines, and non-ASCII characters
/// of printed values with `_`.
fn tmux() -> Command {
    let mut command = Command::new("tmux");
    command.arg("-u");
    command
}

fn to_tmux_session_name(session_id: &str) -> String {
    format!("tuiw-{}", session_id)
}

fn to_exact_session_target(session_id: &str) -> String {
    format!("={}", to_tmux_session_name(session_id))
}

fn to_exact_pane_target(session_id: &str) -> String {
    format!("={}:", to_tmux_session_name(session_id))
}

/// tmux treats a final unescaped semicolon of an argument as a command separator.
fn escape_trailing_semicolon(value: &str) -> Cow<'_, str> {
    match value.strip_suffix(';') {
        Some(prefix) => Cow::Owned(format!("{prefix}\\;")),
        None => Cow::Borrowed(value),
    }
}

/// `new-session` failed without creating a session and can succeed when run again:
/// tmux could not start the pane process (macOS under parallel creation,
/// `create window failed: fork failed: Device not configured`), or the server was
/// exiting after its last session closed (`server exited unexpectedly`).
fn is_transient_new_session_stderr(stderr: &str) -> bool {
    stderr.contains("fork failed") || stderr.contains("server exited unexpectedly")
}

/// Starts the session in `cwd` through the working directory of the tmux client: tmux
/// expands formats in `new-session -c`, and `#(...)` in a directory name would run a
/// shell command.
pub fn create_session(session_id: &str, command: &str, cwd: &str) -> Result<()> {
    let name = to_tmux_session_name(session_id);
    let command = escape_trailing_semicolon(command);
    let mut attempt = 1;
    loop {
        let output = tmux()
            .args(["new-session", "-d", "-s", &name, "--", command.as_ref()])
            .current_dir(cwd)
            .output()
            .context("failed to execute tmux new-session")?;

        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if attempt >= NEW_SESSION_ATTEMPTS || !is_transient_new_session_stderr(&stderr) {
            anyhow::bail!("tmux new-session failed: {}", stderr.trim_end());
        }
        attempt += 1;
        std::thread::sleep(NEW_SESSION_RETRY_PAUSE);
    }
}

/// tmux could not resolve the target because the session, or its last pane, is gone.
/// `no current target` and `can't find pane` appear while a session is torn down.
fn is_missing_session_stderr(stderr: &str) -> bool {
    stderr.contains("can't find session")
        || stderr.contains("can't find window")
        || stderr.contains("can't find pane")
        || stderr.contains("no current target")
        || stderr.contains("no such session")
        || is_no_server_stderr(stderr)
        || stderr.contains("server exited unexpectedly")
}

/// The two messages tmux prints when no server listens on the socket.
fn is_no_server_stderr(stderr: &str) -> bool {
    stderr.contains("no server running")
        || (stderr.contains("error connecting to")
            && stderr.contains("(No such file or directory)"))
}

pub fn set_session_metadata(session_id: &str, command: &str, cwd: &str) -> Result<bool> {
    let target = to_exact_pane_target(session_id);
    let command = escape_trailing_semicolon(command);
    let cwd = escape_trailing_semicolon(cwd);
    let output = tmux()
        .args([
            "set-option",
            "-t",
            &target,
            "--",
            OPTION_COMMAND,
            &command,
            ";",
        ])
        .args(["set-option", "-t", &target, "--", OPTION_CWD, &cwd])
        .output()
        .context("failed to execute tmux set-option")?;
    target_outcome(output, "set-option").map(|output| output.is_some())
}

/// Leaves any tmux mode first: in copy mode, which a person who scrolls an attached
/// session enters, tmux gives the keys to the mode and the program never sees them.
/// The mode is checked first because tmux 3.1 and older have no `copy-mode -q`.
pub fn send_input(session_id: &str, keys: &[String], literal: bool, newline: bool) -> Result<()> {
    let target = to_exact_pane_target(session_id);
    let mut command = tmux();
    command
        .args(["if-shell", "-F", "-t", &target, "#{pane_in_mode}"])
        .args([&format!("copy-mode -q -t {target}"), ";"])
        .args(["send-keys", "-t", &target]);
    if literal {
        command.arg("-l");
    }
    command.arg("--").args(
        keys.iter()
            .map(|key| escape_trailing_semicolon(key).into_owned()),
    );
    if newline && literal {
        command.args([";", "send-keys", "-t", &target, "--", "Enter"]);
    } else if newline {
        command.arg("Enter");
    }
    let output = command
        .output()
        .context("failed to execute tmux send-keys")?;
    if target_outcome(output, "send-keys")?.is_none() {
        anyhow::bail!("session not found: {session_id}");
    }
    Ok(())
}

/// Distinguish a missing target from real errors (for example socket permissions).
fn target_outcome(
    output: std::process::Output,
    operation: &str,
) -> Result<Option<std::process::Output>> {
    if output.status.success() {
        return Ok(Some(output));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if is_missing_session_stderr(&stderr) {
        return Ok(None);
    }
    anyhow::bail!("tmux {operation} failed: {}", stderr.trim_end());
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CaptureOptions {
    pub with_color: bool,
    pub history: bool,
    pub join_lines: bool,
}

pub fn capture_pane(session_id: &str, options: CaptureOptions) -> Result<String> {
    let target = to_exact_pane_target(session_id);
    let mut args = vec!["capture-pane", "-t", &target, "-p"];
    if options.with_color {
        args.push("-e");
    }
    if options.history {
        args.extend(["-S", "-"]);
    }
    if options.join_lines {
        args.push("-J");
    }

    let output = tmux()
        .args(&args)
        .output()
        .context("failed to execute tmux capture-pane")?;

    let output = target_outcome(output, "capture-pane")?
        .with_context(|| format!("session not found: {session_id}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// One consistent snapshot of a pane for `wait-for-screen`.
#[derive(Debug, Clone)]
pub struct WaitCapture {
    /// The visible screen, colors stripped, wrapped lines kept split (as `get-screen --no-color`).
    pub visible: String,
    /// Scrollback plus visible screen, colors stripped, wrapped lines joined.
    pub joined: String,
}

#[derive(Debug)]
pub enum WaitCaptureError {
    /// The session (or the whole server) no longer exists.
    SessionGone,
    Other(anyhow::Error),
}

/// Captures the visible screen and the joined scrollback in one tmux command
/// sequence. tmux runs the commands of one sequence back to back without reading
/// pane output in between, so both parts describe the same pane state.
pub fn capture_for_wait(
    session_id: &str,
    needs_history: bool,
) -> std::result::Result<WaitCapture, WaitCaptureError> {
    let target = to_exact_pane_target(session_id);
    let separator = format!("tuiw-capture-separator-{}", uuid::Uuid::new_v4().simple());
    let mut command = tmux();
    command.args(["capture-pane", "-p", "-t", &target]);
    if needs_history {
        command
            .args([";", "display-message", "-p", "-t", &target, &separator, ";"])
            .args(["capture-pane", "-p", "-t", &target, "-S", "-", "-J"]);
    }
    let output = command
        .output()
        .context("failed to execute tmux capture-pane")
        .map_err(WaitCaptureError::Other)?;
    let output = target_outcome(output, "capture-pane")
        .map_err(WaitCaptureError::Other)?
        .ok_or(WaitCaptureError::SessionGone)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !needs_history {
        return Ok(WaitCapture {
            visible: stdout.into_owned(),
            joined: String::new(),
        });
    }
    let (visible, joined) = split_wait_capture(&stdout, &separator).ok_or_else(|| {
        WaitCaptureError::Other(anyhow::anyhow!(
            "tmux capture-pane output has no separator line"
        ))
    })?;
    Ok(WaitCapture {
        visible: visible.to_string(),
        joined: joined.to_string(),
    })
}

fn split_wait_capture<'a>(stdout: &'a str, separator: &str) -> Option<(&'a str, &'a str)> {
    let line = format!("{separator}\n");
    if let Some(joined) = stdout.strip_prefix(line.as_str()) {
        return Some(("", joined));
    }
    let (visible, joined) = stdout.split_once(&format!("\n{line}"))?;
    Some((&stdout[..visible.len() + 1], joined))
}

pub fn kill_session(session_id: &str) -> Result<bool> {
    let target = to_exact_session_target(session_id);
    let output = tmux()
        .args(["kill-session", "-t", &target])
        .output()
        .context("failed to execute tmux kill-session")?;
    target_outcome(output, "kill-session").map(|output| output.is_some())
}

/// What the command of a new session is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandState {
    /// The session is gone or its pane is dead (`remain-on-exit`).
    Exited,
    /// The command may still be starting or exiting.
    Busy,
    /// The command waits for input or another event.
    Blocked,
}

pub fn command_state(session_id: &str) -> Result<CommandState> {
    let target = to_exact_pane_target(session_id);
    let output = tmux()
        .args([
            "display-message",
            "-p",
            "-t",
            &target,
            "#{pane_dead} #{pane_tty}",
        ])
        .output()
        .context("failed to execute tmux display-message")?;
    let Some(output) = target_outcome(output, "display-message")? else {
        return Ok(CommandState::Exited);
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    // On some tmux versions display-message succeeds with empty format values
    // for a vanished target.
    let Some(tty) = stdout.trim_end().strip_prefix("0 ") else {
        return Ok(CommandState::Exited);
    };
    // Where process states are unavailable, a live pane is all there is to know.
    Ok(match process::is_tty_blocked(tty) {
        Ok(false) => CommandState::Busy,
        Ok(true) | Err(_) => CommandState::Blocked,
    })
}

#[derive(Debug)]
pub struct SessionMetadata {
    pub id: String,
    pub command: String,
    pub cwd: String,
}

#[derive(Debug)]
pub struct SessionDetails {
    pub metadata: SessionMetadata,
    pub width: u32,
    pub height: u32,
}

/// Build records from tmux formats without interpreting metadata as a format
/// again. The random delimiter preserves tabs, newlines, and whitespace in values.
fn session_format(separator: &str, dimensions: bool) -> String {
    let mut fields = vec!["#{session_name}", "#{@tuiw_command}", "#{@tuiw_cwd}"];
    if dimensions {
        fields.extend(["#{window_width}", "#{window_height}"]);
    }
    fields.push("");
    fields.join(separator)
}

fn parse_session_records<'a, const N: usize>(
    mut stdout: &'a str,
    separator: &str,
) -> Result<Vec<[&'a str; N]>> {
    let mut records = Vec::new();
    while !stdout.is_empty() {
        let mut record = [""; N];
        for field in &mut record {
            (*field, stdout) = stdout
                .split_once(separator)
                .context("tmux session output has a missing field separator")?;
        }
        stdout = stdout
            .strip_prefix('\n')
            .context("tmux session output has an invalid record boundary")?;
        records.push(record);
    }
    Ok(records)
}

fn metadata(name: &str, command: &str, cwd: &str) -> Option<SessionMetadata> {
    let id = name
        .strip_prefix("tuiw-")
        .filter(|id| is_valid_session_id(id))?;
    Some(SessionMetadata {
        id: id.to_string(),
        command: command.to_string(),
        cwd: cwd.to_string(),
    })
}

pub fn list_sessions() -> Result<Vec<SessionMetadata>> {
    let separator = format!("<tuiw-{}>", uuid::Uuid::new_v4().simple());
    let format = session_format(&separator, false);
    let mut retried = false;
    let output = loop {
        let output = tmux()
            .args(["list-sessions", "-F", &format])
            .output()
            .context("failed to execute tmux list-sessions")?;
        if output.status.success() {
            break output;
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        if is_no_server_stderr(&stderr) {
            return Ok(Vec::new());
        }
        if !retried && stderr.trim() == "server exited unexpectedly" {
            retried = true;
            std::thread::sleep(NEW_SESSION_RETRY_PAUSE);
        } else {
            anyhow::bail!("tmux list-sessions failed: {}", stderr.trim_end());
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let records = parse_session_records::<3>(&stdout, &separator)?;
    Ok(records
        .into_iter()
        .filter_map(|[name, command, cwd]| metadata(name, command, cwd))
        .collect())
}

pub fn describe_session(session_id: &str) -> Result<Option<SessionDetails>> {
    let separator = format!("<tuiw-{}>", uuid::Uuid::new_v4().simple());
    let format = session_format(&separator, true);
    let target = to_exact_pane_target(session_id);
    let output = tmux()
        .args(["display-message", "-p", "-t", &target, &format])
        .output()
        .context("failed to execute tmux display-message")?;
    let Some(output) = target_outcome(output, "display-message")? else {
        return Ok(None);
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let records = parse_session_records::<5>(&stdout, &separator)?;
    let [[name, command, cwd, width, height]] = records.as_slice() else {
        anyhow::bail!("tmux display-message returned an unexpected number of records");
    };
    // On some tmux versions display-message succeeds with empty format values
    // for a vanished target. Do not resolve that to another session.
    let Some(metadata) = metadata(name, command, cwd).filter(|metadata| metadata.id == session_id)
    else {
        return Ok(None);
    };
    Ok(Some(SessionDetails {
        metadata,
        width: width.parse().context("invalid tmux window width")?,
        height: height.parse().context("invalid tmux window height")?,
    }))
}

pub fn resize_session(session_id: &str, width: u16, height: u16) -> Result<bool> {
    let target = to_exact_pane_target(session_id);
    let output = tmux()
        .args([
            "resize-window",
            "-t",
            &target,
            "-x",
            &width.to_string(),
            "-y",
            &height.to_string(),
        ])
        .output()
        .context("failed to execute tmux resize-window")?;
    target_outcome(output, "resize-window").map(|output| output.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_only_a_trailing_semicolon() {
        assert_eq!(escape_trailing_semicolon("a;b"), "a;b");
        assert_eq!(escape_trailing_semicolon("a;"), "a\\;");
        assert_eq!(escape_trailing_semicolon("a\\;"), "a\\\\;");
        assert_eq!(escape_trailing_semicolon(""), "");
    }

    #[test]
    fn recognizes_no_server_messages_only() {
        assert!(is_no_server_stderr(
            "no server running on /tmp/tmux-1000/default\n"
        ));
        assert!(is_no_server_stderr(
            "error connecting to /tmp/tmux-1000/x (No such file or directory)\n"
        ));
        assert!(!is_no_server_stderr(
            "open /tmp/x failed (No such file or directory)\n"
        ));
        assert!(!is_no_server_stderr(
            "error connecting to /tmp/tmux-1000/x (Permission denied)\n"
        ));
    }

    #[test]
    fn retries_only_failures_that_can_pass_on_a_rerun() {
        assert!(is_transient_new_session_stderr(
            "create window failed: fork failed: Device not configured\n"
        ));
        assert!(is_transient_new_session_stderr(
            "server exited unexpectedly\n"
        ));
        assert!(!is_transient_new_session_stderr(
            "duplicate session: tuiw-0\n"
        ));
    }

    #[test]
    fn splits_wait_capture_at_separator_line() {
        assert_eq!(
            split_wait_capture("a\nb\nSEP\nc\nd\n", "SEP"),
            Some(("a\nb\n", "c\nd\n"))
        );
        assert_eq!(split_wait_capture("SEP\nc\n", "SEP"), Some(("", "c\n")));
        assert_eq!(split_wait_capture("xSEP\nc\n", "SEP"), None);
    }
}
