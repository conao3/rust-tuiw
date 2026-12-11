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
