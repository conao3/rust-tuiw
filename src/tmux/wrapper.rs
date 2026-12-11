use anyhow::{Context, Result};
use std::process::Command;

pub const TMUX_NOT_FOUND_MESSAGE: &str = "tmux not found in PATH; install tmux (apt install tmux, brew install tmux, or nix profile install nixpkgs#tmux)";
pub const OPTION_COMMAND: &str = "@tuiw_command";
pub const OPTION_CWD: &str = "@tuiw_cwd";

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

pub fn create_session(session_id: &str, command: &str, cwd: &str) -> Result<()> {
    let name = to_tmux_session_name(session_id);
    let output = Command::new("tmux")
        .args(["new-session", "-d", "-s", &name, "-c", cwd, command])
        .output()
        .context("failed to execute tmux new-session")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("tmux new-session failed: {}", stderr);
    }

    Ok(())
}

fn is_missing_session_stderr(stderr: &str) -> bool {
    stderr.contains("can't find session")
        || stderr.contains("no such session")
        || stderr.contains("no server running")
        || stderr.contains("server exited unexpectedly")
}

pub fn set_session_option(session_id: &str, name: &str, value: &str) -> Result<bool> {
    let target = to_exact_pane_target(session_id);
    let output = Command::new("tmux")
        .args(["set-option", "-t", &target, "--", name, value])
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
    // tmux treats a final unescaped semicolon as a command separator.
    let input = match input.strip_suffix(';') {
        Some(prefix) => std::borrow::Cow::Owned(format!("{prefix}\\;")),
        None => std::borrow::Cow::Borrowed(input),
    };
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
        if stderr.contains("no server running") || stderr.contains("No such file or directory") {
            return Ok(Vec::new());
        }
        anyhow::bail!("tmux list-sessions failed: {}", stderr);
    }

    let stdout = String::from_utf8(output.stdout)
        .context("failed to parse tmux list-sessions output as UTF-8")?;

    let session_ids: Vec<String> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("tuiw-"))
        .map(|s| s.to_string())
        .collect();

    Ok(session_ids)
}
