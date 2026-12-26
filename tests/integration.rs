mod common;

use common::{
    TmuxTestEnv, assert_exit, assert_output, assert_success, describe, json_of,
    output_with_deadline, screen_of, session_id_of, write_executable,
};
use std::collections::BTreeSet;
use std::process::Output;
use std::time::{Duration, Instant};

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A successful `list-sessions` run and its `Sessions` entries.
struct Listing {
    output: Output,
    sessions: Vec<serde_json::Value>,
}

impl Listing {
    fn ids(&self) -> BTreeSet<String> {
        self.sessions
            .iter()
            .map(|s| {
                s["SessionId"]
                    .as_str()
                    .unwrap_or("<not a string>")
                    .to_string()
            })
            .collect()
    }

    #[track_caller]
    fn entry(&self, id: &str) -> &serde_json::Value {
        match self.sessions.iter().find(|s| s["SessionId"] == id) {
            Some(entry) => entry,
            None => panic!("{id} is not listed\n{}", describe(&self.output)),
        }
    }

    #[track_caller]
    fn check(&self, ok: bool, what: &str) {
        assert_output(&self.output, ok, what);
    }
}

#[track_caller]
fn list(env: &TmuxTestEnv) -> Listing {
    let output = env.run(&["session", "list-sessions"]);
    assert_success(&output, "list-sessions");
    let sessions = match json_of(&output)["Sessions"].as_array() {
        Some(sessions) => sessions.clone(),
        None => panic!("no Sessions array\n{}", describe(&output)),
    };
    Listing { output, sessions }
}

fn wait_contains(env: &TmuxTestEnv, id: &str, needle: &str, timeout_ms: &str) -> Output {
    env.run(&[
        "session",
        "wait-for-screen",
        "--session-id",
        id,
        "--contains",
        needle,
        "--timeout-ms",
        timeout_ms,
    ])
}

fn has_line(screen: &str, line: &str) -> bool {
    screen.lines().any(|l| l.trim_end() == line)
}

#[test]
fn tmux_session_lifecycle() {
    let env = TmuxTestEnv::new();

    let command = r#"sh -c 'stty -echo; printf "READY\n"; IFS= read -r first; IFS= read -r second; IFS= read -r third; printf "<%s>\n" "$first" "$second" "$third"; exec sleep 30'"#;
    let create = env.run(&[
        "session",
        "create-session",
        "--command",
        command,
        "--cwd",
        "/tmp",
    ]);
    let session_id = session_id_of(&create);

    env.poll_screen_for(&session_id, "READY", Duration::from_secs(5));

    for (args, what) in [
        (vec!["--keys", "hello"], "send-keys --keys"),
        (vec!["--text", "Down"], "send-keys --text Down"),
        (vec!["--text", "--日本語;"], "send-keys --text literal"),
    ] {
        let mut full = vec!["session", "send-keys", "--session-id", &session_id];
        full.extend(args);
        assert_success(&env.run(&full), what);
    }

    let expected = "<hello>\n<Down>\n<--日本語;>";
    env.poll_screen_for(&session_id, expected, Duration::from_secs(5));

    let delete = env.run(&["session", "delete-session", "--session-id", &session_id]);
    assert_success(&delete, "delete-session");

    let after = env.run(&["session", "get-screen", "--session-id", &session_id]);
    assert_exit(&after, 254, "get-screen after delete");
}

#[test]
fn create_session_missing_cwd_exits_254() {
    let env = TmuxTestEnv::new();
    let missing_dir = env.temp_dir().join("does-not-exist");

    let output = env.run(&[
        "session",
        "create-session",
        "--command",
        "bash",
        "--cwd",
        &missing_dir.to_string_lossy(),
    ]);
    assert_exit(&output, 254, "create-session with a missing --cwd");
}

#[test]
fn create_session_rejects_a_non_directory_cwd() {
    let env = TmuxTestEnv::new();
    let path = env.temp_dir().join("regular-file");
    std::fs::write(&path, "").unwrap();
    let output = env.run(&[
        "session",
        "create-session",
        "--command",
        "sleep 30",
        "--cwd",
        path.to_str().unwrap(),
    ]);
    assert_exit(&output, 254, "create with a file for --cwd");
    assert_output(
        &output,
        stderr_of(&output).contains("not a directory"),
        "cwd diagnostic",
    );
    assert!(list(&env).sessions.is_empty());
}

#[test]
fn parameter_errors_take_precedence_over_missing_tmux() {
    let env = TmuxTestEnv::new();
    let empty_dir = env.temp_dir().join("empty-path");
    std::fs::create_dir(&empty_dir).unwrap();
    for (args, parameter) in [
        (
            vec!["get-screen", "--session-id", "INVALID"],
            "--session-id",
        ),
        (vec!["create-session"], "--command"),
        (
            vec![
                "resize-session",
                "--session-id",
                "12345678",
                "--width",
                "10",
            ],
            "--height",
        ),
        (
            vec![
                "wait-for-screen",
                "--session-id",
                "12345678",
                "--contains",
                "",
            ],
            "--contains",
        ),
    ] {
        let mut cmd = env.command();
        cmd.env("PATH", &empty_dir).arg("session").args(args);
        let output = output_with_deadline(cmd, "invalid tuiw arguments without tmux");
        assert_exit(&output, 252, "invalid parameters without tmux");
        assert_output(
            &output,
            stderr_of(&output).contains(parameter),
            "parameter diagnostic",
        );
    }
}

#[test]
fn delete_session_reports_tmux_errors_without_relabeling_them() {
    let env = TmuxTestEnv::new();
    let id = env.create("sleep 30");
    let diagnostic = "error connecting to /synthetic (Permission denied)";
    let output = env.run_failing(
        &["session", "delete-session", "--session-id", &id],
        "kill-session",
        diagnostic,
        None,
    );
    assert_exit(&output, 254, "failed delete");
    assert_output(
        &output,
        stderr_of(&output).contains(diagnostic),
        "keep tmux diagnostic",
    );
    assert!(list(&env).ids().contains(&id));
}

#[test]
fn missing_tmux_in_path_exits_254_with_install_hint() {
    let env = TmuxTestEnv::new();
    let empty_dir = env.temp_dir().join("empty-path");
    std::fs::create_dir_all(&empty_dir).expect("create empty PATH dir");

    let mut cmd = env.command();
    cmd.env("PATH", &empty_dir)
        .args(["session", "list-sessions"]);
    let output = output_with_deadline(cmd, "tuiw with an empty PATH");

    assert_exit(&output, 254, "list-sessions without tmux");
    assert_output(
        &output,
        stderr_of(&output).contains("tmux not found"),
        "stderr should mention 'tmux not found'",
    );
}

#[test]
fn invalid_session_ids_exit_252_without_affecting_live_session() {
    let env = TmuxTestEnv::new();
    let live_id = env.create("sleep 30");

    let prefix = live_id[..4].to_string();
    let too_long = format!("{live_id}0");
    let invalid_ids = ["", prefix.as_str(), "DEADBEEF", too_long.as_str()];

    for bad_id in invalid_ids {
        for args in [
            vec!["session", "get-screen", "--session-id", bad_id],
            vec![
                "session",
                "send-keys",
                "--session-id",
                bad_id,
                "--keys",
                "a",
            ],
            vec!["session", "delete-session", "--session-id", bad_id],
            vec![
                "session",
                "wait-for-screen",
                "--session-id",
                bad_id,
                "--idle-ms",
                "1",
            ],
        ] {
            let output = env.run(&args);
            assert_exit(&output, 252, &format!("{args:?}"));
            assert_output(
                &output,
                stderr_of(&output).contains("--session-id"),
                &format!("stderr should mention --session-id for {args:?}"),
            );
        }
    }

    let check_live = env.run(&["session", "get-screen", "--session-id", &live_id]);
    assert_success(&check_live, "get-screen on the live session");
}

#[test]
fn long_invalid_session_id_is_echoed_truncated() {
    let env = TmuxTestEnv::new();
    let long_id = "a".repeat(5000);
    let output = env.run(&["session", "get-screen", "--session-id", &long_id]);
    assert_exit(&output, 252, "get-screen with a 5000-character id");
    let stderr = stderr_of(&output);
    assert_output(
        &output,
        stderr.contains(&"a".repeat(64)) && !stderr.contains(&"a".repeat(65)),
        "stderr should echo exactly the first 64 characters of the id",
    );
}

#[test]
fn delete_nonexistent_valid_session_id_exits_254() {
    let env = TmuxTestEnv::new();
    let live_id = env.create("sleep 30");

    let missing_id = if live_id == "00000000" {
        "ffffffff"
    } else {
        "00000000"
    };
    let output = env.run(&["session", "delete-session", "--session-id", missing_id]);
    assert_exit(&output, 254, "delete-session of a missing id");
}

#[test]
fn session_ids_target_exact_session_names() {
    let env = TmuxTestEnv::new();
    let other = "tuiw-0000aaaax";
    assert_success(
        &env.tmux(&["new-session", "-d", "-s", other, "sleep 30"]),
        "tmux new-session (not created by tuiw)",
    );

    let id = "0000aaaa";
    for args in [
        vec!["session", "delete-session", "--session-id", id],
        vec!["session", "get-screen", "--session-id", id],
        vec!["session", "send-keys", "--session-id", id, "--keys", "x"],
        vec![
            "session",
            "wait-for-screen",
            "--session-id",
            id,
            "--idle-ms",
            "1",
            "--timeout-ms",
            "300",
        ],
    ] {
        let output = env.run(&args);
        assert_exit(&output, 254, &format!("{args:?} next to {other}"));
        let alive = env.tmux(&["has-session", "-t", &format!("={other}")]);
        assert_success(&alive, &format!("{other} should survive {args:?}"));
    }
}

#[test]
fn parallel_create_session_and_list_sessions() {
    let env = TmuxTestEnv::new();
    let mut ids = BTreeSet::new();

    let results: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..16)
            .map(|_| s.spawn(|| env.run(&["session", "create-session", "--command", "sleep 30"])))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    for output in results {
        let id = session_id_of(&output);
        assert_output(&output, ids.insert(id), "duplicate SessionId returned");
    }
    assert_eq!(ids.len(), 16);

    let listing = list(&env);
    listing.check(listing.ids() == ids, &format!("expected exactly {ids:?}"));
}

#[test]
fn list_sessions_round_trips_command_with_tab_and_newline() {
    let env = TmuxTestEnv::new();
    let cmd = "sh -c 'true\t# tab\nsleep 30'";
    let id = env.create(cmd);

    let listing = list(&env);
    listing.check(
        listing.entry(&id)["Command"] == cmd,
        &format!("Command should be {cmd:?}"),
    );
}

#[test]
fn metadata_round_trips_in_a_non_utf8_locale() {
    let env = TmuxTestEnv::new();
    let command = "sleep 30 # 日本語\ttab\nline";
    let id = env.create(command);
    for args in [
        vec!["session", "list-sessions"],
        vec!["session", "describe-session", "--session-id", &id],
    ] {
        let mut cmd = env.command();
        cmd.args(&args).env("LC_ALL", "C");
        let output = output_with_deadline(cmd, "tuiw with LC_ALL=C");
        assert_success(&output, "tuiw with LC_ALL=C");
        let value = json_of(&output);
        let entry = value["Sessions"].get(0).unwrap_or(&value);
        assert_output(
            &output,
            entry["Command"] == command,
            &format!("Command should be {command:?}"),
        );
    }
}

#[test]
fn create_session_takes_cwd_literally() {
    let env = TmuxTestEnv::new();
    let marker = env.home_dir().join("injected");
    for name in [
        "plain",
        "a#{session_name}b",
        "x#Sy",
        "h##z",
        "s#[z",
        "h##[z",
        "%H;",
        "#(cd; touch injected)",
    ] {
        let cwd = env.temp_dir().join(name);
        std::fs::create_dir(&cwd).expect("create cwd");
        let cwd = cwd.canonicalize().expect("canonicalize cwd");
        let create = env.run(&[
            "session",
            "create-session",
            "--command",
            "pwd > pwd.txt; exec sleep 30",
            "--cwd",
            cwd.to_str().unwrap(),
        ]);
        let id = session_id_of(&create);
        let pwd = std::fs::read_to_string(cwd.join("pwd.txt")).unwrap_or_default();
        assert_eq!(pwd.trim_end_matches('\n'), cwd.to_str().unwrap());
        let listing = list(&env);
        listing.check(
            listing.entry(&id)["Cwd"] == cwd.to_str().unwrap(),
            &format!("Cwd should be {cwd:?}"),
        );
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "a directory name must not run a command");
}

#[test]
fn create_session_in_a_deleted_directory() {
    let env = TmuxTestEnv::new();
    let run = |extra: &str| {
        env.run_in_shell(&format!(
            r#"mkdir -p gone && cd gone && rmdir ../gone && exec "$TUIW" session create-session --command 'sleep 30' {extra}"#
        ))
    };
    assert_exit(&run(""), 254, "the default cwd is gone");
    session_id_of(&run("--cwd /"));
}

#[test]
fn list_sessions_round_trips_trailing_semicolons() {
    let env = TmuxTestEnv::new();
    let cwd = env.temp_dir().join("cwd;");
    std::fs::create_dir_all(&cwd).expect("create cwd ending in ;");
    let cwd = cwd.canonicalize().expect("canonicalize cwd");
    let cwd_str = cwd.to_string_lossy().into_owned();

    let mut expected = Vec::new();
    for cmd in ["sleep 30 # ;", r"sleep 30 # \;"] {
        let create = env.run(&[
            "session",
            "create-session",
            "--command",
            cmd,
            "--cwd",
            &cwd_str,
        ]);
        expected.push((session_id_of(&create), cmd));
    }

    let listing = list(&env);
    for (id, cmd) in expected {
        let entry = listing.entry(&id);
        listing.check(
            entry["Command"] == cmd && entry["Cwd"] == cwd_str.as_str(),
            &format!("{id} should have Command {cmd:?} and Cwd {cwd_str:?}"),
        );
    }
}

#[test]
fn list_sessions_lists_only_valid_session_ids() {
    let env = TmuxTestEnv::new();
    let created = env.create("sleep 30");
    for name in ["tuiw-0000bbbb", "tuiw-notours", "tuiw-0000aaaa9"] {
        assert_success(
            &env.tmux(&["new-session", "-d", "-s", name, "sleep 30"]),
            &format!("tmux new-session -s {name}"),
        );
    }

    let listing = list(&env);
    listing.check(
        listing.ids() == BTreeSet::from([created, "0000bbbb".to_string()]),
        "only valid session ids should be listed",
    );
    let bare = listing.entry("0000bbbb");
    listing.check(
        bare["Command"] == "" && bare["Cwd"] == "",
        "a session without options should have empty Command and Cwd",
    );
}

#[test]
fn list_sessions_without_server_is_empty() {
    let env = TmuxTestEnv::new();

    let never_started = env.tmux(&["list-sessions"]);
    assert_output(
        &never_started,
        stderr_of(&never_started).contains("error connecting to"),
        "precondition: no socket file yet",
    );
    let listing = list(&env);
    listing.check(listing.sessions.is_empty(), "no server: empty list");

    env.create("sleep 30");
    assert_success(&env.tmux(&["kill-server"]), "tmux kill-server");
    // kill-server returns before the server has exited; until then tmux may
    // answer "server exited unexpectedly". Wait for the stopped state.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let stopped = env.tmux(&["list-sessions"]);
        if stderr_of(&stopped).contains("no server running") {
            break;
        }
        assert_output(
            &stopped,
            Instant::now() < deadline,
            "precondition: socket file left by the stopped server",
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let listing = list(&env);
    listing.check(listing.sessions.is_empty(), "stopped server: empty list");

    for message in [
        "no server running on /nonexistent/socket",
        "error connecting to /nonexistent/socket (No such file or directory)",
    ] {
        let output = env.run_failing(
            &["session", "list-sessions"],
            "list-sessions",
            message,
            None,
        );
        assert_success(
            &output,
            &format!("list-sessions with tmux error {message:?}"),
        );
        assert_output(
            &output,
            json_of(&output)["Sessions"] == serde_json::json!([]),
            "expected an empty list",
        );
    }
}

#[test]
fn list_sessions_reports_other_tmux_errors() {
    let env = TmuxTestEnv::new();
    for message in [
        "open /nonexistent failed (No such file or directory)",
        "error connecting to /nonexistent (Permission denied)",
    ] {
        let output = env.run_failing(
            &["session", "list-sessions"],
            "list-sessions",
            message,
            None,
        );
        assert_exit(
            &output,
            254,
            &format!("list-sessions with tmux error {message:?}"),
        );
    }
}

#[test]
fn home_config_tuiw_dir_is_never_created() {
    let env = TmuxTestEnv::new();
    let id = env.create("sleep 30");
    list(&env);
    let delete = env.run(&["session", "delete-session", "--session-id", &id]);
    assert_success(&delete, "delete-session");

    assert!(
        !env.home_dir().join(".config").join("tuiw").exists(),
        "$HOME/.config/tuiw should never be created"
    );
}

#[test]
fn create_session_nonexistent_command_exits_254() {
    let env = TmuxTestEnv::new();
    let output = env.run(&[
        "session",
        "create-session",
        "--command",
        "nonexistent-command-xyz",
    ]);
    assert_exit(&output, 254, "create-session of a missing command");
    assert_output(&output, output.stdout.is_empty(), "stdout should be empty");
    let stderr = stderr_of(&output);
    assert_output(
        &output,
        stderr.contains("exited immediately") && stderr.contains("nonexistent-command-xyz"),
        "stderr should report immediate exit and command name",
    );

    let listing = list(&env);
    listing.check(
        listing.sessions.is_empty(),
        "no tuiw-* session should remain",
    );
}

/// Runs `create-session` on a server whose shell stays runnable (never blocked)
/// for `hold` before it runs the command, as a shell starved of CPU time does.
fn create_with_starved_shell(env: &TmuxTestEnv, command: &str, hold: Duration) -> Output {
    let gate = env.temp_dir().join("gate");
    let shell = env.temp_dir().join("starved-shell");
    let script = format!(
        "#!/bin/sh\nuntil [ -e '{}' ]; do :; done\nexec /bin/sh \"$@\"\n",
        gate.display()
    );
    write_executable(&shell, &script);
    let mut cmd = env.command();
    cmd.args(["session", "create-session", "--command", command])
        .env("SHELL", &shell);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(hold);
            std::fs::write(&gate, "").expect("open the gate");
        });
        output_with_deadline(cmd, "create-session with a starved shell")
    })
}

#[test]
fn create_session_reports_immediate_exit_of_a_starved_command() {
    for command in ["nonexistent-command-xyz", "true", "false"] {
        let env = TmuxTestEnv::new();
        let output = create_with_starved_shell(&env, command, Duration::from_millis(500));
        assert_exit(&output, 254, &format!("create-session of {command}"));
        assert_output(&output, output.stdout.is_empty(), "stdout should be empty");
        assert_output(
            &output,
            stderr_of(&output).contains(&format!("command exited immediately: {command}")),
            "stderr should report immediate exit and command name",
        );
        let listing = list(&env);
        listing.check(listing.sessions.is_empty(), "no session should remain");
    }
}

#[test]
fn create_session_reports_immediate_exit_when_dead_panes_remain() {
    let env = TmuxTestEnv::new();
    env.create("sleep 30");
    assert_success(
        &env.tmux(&["set-option", "-g", "remain-on-exit", "on"]),
        "set remain-on-exit",
    );
    let output = env.run(&["session", "create-session", "--command", "true"]);
    assert_exit(&output, 254, "create-session with remain-on-exit");
    let listing = list(&env);
    listing.check(listing.sessions.len() == 1, "the dead pane should be gone");
}

#[test]
fn create_session_accepts_a_command_that_never_blocks() {
    let env = TmuxTestEnv::new();
    let id = env.create("while :; do :; done");
    let listing = list(&env);
    listing.check(
        listing.ids() == BTreeSet::from([id]),
        "the session should be listed",
    );
}

#[test]
fn create_session_bash_succeeds_five_times() {
    let env = TmuxTestEnv::new();
    // Each delete closes the server's last session, so each create meets a
    // server that is exiting or gone.
    for i in 0..5 {
        let id = env.create("bash");
        let screen = env.run(&["session", "get-screen", "--session-id", &id]);
        assert_success(&screen, &format!("iteration {i}: get-screen of bash"));
        let delete = env.run(&["session", "delete-session", "--session-id", &id]);
        assert_success(&delete, &format!("iteration {i}: delete-session"));
    }
}

#[test]
fn create_session_empty_or_whitespace_command_exits_252() {
    let env = TmuxTestEnv::new();
    for bad_cmd in ["", "   "] {
        let output = env.run(&["session", "create-session", "--command", bad_cmd]);
        assert_exit(
            &output,
            252,
            &format!("create-session --command {bad_cmd:?}"),
        );
    }

    let listing = list(&env);
    listing.check(
        listing.sessions.is_empty(),
        "no session should have been created",
    );
}

const FORK_FAILED: &str = "create window failed: fork failed: Device not configured";

#[test]
fn create_session_retries_fork_failures() {
    let env = TmuxTestEnv::new();
    let output = env.run_failing(
        &["session", "create-session", "--command", "sleep 30"],
        "new-session",
        FORK_FAILED,
        Some(2),
    );
    let id = session_id_of(&output);
    assert_output(
        &output,
        env.failing_calls("new-session") == 3,
        "expected three new-session attempts",
    );
    let listing = list(&env);
    listing.check(
        listing.ids() == BTreeSet::from([id]),
        "the session should be listed",
    );
}

#[test]
fn create_session_retries_when_the_server_was_exiting() {
    let env = TmuxTestEnv::new();
    let output = env.run_failing(
        &["session", "create-session", "--command", "sleep 30"],
        "new-session",
        "server exited unexpectedly",
        Some(1),
    );
    let id = session_id_of(&output);
    assert_output(
        &output,
        env.failing_calls("new-session") == 2,
        "expected two new-session attempts",
    );
    let listing = list(&env);
    listing.check(
        listing.ids() == BTreeSet::from([id]),
        "the session should be listed",
    );
}

#[test]
fn create_session_gives_up_after_three_fork_failures() {
    let env = TmuxTestEnv::new();
    let start = Instant::now();
    let output = env.run_failing(
        &["session", "create-session", "--command", "sleep 30"],
        "new-session",
        FORK_FAILED,
        None,
    );
    let elapsed = start.elapsed();
    assert_exit(&output, 254, "create-session when every fork fails");
    assert_output(
        &output,
        stderr_of(&output).contains("fork failed"),
        "stderr should carry the tmux error",
    );
    assert_output(
        &output,
        env.failing_calls("new-session") == 3,
        "expected exactly three new-session attempts",
    );
    assert_output(
        &output,
        elapsed >= Duration::from_millis(200),
        &format!("two pauses of 100 ms expected, took {elapsed:?}"),
    );
}

#[test]
fn create_session_does_not_retry_other_errors() {
    let env = TmuxTestEnv::new();
    let output = env.run_failing(
        &["session", "create-session", "--command", "sleep 30"],
        "new-session",
        "some other failure",
        None,
    );
    assert_exit(&output, 254, "create-session with a non-transient error");
    assert_output(
        &output,
        env.failing_calls("new-session") == 1,
        "a non-transient error should not be retried",
    );
}

#[test]
fn create_session_kills_its_session_when_an_option_write_fails() {
    let env = TmuxTestEnv::new();
    let output = env.run_failing(
        &["session", "create-session", "--command", "sleep 30"],
        "set-option",
        "set-option exploded",
        None,
    );
    assert_exit(&output, 254, "create-session with a failing set-option");
    assert_output(&output, output.stdout.is_empty(), "stdout should be empty");
    assert_output(
        &output,
        env.failing_calls("set-option") == 1,
        "expected one set-option call",
    );

    let raw = env.tmux(&["list-sessions", "-F", "#{session_name}"]);
    assert_output(
        &raw,
        !String::from_utf8_lossy(&raw.stdout).contains("tuiw-"),
        "the created session should have been killed",
    );
    let listing = list(&env);
    listing.check(listing.sessions.is_empty(), "no session should be listed");
}

#[cfg(target_os = "linux")]
#[test]
fn stdout_write_failure_exits_255_and_leaves_no_session() {
    let env = TmuxTestEnv::new();
    let output =
        env.run_in_shell(r#"exec "$TUIW" session create-session --command 'sleep 30' > /dev/full"#);
    assert_exit(&output, 255, "create-session with a full stdout");
    assert_output(
        &output,
        stderr_of(&output).contains("failed to write to stdout"),
        "stderr should name the write failure",
    );
    let listing = list(&env);
    listing.check(listing.sessions.is_empty(), "no session should remain");
}

#[test]
fn debug_as_a_text_value_prints_no_debug_output() {
    let env = TmuxTestEnv::new();
    let id = env.create("sleep 30");
    let send = ["session", "send-keys", "--session-id", &id, "--text"];
    let literal = env.run(&[&send[..], &["--debug"]].concat());
    assert_success(&literal, "send-keys --text --debug");
    assert_output(
        &literal,
        literal.stderr.is_empty(),
        "stderr should be empty",
    );
    let debug = env.run(&[&send[..], &["x", "--debug"]].concat());
    assert_output(
        &debug,
        stderr_of(&debug).contains("[debug] parsed:"),
        "--debug should print the parsed parameters",
    );
}

#[test]
fn describe_session_and_resize_report_active_window_dimensions() {
    let env = TmuxTestEnv::new();
    let command = "sleep 30 # literal #{window_width}\n\t# second line";
    let id = env.create(command);
    let other = env.create("sleep 30");
    let describe = |id: &str| env.run(&["session", "describe-session", "--session-id", id]);
    let before = describe(&id);
    assert_success(&before, "describe before resize");
    let before = json_of(&before);
    let other_before = json_of(&describe(&other));
    let resize = env.run(&[
        "session",
        "resize-session",
        "--session-id",
        &id,
        "--width",
        "67",
        "--height",
        "19",
    ]);
    assert_success(&resize, "resize");
    assert!(resize.stdout.is_empty());
    let after = describe(&id);
    assert_success(&after, "describe after resize");
    assert_eq!(
        json_of(&after),
        serde_json::json!({
            "SessionId": id, "Command": command, "Cwd": before["Cwd"],
            "Width": 67, "Height": 19
        })
    );
    assert_eq!(json_of(&describe(&other)), other_before);
    assert_exit(
        &env.run(&[
            "session",
            "resize-session",
            "--session-id",
            &id,
            "--width",
            "0",
            "--height",
            "19",
        ]),
        252,
        "resize with zero width",
    );
    assert_success(
        &env.run(&["session", "delete-session", "--session-id", &id]),
        "delete",
    );
    assert_exit(
        &describe(&id),
        254,
        "describe missing exact session with another session alive",
    );
    assert_exit(
        &env.run(&[
            "session",
            "resize-session",
            "--session-id",
            &id,
            "--width",
            "67",
            "--height",
            "19",
        ]),
        254,
        "resize missing exact session",
    );
}

#[test]
fn get_screen_and_wait_distinguish_colored_and_plain_captures() {
    let env = TmuxTestEnv::new();
    let id = env.create(
        r#"printf '\033[31mCOLOR-\347\224\273\351\235\242\033[0m normal\n'; exec sleep 30"#,
    );
    let needle = "COLOR-画面 normal";
    let ready = wait_contains(&env, &id, needle, "5000");
    let plain = screen_of(&ready);
    assert!(plain.contains(needle));
    assert!(!plain.contains('\x1b'));
    let colored = screen_of(&env.run(&["session", "get-screen", "--session-id", &id]));
    assert!(colored.contains("\x1b[31mCOLOR-画面"), "{colored:?}");
    let stripped =
        screen_of(&env.run(&["session", "get-screen", "--session-id", &id, "--no-color"]));
    assert_eq!(stripped, plain);
}

#[test]
fn get_screen_history_includes_scrollback() {
    let env = TmuxTestEnv::new();
    let id = env.create("sh -c 'seq 1 100; echo DONE_SEQ; sleep 30'");

    assert_success(
        &wait_contains(&env, &id, "DONE_SEQ", "5000"),
        "wait DONE_SEQ",
    );

    let visible = env.run(&["session", "get-screen", "--session-id", &id, "--no-color"]);
    assert_output(
        &visible,
        !screen_of(&visible).contains("1\n2\n"),
        "visible screen should not contain scrolled-off lines 1..2",
    );

    let history = env.run(&[
        "session",
        "get-screen",
        "--session-id",
        &id,
        "--history",
        "--no-color",
    ]);
    let history_screen = screen_of(&history);
    let lines: Vec<&str> = history_screen.lines().map(str::trim).collect();
    let mut cursor = 0usize;
    for n in 1..=100 {
        let needle = n.to_string();
        let pos = lines[cursor..]
            .iter()
            .position(|line| *line == needle)
            .unwrap_or_else(|| {
                panic!(
                    "missing number {n} in order in history output\n{}",
                    describe(&history)
                )
            });
        cursor += pos + 1;
    }
}

#[test]
fn get_screen_join_lines_merges_wrapped_lines() {
    let env = TmuxTestEnv::new();
    let long_line = format!("START_{}_END", "a".repeat(90));
    let cmd = format!("sh -c 'printf \"%s\\n\" \"{long_line}\"; sleep 30'");
    let id = env.create(&cmd);

    assert_success(&wait_contains(&env, &id, "_END", "5000"), "wait _END");

    let without_join = env.run(&["session", "get-screen", "--session-id", &id, "--no-color"]);
    let screen_split = screen_of(&without_join);
    let lines: Vec<&str> = screen_split.lines().collect();
    assert_output(
        &without_join,
        !lines.iter().any(|line| line.contains(&long_line))
            && lines
                .windows(2)
                .any(|pair| pair[0].contains("START_") && pair[1].contains("_END")),
        "without --join-lines, the >80-char line should wrap onto the next row",
    );

    let with_join = env.run(&[
        "session",
        "get-screen",
        "--session-id",
        &id,
        "--join-lines",
        "--no-color",
    ]);
    assert_output(
        &with_join,
        screen_of(&with_join)
            .lines()
            .any(|line| line.contains(&long_line)),
        "with --join-lines, the >80-char line should come back as one line",
    );
}

#[test]
fn wait_for_screen_contains_and_followup_send_keys() {
    let env = TmuxTestEnv::new();
    let id = env.create("sh -c 'sleep 0.5; echo READY; read x; echo \"got:$x\"; sleep 30'");

    let wait_ready = wait_contains(&env, &id, "READY", "5000");
    assert_output(
        &wait_ready,
        json_of(&wait_ready)["SessionId"] == id.as_str(),
        "SessionId should be echoed",
    );
    assert_output(
        &wait_ready,
        screen_of(&wait_ready).contains("READY"),
        "Screen should contain READY",
    );

    let send = env.run(&[
        "session",
        "send-keys",
        "--session-id",
        &id,
        "--text",
        "hello",
    ]);
    assert_success(&send, "send-keys --text hello");

    assert_success(
        &wait_contains(&env, &id, "got:hello", "5000"),
        "wait got:hello",
    );
}

#[test]
fn send_keys_reaches_the_program_while_the_pane_is_in_copy_mode() {
    let env = TmuxTestEnv::new();
    let id = env.create("cat");
    let target = format!("=tuiw-{id}:");
    // `q` leaves copy mode, so a mode that reads the text would swallow the start of it.
    for (option, input) in [("--text", "quit text"), ("--keys", "quit keys")] {
        assert_success(&env.tmux(&["copy-mode", "-t", &target]), "enter copy mode");
        let send = env.run(&["session", "send-keys", "--session-id", &id, option, input]);
        assert_success(&send, &format!("send-keys {option} in copy mode"));
        assert_success(
            &wait_contains(&env, &id, input, "5000"),
            &format!("wait for the input of {option}"),
        );
    }
}

#[test]
fn wait_for_screen_success_screen_comes_from_the_matching_capture() {
    let env = TmuxTestEnv::new();
    // Clear screen and history (ESC [3J) every 10 ms and alternate two screens.
    let id = env.create(
        r#"sh -c 'c="\033[H\033[2J\033[3J"; while :; do printf "${c}FLASHNEEDLE\n"; sleep 0.01; printf "${c}OTHER\n"; sleep 0.01; done'"#,
    );
    for i in 0..20 {
        let wait = wait_contains(&env, &id, "FLASHNEEDLE", "10000");
        assert_output(
            &wait,
            screen_of(&wait).contains("FLASHNEEDLE"),
            &format!("run {i}: Screen should contain the matched text"),
        );
    }
}

#[test]
fn wait_for_screen_timeout_exits_254_with_screen_on_stderr() {
    let env = TmuxTestEnv::new();
    let id = env.create("sh -c 'echo VISIBLE_MARKER; sleep 30'");

    assert_success(
        &wait_contains(&env, &id, "VISIBLE_MARKER", "5000"),
        "wait VISIBLE_MARKER",
    );

    let start = Instant::now();
    let timeout = wait_contains(&env, &id, "never-printed", "300");
    let elapsed = start.elapsed();

    assert_exit(&timeout, 254, "wait never-printed");
    assert_output(
        &timeout,
        elapsed < Duration::from_secs(2),
        &format!("wait-for-screen timed out too slowly: {elapsed:?}"),
    );
    let stderr = stderr_of(&timeout);
    assert_output(
        &timeout,
        stderr.starts_with("wait-for-screen timed out after 300 ms\n")
            && stderr.contains("VISIBLE_MARKER"),
        "stderr should report the timeout and the last visible screen",
    );
}

#[test]
fn wait_for_screen_contains_finds_scrolled_off_line() {
    let env = TmuxTestEnv::new();
    let id = env.create("sh -c 'echo EARLY_SCROLL_MARKER; seq 1 100; echo AFTER_100; sleep 30'");

    assert_success(
        &wait_contains(&env, &id, "AFTER_100", "5000"),
        "wait AFTER_100",
    );

    let wait_early = wait_contains(&env, &id, "EARLY_SCROLL_MARKER", "2000");
    let screen = screen_of(&wait_early);
    assert_output(
        &wait_early,
        !screen.contains("EARLY_SCROLL_MARKER") && screen.contains("AFTER_100"),
        "Screen should be the visible screen of the matching capture",
    );
}

#[test]
fn wait_for_screen_contains_finds_text_split_by_a_soft_wrap() {
    let env = TmuxTestEnv::new();
    let id = env.create(r#"sh -c 'printf "%078dSPLITNEEDLE\n" 0; echo PRINTED; sleep 30'"#);

    let wait = wait_contains(&env, &id, "SPLITNEEDLE", "5000");
    assert_success(&wait, "wait for a wrapped needle");

    let visible = env.run(&["session", "get-screen", "--session-id", &id, "--no-color"]);
    assert_output(
        &visible,
        screen_of(&visible).contains("SP\nLITNEEDLE"),
        "precondition: the needle should be split across two rows",
    );
}

#[test]
fn wait_for_screen_only_new_waits_for_output_after_the_call() {
    let env = TmuxTestEnv::new();
    let create = env.run(&[
        "session",
        "create-session",
        "--command",
        "env PS1=TUIW_PROMPT_ sh",
        "--cwd",
        &env.temp_dir().to_string_lossy(),
    ]);
    let id = session_id_of(&create);
    let mark = "ONLYNEW_MARK";

    // Send only once sh shows its prompt; input typed earlier is echoed by
    // the tty and the output then lands on the prompt line.
    assert_success(
        &wait_contains(&env, &id, "TUIW_PROMPT_", "10000"),
        "wait for the sh prompt",
    );

    // The command prints its output only once the test creates `stop`, so the
    // test controls when the output line appears.
    let send = env.run(&[
        "session",
        "send-keys",
        "--session-id",
        &id,
        "--text",
        &format!("until [ -e stop ]; do sleep 0.05; done; echo {mark}"),
    ]);
    assert_success(&send, "send-keys");

    // Default: the echoed command line already matches.
    let default = wait_contains(&env, &id, mark, "10000");
    let screen = screen_of(&default);
    assert_output(
        &default,
        screen.contains(&format!("echo {mark}")) && !has_line(&screen, mark),
        "default --contains should return on the echoed command line",
    );

    // --only-new must keep waiting while only the echoed line is there. The
    // wrapper counts its capture-pane calls; after two polls the output is let out.
    let only_new = std::thread::scope(|s| {
        let wait = s.spawn(|| {
            env.run_failing(
                &[
                    "session",
                    "wait-for-screen",
                    "--session-id",
                    &id,
                    "--contains",
                    mark,
                    "--only-new",
                    "--timeout-ms",
                    "20000",
                ],
                "capture-pane",
                "unused",
                Some(0),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while env.failing_calls("capture-pane") < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::write(env.temp_dir().join("stop"), "").expect("create stop file");
        wait.join().expect("wait thread")
    });
    assert_output(
        &only_new,
        has_line(&screen_of(&only_new), mark),
        "--only-new should return after the output line appears",
    );

    let unchanged = env.run(&[
        "session",
        "wait-for-screen",
        "--session-id",
        &id,
        "--contains",
        mark,
        "--only-new",
        "--timeout-ms",
        "300",
    ]);
    assert_exit(&unchanged, 254, "--only-new with nothing new");
}

#[test]
fn wait_for_screen_only_new_requires_contains() {
    let env = TmuxTestEnv::new();
    let id = env.create("sleep 30");
    let output = env.run(&[
        "session",
        "wait-for-screen",
        "--session-id",
        &id,
        "--idle-ms",
        "10",
        "--only-new",
    ]);
    assert_exit(&output, 252, "--only-new without --contains");
}

#[test]
fn wait_for_screen_reports_a_session_that_ends() {
    let env = TmuxTestEnv::new();
    let stop_file = env.temp_dir().join("stop-session");
    let id = env.create(&format!(
        "sh -c 'echo LAST_WORDS; while [ ! -e {} ]; do sleep 0.05; done'",
        stop_file.display()
    ));

    // The wrapper counts the capture-pane calls of the wait without failing
    // them. Polls run one after another, so a second call means the first
    // capture has finished; only then is the session ended.
    let start = Instant::now();
    let output = std::thread::scope(|s| {
        let wait = s.spawn(|| {
            env.run_failing(
                &[
                    "session",
                    "wait-for-screen",
                    "--session-id",
                    &id,
                    "--contains",
                    "never-printed",
                    "--timeout-ms",
                    "20000",
                ],
                "capture-pane",
                "unused",
                Some(0),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while env.failing_calls("capture-pane") < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::write(&stop_file, "").expect("create stop file");
        wait.join().expect("wait thread")
    });
    let elapsed = start.elapsed();
    assert_exit(&output, 254, "wait on a session that ends");
    let stderr = stderr_of(&output);
    assert_output(
        &output,
        stderr.starts_with(&format!(
            "wait-for-screen stopped because session {id} ended\n"
        )) && stderr.contains("LAST_WORDS"),
        "stderr should say the session ended and show the last screen",
    );
    assert_output(
        &output,
        elapsed < Duration::from_secs(15),
        &format!("should stop when the session ends, took {elapsed:?}"),
    );

    let missing = wait_contains(&env, &id, "never-printed", "5000");
    assert_exit(&missing, 254, "wait on a missing session");
    assert_output(
        &missing,
        stderr_of(&missing).contains(&format!("session not found: {id}")),
        "stderr should say the session was not found",
    );
}

#[test]
fn wait_for_screen_idle_ms_succeeds_on_static_prompt() {
    let env = TmuxTestEnv::new();
    let id = env.create("sh -c 'echo STATIC_PROMPT; sleep 30'");

    let wait = env.run(&[
        "session",
        "wait-for-screen",
        "--session-id",
        &id,
        "--contains",
        "STATIC_PROMPT",
        "--idle-ms",
        "200",
        "--timeout-ms",
        "5000",
    ]);
    assert_success(&wait, "wait --contains --idle-ms");

    let wait_idle_only = env.run(&[
        "session",
        "wait-for-screen",
        "--session-id",
        &id,
        "--idle-ms",
        "200",
        "--timeout-ms",
        "5000",
    ]);
    assert_success(&wait_idle_only, "wait --idle-ms");
}

// Ticks every 20 ms. The idle threshold is 50 ticks long, so a scheduler stall
// of the ticker under load does not make the screen idle.
const TICKER: &str =
    r#"sh -c 'echo PRESENT_MARK; i=0; while :; do i=$((i+1)); echo "tick $i"; sleep 0.02; done'"#;

#[test]
fn wait_for_screen_idle_ms_times_out_on_a_changing_screen() {
    let env = TmuxTestEnv::new();
    let id = env.create(TICKER);
    let output = env.run(&[
        "session",
        "wait-for-screen",
        "--session-id",
        &id,
        "--idle-ms",
        "1000",
        "--timeout-ms",
        "2500",
    ]);
    assert_exit(
        &output,
        254,
        "--idle-ms on a screen that changes every 20 ms",
    );
}

#[test]
fn wait_for_screen_needs_both_contains_and_idle() {
    let env = TmuxTestEnv::new();
    let id = env.create(TICKER);
    assert_success(
        &wait_contains(&env, &id, "PRESENT_MARK", "5000"),
        "wait PRESENT_MARK",
    );
    let output = env.run(&[
        "session",
        "wait-for-screen",
        "--session-id",
        &id,
        "--contains",
        "PRESENT_MARK",
        "--idle-ms",
        "1000",
        "--timeout-ms",
        "2500",
    ]);
    assert_exit(
        &output,
        254,
        "--contains (present) --idle-ms on a changing screen",
    );
}

#[test]
fn wait_for_screen_without_conditions_exits_252() {
    let env = TmuxTestEnv::new();
    let id = env.create("sleep 30");

    let output = env.run(&["session", "wait-for-screen", "--session-id", &id]);
    assert_exit(&output, 252, "wait-for-screen without conditions");
}
