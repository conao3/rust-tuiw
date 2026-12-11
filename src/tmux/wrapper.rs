use anyhow::{Context, Result};
use std::borrow::Cow;
use std::process::Command;
use std::time::Duration;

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

pub fn create_session(session_id: &str, command: &str, cwd: &str) -> Result<()> {
    let name = to_tmux_session_name(session_id);
    let cwd = escape_trailing_semicolon(cwd);
    let command = escape_trailing_semicolon(command);
    let mut attempt = 1;
    loop {
        let output = Command::new("tmux")
            .args([
                "new-session",
                "-d",
                "-s",
                &name,
                "-c",
                cwd.as_ref(),
                command.as_ref(),
            ])
            .output()
            .context("failed to execute tmux new-session")?;

        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if attempt >= NEW_SESSION_ATTEMPTS || !is_transient_new_session_stderr(&stderr) {
            anyhow::bail!("tmux new-session failed: {}", stderr);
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

pub fn set_session_option(session_id: &str, name: &str, value: &str) -> Result<bool> {
    let target = to_exact_pane_target(session_id);
    let value = escape_trailing_semicolon(value);
    let output = Command::new("tmux")
        .args(["set-option", "-t", &target, "--", name, value.as_ref()])
        .output()
        .context("failed to execute tmux set-option")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if is_missing_session_stderr(&stderr) {
            return Ok(false);
        }
        anyhow::bail!("tmux set-option failed: {}", stderr);
    }

    Ok(true)
}

pub fn get_session_option(session_id: &str, name: &str) -> Result<Option<String>> {
    let target = to_exact_pane_target(session_id);
    let output = Command::new("tmux")
        .args(["show-options", "-t", &target, "-v", name])
        .output()
        .context("failed to execute tmux show-options")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if is_missing_session_stderr(&stderr) {
            return Ok(None);
        }
        if stderr.contains("invalid option") || stderr.contains("unknown option") {
            return Ok(Some(String::new()));
        }
        anyhow::bail!("tmux show-options failed: {}", stderr);
    }

    if output.stdout.is_empty() && !session_exists(session_id)? {
        return Ok(None);
    }

    let stdout = String::from_utf8(output.stdout)
        .context("failed to parse tmux show-options output as UTF-8")?;
    let value = stdout.strip_suffix('\n').unwrap_or(&stdout);
    Ok(Some(value.to_string()))
}

pub fn send_keys(session_id: &str, keys: &str) -> Result<()> {
    send_input(session_id, keys, false)
}

pub fn send_text(session_id: &str, text: &str) -> Result<()> {
    send_input(session_id, text, true)
}

fn send_input(session_id: &str, input: &str, literal: bool) -> Result<()> {
    let target = to_exact_pane_target(session_id);
    let mut command = Command::new("tmux");
    command.args(["send-keys", "-t", &target]);
    if literal {
        command.arg("-l");
    }
    let input = escape_trailing_semicolon(input);
    let output = command
        .args(["--", input.as_ref()])
        .output()
        .context("failed to execute tmux send-keys")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("tmux send-keys failed: {}", stderr);
    }

    Ok(())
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

    let output = Command::new("tmux")
        .args(&args)
        .output()
        .context("failed to execute tmux capture-pane")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("tmux capture-pane failed: {}", stderr);
    }

    let stdout = String::from_utf8(output.stdout)
        .context("failed to parse tmux capture-pane output as UTF-8")?;

    Ok(stdout)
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
pub fn capture_for_wait(session_id: &str) -> std::result::Result<WaitCapture, WaitCaptureError> {
    let target = to_exact_pane_target(session_id);
    let separator = format!("tuiw-capture-separator-{}", uuid::Uuid::new_v4().simple());
    let output = Command::new("tmux")
        .args(["capture-pane", "-p", "-t", &target, ";"])
        .args(["display-message", "-p", "-t", &target, &separator, ";"])
        .args(["capture-pane", "-p", "-t", &target, "-S", "-", "-J"])
        .output()
        .context("failed to execute tmux capture-pane")
        .map_err(WaitCaptureError::Other)?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if is_missing_session_stderr(&stderr) {
            return Err(WaitCaptureError::SessionGone);
        }
        return Err(WaitCaptureError::Other(anyhow::anyhow!(
            "tmux capture-pane failed: {}",
            stderr
        )));
    }

    let stdout = String::from_utf8(output.stdout)
        .context("failed to parse tmux capture-pane output as UTF-8")
        .map_err(WaitCaptureError::Other)?;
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

pub fn kill_session(session_id: &str) -> Result<()> {
    let target = to_exact_session_target(session_id);
    let output = Command::new("tmux")
        .args(["kill-session", "-t", &target])
        .output()
        .context("failed to execute tmux kill-session")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("tmux kill-session failed: {}", stderr);
    }

    Ok(())
}

pub fn session_exists(session_id: &str) -> Result<bool> {
    let target = to_exact_session_target(session_id);
    let output = Command::new("tmux")
        .args(["has-session", "-t", &target])
        .output()
        .context("failed to execute tmux has-session")?;

    Ok(output.status.success())
}

pub fn list_sessions() -> Result<Vec<String>> {
    let output = Command::new("tmux")
        .args(["list-sessions", "-F", "#{session_name}"])
        .output()
        .context("failed to execute tmux list-sessions")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if is_no_server_stderr(&stderr) {
            return Ok(Vec::new());
        }
        anyhow::bail!("tmux list-sessions failed: {}", stderr);
    }

    let stdout = String::from_utf8(output.stdout)
        .context("failed to parse tmux list-sessions output as UTF-8")?;

    let session_ids: Vec<String> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("tuiw-"))
        .filter(|id| is_valid_session_id(id))
        .map(|s| s.to_string())
        .collect();

    Ok(session_ids)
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
