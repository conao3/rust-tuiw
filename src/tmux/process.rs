//! Scheduler state of the processes on a pane's terminal.

use anyhow::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TtyProcess {
    pid: u32,
    ppid: u32,
    state: char,
}

/// Whether every innermost process on the terminal sleeps until some event.
///
/// A process that is runnable, waits for its executable to be read from disk, or
/// has exited without being reaped can still turn into an immediate exit,
/// however long ago it was started. A parent that waits for a child says
/// nothing, so only processes without a child on the terminal count.
pub fn is_tty_blocked(tty: &str) -> Result<bool> {
    Ok(is_blocked(&tty_processes(tty)?))
}

fn is_blocked(processes: &[TtyProcess]) -> bool {
    let live = || processes.iter().filter(|process| process.state != 'Z');
    let mut innermost = live()
        .filter(|process| !live().any(|child| child.ppid == process.pid))
        .peekable();
    // `S` sleeps interruptibly; macOS reports a long sleep as `I`.
    innermost.peek().is_some() && innermost.all(|process| matches!(process.state, 'S' | 'I'))
}

/// Reads `/proc`, because minimal Linux environments have no `ps`.
#[cfg(target_os = "linux")]
fn tty_processes(tty: &str) -> Result<Vec<TtyProcess>> {
    use anyhow::Context;
    use std::os::unix::fs::MetadataExt;

    let device = std::fs::metadata(tty)
        .with_context(|| format!("failed to read {tty}"))?
        .rdev();
    let entries = std::fs::read_dir("/proc").context("failed to read /proc")?;
    Ok(entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
        })
        // A process can exit between the directory scan and this read.
        .filter_map(|entry| std::fs::read(entry.path().join("stat")).ok())
        .filter_map(|stat| parse_proc_stat(&String::from_utf8_lossy(&stat)))
        .filter(|(_, process_device)| u64::from(*process_device) == device)
        .map(|(process, _)| process)
        .collect())
}

/// Parses `pid (comm) state ppid pgrp session tty_nr ...`; `comm` can contain
/// spaces and parentheses.
#[cfg(target_os = "linux")]
fn parse_proc_stat(stat: &str) -> Option<(TtyProcess, u32)> {
    let (head, tail) = stat.rsplit_once(") ")?;
    let mut fields = tail.split(' ');
    let process = TtyProcess {
        pid: head.split(' ').next()?.parse().ok()?,
        state: fields.next()?.chars().next()?,
        ppid: fields.next()?.parse().ok()?,
    };
    // The kernel prints the device number as a signed integer.
    let device: i32 = fields.nth(2)?.parse().ok()?;
    Some((process, device.cast_unsigned()))
}

#[cfg(not(target_os = "linux"))]
fn tty_processes(tty: &str) -> Result<Vec<TtyProcess>> {
    use anyhow::Context;

    // `ps` exits 1 without output when no process is on the terminal.
    let output = std::process::Command::new("ps")
        .args(["-t", tty, "-o", "pid=", "-o", "ppid=", "-o", "stat="])
        .output()
        .context("failed to execute ps")?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() && !stderr.trim().is_empty() {
        anyhow::bail!("ps failed: {}", stderr.trim_end());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_ps_line)
        .collect())
}

#[cfg(any(test, not(target_os = "linux")))]
fn parse_ps_line(line: &str) -> Option<TtyProcess> {
    let mut fields = line.split_whitespace();
    Some(TtyProcess {
        pid: fields.next()?.parse().ok()?,
        ppid: fields.next()?.parse().ok()?,
        state: fields.next()?.chars().next()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn processes(lines: &[&str]) -> Vec<TtyProcess> {
        lines
            .iter()
            .map(|line| parse_ps_line(line).expect("valid ps line"))
            .collect()
    }

    #[test]
    fn only_sleeping_innermost_processes_are_blocked() {
        for (lines, expected) in [
            (&[][..], false),
            (&["  10  1 Ss+"], true),
            (&["10 1 I"], true),
            (&["10 1 R"], false),
            (&["10 1 D"], false),
            (&["10 1 U"], false),
            (&["10 1 T"], false),
            (&["10 1 Z"], false),
            (&["10 1 Ss", "11 10 R+"], false),
            (&["10 1 Ss", "11 10 S+"], true),
            (&["10 1 Ss", "11 10 Z+"], true),
            (&["10 1 Ss", "11 10 S+", "12 10 R+"], false),
        ] {
            assert_eq!(is_blocked(&processes(lines)), expected, "{lines:?}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_proc_stat_with_an_unusual_command_name() {
        assert_eq!(
            parse_proc_stat("12 (a) R (b) S 3 12 12 34817 12 4194304 0"),
            Some((
                TtyProcess {
                    pid: 12,
                    ppid: 3,
                    state: 'S'
                },
                34817
            ))
        );
        assert_eq!(parse_proc_stat("12 (a"), None);
    }
}
