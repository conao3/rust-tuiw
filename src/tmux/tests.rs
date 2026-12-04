use super::wrapper;

#[tokio::test]
#[ignore]
async fn test_tmux_session_lifecycle() {
    let session_name = "test-rust-tuiw";

    if wrapper::session_exists(session_name).await.unwrap_or(false) {
        wrapper::kill_session(session_name).await.ok();
    }

    let command = r#"sh -c 'stty -echo; printf "READY\n"; IFS= read -r first; IFS= read -r second; IFS= read -r third; printf "<%s>\n" "$first" "$second" "$third"; exec sleep 30'"#;
    wrapper::create_session(session_name, command, "/tmp")
        .await
        .expect("failed to create session");

    assert!(
        wrapper::session_exists(session_name).await.unwrap(),
        "session should exist"
    );

    let ready = wait_for_output(session_name, "READY").await;
    assert!(
        ready.contains("READY"),
        "session did not become ready: {ready}"
    );

    wrapper::send_keys(session_name, "hello").await.unwrap();
    wrapper::send_keys(session_name, "Enter").await.unwrap();
    wrapper::send_text(session_name, "Down").await.unwrap();
    wrapper::send_keys(session_name, "Enter").await.unwrap();
    wrapper::send_text(session_name, "--日本語;").await.unwrap();
    wrapper::send_keys(session_name, "Enter").await.unwrap();

    let expected = "<hello>\n<Down>\n<--日本語;>";
    let output = wait_for_output(session_name, expected).await;

    wrapper::kill_session(session_name)
        .await
        .expect("failed to kill session");

    assert!(
        !wrapper::session_exists(session_name).await.unwrap(),
        "session should not exist after kill"
    );
    assert!(
        output.contains(expected),
        "unexpected terminal output: {output}"
    );
}

async fn wait_for_output(session_name: &str, expected: &str) -> String {
    let mut output = String::new();
    for _ in 0..40 {
        output = wrapper::capture_pane_with_color(session_name, false)
            .await
            .expect("failed to capture pane");
        if output.contains(expected) {
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(25)).await;
    }
    output
}
