use anyhow::{Context, Result};
use std::process::Command;

pub const TMUX_NOT_FOUND_MESSAGE: &str = "tmux not found in PATH; install tmux (apt install tmux, brew install tmux, or nix profile install nixpkgs#tmux)";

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

pub fn send_keys(session_id: &str, keys: &str) -> Result<()> {
    send_input(session_id, keys, false)
}

pub fn send_text(session_id: &str, text: &str) -> Result<()> {
    send_input(session_id, text, true)
}

fn send_input(session_id: &str, input: &str, literal: bool) -> Result<()> {
    let target = format!("={}:", to_tmux_session_name(session_id));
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

pub fn capture_pane_with_color(session_id: &str, with_color: bool) -> Result<String> {
    let session = to_tmux_session_name(session_id);
    let mut args = vec!["capture-pane", "-t", &session, "-p"];
    if with_color {
        args.push("-e");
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
    let session = to_tmux_session_name(session_id);
    let output = Command::new("tmux")
        .args(["kill-session", "-t", &session])
        .output()
        .context("failed to execute tmux kill-session")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("tmux kill-session failed: {}", stderr);
    }

    Ok(())
}

pub fn session_exists(session_id: &str) -> Result<bool> {
    let session = to_tmux_session_name(session_id);
    let output = Command::new("tmux")
        .args(["has-session", "-t", &session])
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
        if stderr.contains("no server running") {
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
