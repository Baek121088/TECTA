//! `tecta.exe --mcp` as an AI client starts it, with no app to reach: it
//! opens no window, lists its tools, says what to do, and ends with stdin.
//! (Having this test also makes cargo build the program for the relay test
//! in `src/connection/tests.rs`.)

use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn relay_alone_lists_tools_and_explains_itself() {
    let local = std::env::temp_dir().join(format!("tecta-relay-{}", std::process::id()));
    std::fs::create_dir_all(&local).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_tecta"))
        .arg("--mcp")
        .env("LOCALAPPDATA", &local)
        .current_dir(&local)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"scene_summary"}}"#,
    ] {
        writeln!(stdin, "{line}").unwrap();
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines.iter().all(|l| l.starts_with('{')));
    assert!(lines[1].contains("\"wall_create\""));
    assert!(lines[2].contains("not_running") && lines[2].contains("\"isError\":true"));
    let _ = std::fs::remove_dir_all(&local);
}
