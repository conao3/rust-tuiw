use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static REAL_TMUX: OnceLock<PathBuf> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn real_tmux() -> &'static Path {
    REAL_TMUX
        .get_or_init(|| {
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
        })
        .as_path()
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub struct TmuxTestEnv {
    temp_dir: PathBuf,
    bin_dir: PathBuf,
    home_dir: PathBuf,
    xdg_config_dir: PathBuf,
    socket: String,
    path_env: std::ffi::OsString,
}

impl TmuxTestEnv {
    pub fn new() -> Self {
        let tmux_path = real_tmux();
        let pid = std::process::id();
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let socket = format!("tuiw-test-{pid}-{seq}");

        let temp_dir = std::env::temp_dir().join(format!("tuiw-it-{pid}-{seq}"));
        let bin_dir = temp_dir.join("bin");
        let home_dir = temp_dir.join("home");
        let xdg_config_dir = home_dir.join(".config");

        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&bin_dir).expect("create temp bin dir");
        fs::create_dir_all(&home_dir).expect("create temp home dir");

        let wrapper_path = bin_dir.join("tmux");
        let script = format!(
            "#!/bin/sh\nexec {} -L {} \"$@\"\n",
            shell_single_quote(&tmux_path.to_string_lossy()),
            shell_single_quote(&socket),
        );
        fs::write(&wrapper_path, script).expect("write tmux wrapper");
        fs::set_permissions(&wrapper_path, fs::Permissions::from_mode(0o755))
            .expect("chmod tmux wrapper");

        let existing_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![bin_dir.clone()];
        paths.extend(std::env::split_paths(&existing_path));
        let path_env = std::env::join_paths(paths).expect("join PATH");

        Self {
            temp_dir,
            bin_dir,
            home_dir,
            xdg_config_dir,
            socket,
            path_env,
        }
    }

    pub fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tuiw"));
        cmd.env("PATH", &self.path_env)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("HOME", &self.home_dir)
            .env("XDG_CONFIG_HOME", &self.xdg_config_dir);
        cmd
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.command()
            .args(args)
            .output()
            .expect("execute tuiw binary")
    }

    #[allow(dead_code)]
    pub fn home_dir(&self) -> &Path {
        &self.home_dir
    }

    #[allow(dead_code)]
    pub fn temp_dir(&self) -> &Path {
        &self.temp_dir
    }

    #[allow(dead_code)]
    pub fn bin_dir(&self) -> &Path {
        &self.bin_dir
    }

    #[allow(dead_code)]
    pub fn wait_for_screen(&self, session_id: &str, expected: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        let mut last_screen = String::new();
        while Instant::now() < deadline {
            let output = self.run(&[
                "session",
                "get-screen",
                "--session-id",
                session_id,
                "--no-color",
            ]);
            if output.status.success() {
                let value: serde_json::Value =
                    serde_json::from_slice(&output.stdout).expect("parse get-screen JSON");
                last_screen = value["Screen"].as_str().unwrap_or_default().to_string();
                if last_screen.contains(expected) {
                    return last_screen;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        last_screen
    }
}

impl Drop for TmuxTestEnv {
    fn drop(&mut self) {
        let _ = Command::new(real_tmux())
            .args(["-L", &self.socket, "kill-server"])
            .output();
        let _ = fs::remove_dir_all(&self.temp_dir);
    }
}
