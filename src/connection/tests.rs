//! End to end over the socket and through the `--mcp` relay process, against
//! a headless editor, plus the protocol's two eras.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use serde_json::{Value, json};

use super::mcp::Relay;
use super::{ENDPOINT, Server};
use crate::commands::{Queue, run_queue, tests::editor};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tecta-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A headless editor listening, its files in `dir`.
fn serving(dir: &Path) -> (App, Server) {
    let mut app = editor();
    app.init_resource::<Queue>()
        .add_message::<bevy::window::RequestRedraw>()
        .add_systems(Update, run_queue);
    let submit = app.world().resource::<Queue>().submit(Arc::new(|| {}));
    let server = Server::start(dir, submit).unwrap();
    (app, server)
}

/// Runs the editor until the client is done.
fn drive<T>(app: &mut App, client: JoinHandle<T>) -> T {
    let start = Instant::now();
    while !client.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(60), "client stuck");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    client.join().unwrap()
}

fn endpoint(dir: &Path) -> (u16, Value) {
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join(ENDPOINT)).unwrap()).unwrap();
    (v["port"].as_u64().unwrap() as u16, v["secret"].clone())
}

/// Sends `lines` and returns what comes back before the server closes or a
/// short silence.
fn exchange(port: u16, lines: &[String]) -> Vec<Value> {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    for line in lines {
        // The server may have closed already.
        let _ = writeln!(stream, "{line}");
    }
    let mut reader = BufReader::new(stream);
    let mut out = Vec::new();
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
        out.push(serde_json::from_str(&line).unwrap());
        line.clear();
    }
    out
}

#[test]
fn socket_runs_commands_only_with_the_secret() {
    let dir = folder("socket");
    let (mut app, server) = serving(&dir);
    let (port, secret) = endpoint(&dir);
    assert_eq!(secret.as_str().unwrap().len(), 64);
    let create =
        json!({ "command": "wall.create", "arguments": { "start": [0, 0], "end": [4, 0] } })
            .to_string();

    let replies = drive(&mut app, {
        let hello = json!({ "secret": secret }).to_string();
        let create = create.clone();
        std::thread::spawn(move || {
            exchange(
                port,
                &[
                    hello,
                    create,
                    json!({ "command": "wall.create", "arguments": {} }).to_string(),
                    json!({ "command": "object.list" }).to_string(),
                ],
            )
        })
    });
    assert_eq!(replies.len(), 4);
    assert!(replies[0]["ok"]["tecta"].is_string());
    assert_eq!(replies[1]["ok"]["type"], "wall");
    assert_eq!(replies[2]["error"]["code"], "missing_param");
    assert_eq!(replies[3]["ok"]["total"], 1);

    // Wrong secret, no secret, and what a browser would send: nothing runs.
    let page = format!(
        "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n{}\n{create}",
        json!({ "secret": secret })
    );
    for lines in [
        vec![
            json!({ "secret": "0".repeat(64) }).to_string(),
            create.clone(),
        ],
        vec![create.clone()],
        vec![page],
    ] {
        let replies = drive(&mut app, std::thread::spawn(move || exchange(port, &lines)));
        assert!(replies.is_empty(), "{replies:?}");
    }
    for _ in 0..5 {
        app.update();
    }
    let world = app.world_mut();
    let mut walls = world.query::<&crate::walls::Wall>();
    assert_eq!(walls.iter(world).count(), 1);

    drop(server);
    assert!(!dir.join(ENDPOINT).exists());
    std::thread::sleep(Duration::from_millis(100));
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

fn modern(id: u64, method: &str, mut params: Value) -> String {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

#[test]
fn relay_speaks_both_eras_and_lists_tools_without_the_app() {
    let dir = folder("relay");
    let mut relay = Relay::new(Some(dir.clone()));
    let mut ask = |line: String| relay.message(&line).unwrap();

    for version in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"] {
        let hello = ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": version, "capabilities": {} } })
        .to_string());
        assert_eq!(hello["result"]["protocolVersion"], version);
        assert!(hello["result"]["capabilities"]["tools"].is_object());
        assert!(hello["result"].get("resultType").is_none());
    }
    let newer = ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2099-01-01" } })
    .to_string());
    assert_eq!(newer["result"]["protocolVersion"], "2025-11-25");

    let discover = ask(modern(2, "server/discover", json!({})));
    assert_eq!(discover["result"]["resultType"], "complete");
    assert_eq!(
        discover["result"]["supportedVersions"],
        json!(["2026-07-28"])
    );
    let list = ask(modern(3, "tools/list", json!({})));
    assert_eq!(list["result"]["cacheScope"], "private");
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), crate::commands::registry().len());
    assert!(tools.iter().any(|t| t["name"] == "wall_create"));
    let called = ask(modern(
        4,
        "tools/call",
        json!({ "name": "scene_summary", "arguments": {} }),
    ));
    assert_eq!(called["result"]["isError"], true);
    let text = called["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("not_running") && text.contains("AI connection"),
        "{text}"
    );

    let old = modern(5, "tools/list", json!({})).replace("2026-07-28", "1900-01-01");
    assert_eq!(ask(old)["error"]["code"], -32022);
    let bare = json!({ "jsonrpc": "2.0", "id": 6, "method": "server/discover" }).to_string();
    assert_eq!(ask(bare)["error"]["code"], -32602);
    let unknown = ask(modern(7, "tools/call", json!({ "name": "nope" })));
    assert_eq!(unknown["error"]["code"], -32602);
    assert_eq!(
        ask(modern(8, "resources/list", json!({})))["error"]["code"],
        -32601
    );
    assert_eq!(ask("{".into())["error"]["code"], -32700);
    assert!(
        relay
            .message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The built program next to this test binary. `tests/mcp_relay.rs` makes
/// cargo build it.
fn program() -> PathBuf {
    let mut path = std::env::current_exe().unwrap();
    path.pop();
    path.pop();
    path.join("tecta.exe")
}

#[test]
fn relay_process_reaches_the_editor() {
    let exe = program();
    if !exe.is_file() {
        eprintln!("skipped: {} is not built", exe.display());
        return;
    }
    let local = folder("process");
    let (mut app, server) = serving(&local.join("TECTA"));
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "wall_create", "arguments": { "start": [0, 0], "end": [5, 0] } } }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "wall_update", "arguments": { "id": 999 } } }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
            "name": "history_undo" } }),
        // Stage 2 tools, with references and nested settings.
        json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "batch", "arguments": { "commands": [
                { "command": "wall.create", "args": { "start": [0, 0], "end": [5, 0] } },
                { "command": "wall.set_detail",
                  "args": { "ids": ["$0"], "piers": { "enabled": true, "spacing": 2 } } },
                { "command": "mass.push_pull",
                  "args": { "id": "$0", "side": "top", "distance": 0.5 } },
            ] } } }),
        json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {
            "name": "ornament_create",
            "arguments": { "kind": "window", "at": [9, 9], "settings": { "glass": true } } } }),
        json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {
            "name": "history_undo", "arguments": { "count": 2 } } }),
    ];
    let client = std::thread::spawn({
        let local = local.clone();
        move || {
            let mut child = Command::new(exe)
                .arg("--mcp")
                .env("LOCALAPPDATA", &local)
                .current_dir(&local)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            for line in &input {
                writeln!(stdin, "{line}").unwrap();
            }
            drop(stdin);
            child.wait_with_output().unwrap()
        }
    });
    let output = drive(&mut app, client);
    assert!(output.status.success());
    // Nothing but protocol messages on stdout.
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 7);
    for reply in &replies[4..] {
        assert_eq!(reply["result"]["isError"], false, "{reply}");
    }
    assert_eq!(replies[1]["result"]["isError"], false);
    assert_eq!(replies[2]["result"]["isError"], true);
    assert_eq!(replies[3]["result"]["isError"], false);
    app.update();
    let world = app.world_mut();
    let mut walls = world.query::<&crate::walls::Wall>();
    assert_eq!(walls.iter(world).count(), 0, "the wall was undone");
    let mut masses = world.query::<&crate::mass::Mass>();
    assert_eq!(masses.iter(world).count(), 0, "the ornament was undone");
    drop(server);
    let _ = std::fs::remove_dir_all(&local);
}
