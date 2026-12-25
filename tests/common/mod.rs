#![allow(dead_code)]

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Every child process the harness runs is killed after this long (provisional).
pub const CHILD_DEADLINE: Duration = Duration::from_secs(30);

/// State shared by all tests of one test process. It is built once, before any
/// test spawns a child, so no child can inherit a descriptor that is open for
/// writing on the wrapper script (`execve` would fail with `ETXTBSY`).
struct Harness {
    real_tmux: PathBuf,
    wrapper_dir: PathBuf,
}

static HARNESS: OnceLock<Harness> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn find_real_tmux() -> PathBuf {
    let path_var = std::env::var_os("PATH").expect("PATH is not set");
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("tmux");
        if let Ok(meta) = fs::metadata(&candidate)
            && meta.is_file()
            && (meta.permissions().mode() & 0o111 != 0)
        {
            return candidate.canonicalize().unwrap_or(candidate);
        }
    }
    panic!("tmux not found in PATH; install tmux to run integration tests");
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The `tmux` wrapper. It always talks to the socket named by `TUIW_TEST_SOCKET`.
/// tuiw passes `-u` before the tmux command; the wrapper adds it back in `exec`.
/// When `TUIW_TEST_FAIL_CMD` names the tmux command in `$1`, it counts the call in
/// `$TUIW_TEST_STATE_DIR/calls-<command>` and fails with `TUIW_TEST_FAIL_MSG` on
/// stderr for the first `TUIW_TEST_FAIL_TIMES` calls (`always`: every call).
fn wrapper_script(real_tmux: &Path) -> String {
    format!(
        r#"#!/bin/sh
: "${{TMUX_TMPDIR:?isolated tmux directory required}}"
: "${{TUIW_TEST_SOCKET:?isolated tmux socket required}}"
unset TMUX TMUX_PANE
if [ "$1" != -u ]; then echo "tuiw must call tmux with -u" >&2; exit 1; fi
shift
if [ -n "${{TUIW_TEST_FAIL_CMD:-}}" ] && [ "$1" = "$TUIW_TEST_FAIL_CMD" ]; then
  count_file="$TUIW_TEST_STATE_DIR/calls-$1"
  n=0
  if [ -f "$count_file" ]; then n=$(cat "$count_file"); fi
  n=$((n + 1))
  printf '%s\n' "$n" > "$count_file"
  if [ "$TUIW_TEST_FAIL_TIMES" = always ] || [ "$n" -le "$TUIW_TEST_FAIL_TIMES" ]; then
    printf '%s\n' "$TUIW_TEST_FAIL_MSG" >&2
    exit 1
  fi
fi
exec {} -u -f /dev/null -L "$TUIW_TEST_SOCKET" "$@"
"#,
        shell_single_quote(&real_tmux.to_string_lossy())
    )
}

fn harness() -> &'static Harness {
    HARNESS.get_or_init(|| {
        let real_tmux = find_real_tmux();
        let wrapper_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tuiw-tmux-wrapper");
        fs::create_dir_all(&wrapper_dir).expect("create wrapper dir");
        // Write under a private name and rename into place: other test processes
        // may exec the published file at the same time.
        let staging = wrapper_dir.join(format!("tmux.{}.tmp", std::process::id()));
        fs::write(&staging, wrapper_script(&real_tmux)).expect("write tmux wrapper");
        fs::set_permissions(&staging, fs::Permissions::from_mode(0o755))
            .expect("chmod tmux wrapper");
        fs::rename(&staging, wrapper_dir.join("tmux")).expect("publish tmux wrapper");
        Harness {
            real_tmux,
            wrapper_dir,
        }
    })
}

/// Writes an executable script. A test process forks children from
/// several threads, and one that inherits the open descriptor blocks `execve`
/// (`ETXTBSY`), so the file is written by a separate process.
pub fn write_executable(path: &Path, content: &str) {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .arg(content);
    assert_success(
        &output_with_deadline(cmd, "write an executable"),
        "write an executable",
    );
}

/// Root for per-test directories. A short path keeps the tmux socket path below
/// the `sun_path` limit on macOS, whose `TMPDIR` is long.
fn temp_root() -> PathBuf {
    let tmp = Path::new("/tmp");
    if tmp.is_dir() {
        tmp.to_path_buf()
    } else {
        std::env::temp_dir()
    }
}

pub fn describe(output: &Output) -> String {
    format!(
        "exit status: {:?}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Panics with the child's output unless it exited 0.
#[track_caller]
pub fn assert_success(output: &Output, what: &str) {
    assert!(
        output.status.success(),
        "{what}: expected success\n{}",
        describe(output)
    );
}

/// Panics with the child's output unless it exited with `code`.
#[track_caller]
pub fn assert_exit(output: &Output, code: i32, what: &str) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{what}: expected exit {code}\n{}",
        describe(output)
    );
}

/// Panics with the child's output unless `check` holds.
#[track_caller]
pub fn assert_output(output: &Output, check: bool, what: &str) {
    assert!(check, "{what}\n{}", describe(output));
}

fn read_in_background(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx
}

pub struct TimedOut {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn wait_until(child: &mut Child, deadline: Instant) -> Option<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait().expect("wait for child") {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Runs `command` with stdin closed and its output captured; kills it after `limit`.
pub fn output_within(mut command: Command, limit: Duration) -> Result<Output, TimedOut> {
    harness();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn child process");
    let stdout = read_in_background(child.stdout.take().expect("child stdout"));
    let stderr = read_in_background(child.stderr.take().expect("child stderr"));
    let deadline = Instant::now() + limit;
    let status = wait_until(&mut child, deadline);
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    // A grandchild may still hold the pipes; do not wait for it forever.
    let grace = Duration::from_secs(2);
    let collect = |rx: &mpsc::Receiver<Vec<u8>>| {
        let left = deadline
            .saturating_duration_since(Instant::now())
            .max(grace);
        rx.recv_timeout(left)
    };
    let (out, err) = (collect(&stdout), collect(&stderr));
    match (status, out, err) {
        (Some(status), Ok(stdout), Ok(stderr)) => Ok(Output {
            status,
            stdout,
            stderr,
        }),
        (_, out, err) => Err(TimedOut {
            stdout: out.unwrap_or_default(),
            stderr: err.unwrap_or_default(),
        }),
    }
}

/// Runs `command` like [`output_within`] with [`CHILD_DEADLINE`]; a timeout fails the test.
#[track_caller]
pub fn output_with_deadline(command: Command, what: &str) -> Output {
    match output_within(command, CHILD_DEADLINE) {
        Ok(output) => output,
        Err(timed_out) => panic!(
            "{what}: killed after {CHILD_DEADLINE:?}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            String::from_utf8_lossy(&timed_out.stdout),
            String::from_utf8_lossy(&timed_out.stderr)
        ),
    }
}

/// An isolated tmux server for one test. `Drop` kills the server and removes the
/// test directory, which holds the socket (`TMUX_TMPDIR`), `HOME` and state files.
pub struct TmuxTestEnv {
    temp_dir: PathBuf,
    home_dir: PathBuf,
    xdg_config_dir: PathBuf,
    state_dir: PathBuf,
    socket: String,
    path_env: OsString,
}

impl TmuxTestEnv {
    pub fn new() -> Self {
        let harness = harness();
        let pid = std::process::id();
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let socket = format!("tuiw-test-{pid}-{seq}");

        let temp_dir = temp_root().join(format!("tuiw-it-{pid}-{seq}"));
        let home_dir = temp_dir.join("home");
        let xdg_config_dir = home_dir.join(".config");
        let state_dir = temp_dir.join("state");

        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&home_dir).expect("create temp home dir");
        fs::create_dir_all(&state_dir).expect("create temp state dir");

        let existing_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![harness.wrapper_dir.clone()];
        paths.extend(std::env::split_paths(&existing_path));
        let path_env = std::env::join_paths(paths).expect("join PATH");

        Self {
            temp_dir,
            home_dir,
            xdg_config_dir,
            state_dir,
            socket,
            path_env,
        }
    }

    fn apply_env(&self, cmd: &mut Command) {
        cmd.env("PATH", &self.path_env)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("TUIW_TEST_FAIL_CMD")
            .env("TMUX_TMPDIR", &self.temp_dir)
            .env("TUIW_TEST_SOCKET", &self.socket)
            .env("TUIW_TEST_STATE_DIR", &self.state_dir)
            .env("HOME", &self.home_dir)
            .env("XDG_CONFIG_HOME", &self.xdg_config_dir);
    }

    pub fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tuiw"));
        self.apply_env(&mut cmd);
        cmd
    }

    /// Runs tuiw with `args`.
    #[track_caller]
    pub fn run(&self, args: &[&str]) -> Output {
        let mut cmd = self.command();
        cmd.args(args);
        output_with_deadline(cmd, &format!("tuiw {args:?}"))
    }

    /// Runs a shell script in the test directory; `$TUIW` is the tuiw executable.
    #[track_caller]
    pub fn run_in_shell(&self, script: &str) -> Output {
        let mut cmd = Command::new("/bin/sh");
        self.apply_env(&mut cmd);
        cmd.args(["-c", script])
            .env("TUIW", env!("CARGO_BIN_EXE_tuiw"))
            .current_dir(&self.temp_dir);
        output_with_deadline(cmd, script)
    }

    /// Runs tuiw with `args`; the tmux wrapper fails `tmux_command` with `message`
    /// for the first `times` calls (`None`: every call).
    #[track_caller]
    pub fn run_failing(
        &self,
        args: &[&str],
        tmux_command: &str,
        message: &str,
        times: Option<u32>,
    ) -> Output {
        let mut cmd = self.command();
        cmd.args(args)
            .env("TUIW_TEST_FAIL_CMD", tmux_command)
            .env("TUIW_TEST_FAIL_MSG", message)
            .env(
                "TUIW_TEST_FAIL_TIMES",
                times.map_or_else(|| "always".to_string(), |n| n.to_string()),
            );
        output_with_deadline(cmd, &format!("tuiw {args:?} (failing {tmux_command})"))
    }

    /// How many times the wrapper saw `tmux_command` while it was set to fail it
    /// (0 while the counter file is missing or being rewritten).
    pub fn failing_calls(&self, tmux_command: &str) -> u32 {
        fs::read_to_string(self.state_dir.join(format!("calls-{tmux_command}")))
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0)
    }

    /// Runs the real tmux against this test's server.
    #[track_caller]
    pub fn tmux(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(&harness().real_tmux);
        self.apply_env(&mut cmd);
        cmd.args(["-u", "-f", "/dev/null", "-L", &self.socket])
            .args(args);
        output_with_deadline(cmd, &format!("tmux {args:?}"))
    }

    /// Runs `create-session --command <command>` and returns the new session ID.
    #[track_caller]
    pub fn create(&self, command: &str) -> String {
        let output = self.run(&["session", "create-session", "--command", command]);
        session_id_of(&output)
    }

    pub fn home_dir(&self) -> &Path {
        &self.home_dir
    }

    pub fn temp_dir(&self) -> &Path {
        &self.temp_dir
    }

    /// Polls `get-screen --no-color` until the screen contains `expected`; the test
    /// fails with the last `get-screen` output if it never does.
    #[track_caller]
    pub fn poll_screen_for(&self, session_id: &str, expected: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let output = self.run(&[
                "session",
                "get-screen",
                "--session-id",
                session_id,
                "--no-color",
            ]);
            if output.status.success() {
                let screen = screen_of(&output);
                if screen.contains(expected) {
                    return screen;
                }
            }
            assert_output(
                &output,
                Instant::now() < deadline,
                &format!("screen did not show {expected:?} within {timeout:?}"),
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

/// Parses stdout as JSON; the test fails with the child's output if it is not.
#[track_caller]
pub fn json_of(output: &Output) -> serde_json::Value {
    match serde_json::from_slice(&output.stdout) {
        Ok(value) => value,
        Err(err) => panic!("stdout is not valid JSON ({err})\n{}", describe(output)),
    }
}

/// `SessionId` of a successful `create-session`.
#[track_caller]
pub fn session_id_of(output: &Output) -> String {
    assert_success(output, "create-session");
    match json_of(output)["SessionId"].as_str() {
        Some(id) => id.to_string(),
        None => panic!("no SessionId in output\n{}", describe(output)),
    }
}

/// `Screen` of a successful `get-screen` or `wait-for-screen`.
#[track_caller]
pub fn screen_of(output: &Output) -> String {
    assert_success(output, "screen command");
    match json_of(output)["Screen"].as_str() {
        Some(screen) => screen.to_string(),
        None => panic!("no Screen in output\n{}", describe(output)),
    }
}

impl TmuxTestEnv {
    fn real_tmux_quiet(&self, args: &[&str]) -> Option<Output> {
        let mut cmd = Command::new(&harness().real_tmux);
        self.apply_env(&mut cmd);
        cmd.args(["-f", "/dev/null", "-L", &self.socket]).args(args);
        output_within(cmd, CHILD_DEADLINE).ok()
    }
}

impl Drop for TmuxTestEnv {
    fn drop(&mut self) {
        let _ = self.real_tmux_quiet(&["kill-server"]);
        // kill-server returns before the server and the programs in its panes
        // have exited (a shell may still write $HOME/.bash_history), so wait for
        // the server to be gone and retry the removal.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let stopped = self.real_tmux_quiet(&["list-sessions"]).is_none_or(|out| {
                let stderr = String::from_utf8_lossy(&out.stderr);
                stderr.contains("no server running") || stderr.contains("error connecting to")
            });
            if stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        for _ in 0..50 {
            match fs::remove_dir_all(&self.temp_dir) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => break,
            }
        }
    }
}
