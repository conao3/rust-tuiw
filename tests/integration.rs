mod common;

use common::TmuxTestEnv;
use serde_json::Value;
use std::time::Duration;

fn parse_json(stdout: &[u8]) -> Value {
    serde_json::from_slice(stdout).expect("stdout should be valid JSON")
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
    assert!(
        create.status.success(),
        "create-session failed: {}",
        String::from_utf8_lossy(&create.stderr)
    );
    let session_id = parse_json(&create.stdout)["SessionId"]
        .as_str()
        .expect("SessionId should be a string")
        .to_string();

    let ready = env.wait_for_screen(&session_id, "READY", Duration::from_secs(5));
    assert!(
        ready.contains("READY"),
        "session did not become ready: {ready}"
    );

    let send1 = env.run(&[
        "session",
        "send-keys",
        "--session-id",
        &session_id,
        "--keys",
        "hello",
    ]);
    assert!(
        send1.status.success(),
        "send-keys --keys failed: {}",
        String::from_utf8_lossy(&send1.stderr)
    );

    let send2 = env.run(&[
        "session",
        "send-keys",
        "--session-id",
        &session_id,
        "--text",
        "Down",
    ]);
    assert!(
        send2.status.success(),
        "send-keys --text Down failed: {}",
        String::from_utf8_lossy(&send2.stderr)
    );

    let send3 = env.run(&[
        "session",
        "send-keys",
        "--session-id",
        &session_id,
        "--text",
        "--日本語;",
    ]);
    assert!(
        send3.status.success(),
        "send-keys --text literal failed: {}",
        String::from_utf8_lossy(&send3.stderr)
    );

    let expected = "<hello>\n<Down>\n<--日本語;>";
    let screen = env.wait_for_screen(&session_id, expected, Duration::from_secs(5));
    assert!(
        screen.contains(expected),
        "unexpected terminal output: {screen}"
    );

    let delete = env.run(&["session", "delete-session", "--session-id", &session_id]);
    assert!(
        delete.status.success(),
        "delete-session failed: {}",
        String::from_utf8_lossy(&delete.stderr)
    );

    let after = env.run(&["session", "get-screen", "--session-id", &session_id]);
    assert_eq!(after.status.code(), Some(254));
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
    assert_eq!(
        output.status.code(),
        Some(254),
        "expected exit 254, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn missing_tmux_in_path_exits_254_with_install_hint() {
    let env = TmuxTestEnv::new();
    let empty_dir = env.temp_dir().join("empty-path");
    std::fs::create_dir_all(&empty_dir).expect("create empty PATH dir");

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tuiw"))
        .env("PATH", &empty_dir)
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .args(["session", "list-sessions"])
        .output()
        .expect("execute tuiw binary");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(254),
        "expected exit 254, stderr: {stderr}"
    );
    assert!(
        stderr.contains("tmux not found"),
        "expected stderr to mention 'tmux not found', got: {stderr}"
    );
}

#[test]
fn invalid_session_ids_exit_252_without_affecting_live_session() {
    let env = TmuxTestEnv::new();
    let create = env.run(&["session", "create-session", "--command", "sleep 30"]);
    assert!(
        create.status.success(),
        "create-session failed: {}",
        String::from_utf8_lossy(&create.stderr)
    );
    let live_id = parse_json(&create.stdout)["SessionId"]
        .as_str()
        .expect("SessionId")
        .to_string();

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
        ] {
            let output = env.run(&args);
            assert_eq!(
                output.status.code(),
                Some(252),
                "expected exit 252 for args {args:?}, got {:?}, stderr: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("--session-id"),
                "expected stderr to mention --session-id for {args:?}, got: {stderr}"
            );
        }
    }

    let check_live = env.run(&["session", "get-screen", "--session-id", &live_id]);
    assert!(
        check_live.status.success(),
        "live session should still exist: {}",
        String::from_utf8_lossy(&check_live.stderr)
    );
}

#[test]
fn delete_nonexistent_valid_session_id_exits_254() {
    let env = TmuxTestEnv::new();
    let create = env.run(&["session", "create-session", "--command", "sleep 30"]);
    assert!(create.status.success());
    let live_id = parse_json(&create.stdout)["SessionId"]
        .as_str()
        .expect("SessionId")
        .to_string();

    let missing_id = if live_id == "00000000" {
        "ffffffff"
    } else {
        "00000000"
    };
    let output = env.run(&["session", "delete-session", "--session-id", missing_id]);
    assert_eq!(
        output.status.code(),
        Some(254),
        "expected exit 254, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn parallel_create_session_and_list_sessions() {
    let env = TmuxTestEnv::new();
    let mut ids = std::collections::BTreeSet::new();

    let results: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..16)
            .map(|_| s.spawn(|| env.run(&["session", "create-session", "--command", "sleep 30"])))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    for output in results {
        assert!(
            output.status.success(),
            "parallel create-session failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let id = parse_json(&output.stdout)["SessionId"]
            .as_str()
            .expect("SessionId")
            .to_string();
        assert!(ids.insert(id), "duplicate SessionId returned");
    }
    assert_eq!(ids.len(), 16);

    let list = env.run(&["session", "list-sessions"]);
    assert!(
        list.status.success(),
        "list-sessions failed: {}",
        String::from_utf8_lossy(&list.stderr)
    );
    let listed: std::collections::BTreeSet<String> = parse_json(&list.stdout)["Sessions"]
        .as_array()
        .expect("Sessions array")
        .iter()
        .map(|s| s["SessionId"].as_str().expect("SessionId").to_string())
        .collect();
    assert_eq!(listed, ids);
}

#[test]
fn list_sessions_round_trips_command_with_tab_and_newline() {
    let env = TmuxTestEnv::new();
    let cmd = "sh -c 'true\t# tab\nsleep 30'";
    let create = env.run(&["session", "create-session", "--command", cmd]);
    assert!(
        create.status.success(),
        "create-session failed: {}",
        String::from_utf8_lossy(&create.stderr)
    );
    let id = parse_json(&create.stdout)["SessionId"]
        .as_str()
        .expect("SessionId")
        .to_string();

    let list = env.run(&["session", "list-sessions"]);
    assert!(
        list.status.success(),
        "list-sessions failed: {}",
        String::from_utf8_lossy(&list.stderr)
    );
    let sessions = parse_json(&list.stdout)["Sessions"]
        .as_array()
        .expect("Sessions array")
        .clone();
    let entry = sessions
        .iter()
        .find(|s| s["SessionId"].as_str() == Some(id.as_str()))
        .expect("created session should be listed");
    assert_eq!(entry["Command"].as_str(), Some(cmd));
}

#[test]
fn home_config_tuiw_dir_is_never_created() {
    let env = TmuxTestEnv::new();
    let create = env.run(&["session", "create-session", "--command", "sleep 30"]);
    assert!(create.status.success());
    let id = parse_json(&create.stdout)["SessionId"]
        .as_str()
        .expect("SessionId")
        .to_string();

    let list = env.run(&["session", "list-sessions"]);
    assert!(list.status.success());

    let delete = env.run(&["session", "delete-session", "--session-id", &id]);
    assert!(delete.status.success());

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
    assert_eq!(
        output.status.code(),
        Some(254),
        "expected exit 254, got {:?}, stdout: {}, stderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "stdout should be empty on immediate exit, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("exited immediately") && stderr.contains("nonexistent-command-xyz"),
        "stderr should report immediate exit and command name, got: {stderr}"
    );

    let list = env.run(&["session", "list-sessions"]);
    assert!(list.status.success());
    let sessions = parse_json(&list.stdout)["Sessions"]
        .as_array()
        .expect("Sessions array")
        .clone();
    assert!(
        sessions.is_empty(),
        "no tuiw-* session should remain, got: {sessions:?}"
    );
}

#[test]
fn create_session_true_command_exits_254() {
    let env = TmuxTestEnv::new();
    let output = env.run(&["session", "create-session", "--command", "true"]);
    assert_eq!(
        output.status.code(),
        Some(254),
        "expected exit 254 for `true`, got {:?}, stdout: {}, stderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "stdout should be empty, got: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("exited immediately") && stderr.contains("true"),
        "stderr should report immediate exit and command name, got: {stderr}"
    );
}

#[test]
fn create_session_bash_succeeds_five_times() {
    let env = TmuxTestEnv::new();
    for i in 0..5 {
        let create = env.run(&["session", "create-session", "--command", "bash"]);
        assert!(
            create.status.success(),
            "iteration {i}: create-session --command bash failed: {}",
            String::from_utf8_lossy(&create.stderr)
        );
        let id = parse_json(&create.stdout)["SessionId"]
            .as_str()
            .expect("SessionId")
            .to_string();

        let screen = env.run(&["session", "get-screen", "--session-id", &id]);
        assert!(
            screen.status.success(),
            "iteration {i}: bash session {id} should exist: {}",
            String::from_utf8_lossy(&screen.stderr)
        );

        let delete = env.run(&["session", "delete-session", "--session-id", &id]);
        assert!(delete.status.success());
    }
}

#[test]
fn create_session_empty_or_whitespace_command_exits_252() {
    let env = TmuxTestEnv::new();
    for bad_cmd in ["", "   "] {
        let output = env.run(&["session", "create-session", "--command", bad_cmd]);
        assert_eq!(
            output.status.code(),
            Some(252),
            "expected exit 252 for --command {bad_cmd:?}, got {:?}, stdout: {}, stderr: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let list = env.run(&["session", "list-sessions"]);
    assert!(list.status.success());
    let sessions = parse_json(&list.stdout)["Sessions"]
        .as_array()
        .expect("Sessions array")
        .clone();
    assert!(
        sessions.is_empty(),
        "no session should have been created, got: {sessions:?}"
    );
}
