//! `tecta.exe --mcp`: a Model Context Protocol server on stdin and stdout
//! that relays tool calls to the running app. It opens no window and only
//! protocol messages go to stdout.
//!
//! It speaks both eras of the protocol: the `initialize` handshake of
//! 2024-11-05 to 2025-11-25, and the stateless 2026-07-28 with per-request
//! `_meta` and `server/discover`. Tools are listed from the command
//! registry, so they are there with or without the app.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::commands::{self, Access};

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";

const INSTRUCTIONS: &str = "Tools drive the TECTA architectural editor running on this \
computer. Units are metres, Y is up, plan points are [x, z]. Tool names are the command \
names with dots written as underscores (wall.create is wall_create). Start with \
scene_summary. Each edit is one undo step (history_undo); use batch to make several edits \
one all-or-nothing step. Check your work with view_capture.";

const UNAVAILABLE: &str = "TECTA is not running, or its AI connection is off. Start TECTA \
and turn on TECTA menu > AI connection.";

/// Runs until stdin closes.
pub fn run() {
    let mut relay = Relay::new(super::default_dir());
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Some(response) = relay.message(&line) else {
            continue;
        };
        if writeln!(stdout, "{response}")
            .and_then(|()| stdout.flush())
            .is_err()
        {
            break;
        }
    }
}

pub fn tool_name(command: &str) -> String {
    command.replace('.', "_")
}

fn tools() -> Vec<Value> {
    commands::registry()
        .iter()
        .map(|c| {
            json!({
                "name": tool_name(c.name),
                "description": c.description,
                "inputSchema": commands::schema(c),
                "annotations": { "readOnlyHint": c.access == Access::Read },
            })
        })
        .collect()
}

fn server_info() -> Value {
    json!({ "name": "tecta", "version": env!("CARGO_PKG_VERSION") })
}

fn failure(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

pub(super) struct Relay {
    dir: Option<PathBuf>,
    link: Option<BufReader<TcpStream>>,
}

impl Relay {
    pub(super) fn new(dir: Option<PathBuf>) -> Self {
        Self { dir, link: None }
    }

    /// The answer to one line from the client, if it wants one.
    pub(super) fn message(&mut self, line: &str) -> Option<Value> {
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            return Some(failure(Value::Null, -32700, "Parse error", None));
        };
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            // A response to us, or nothing we know.
            return (!request.is_object())
                .then(|| failure(Value::Null, -32600, "Invalid request", None));
        };
        // Notifications have no id and get no answer.
        let id = request.get("id")?.clone();
        let params = &request["params"];
        let meta = &params["_meta"];
        let version = meta.get(VERSION_KEY).and_then(Value::as_str);
        let modern = version.is_some() || method == "server/discover";
        if modern {
            if let Some(version) = version
                && version != MODERN
            {
                let supported: Vec<&str> = std::iter::once(MODERN).chain(LEGACY).collect();
                return Some(failure(
                    id,
                    -32022,
                    "Unsupported protocol version",
                    Some(json!({ "supported": supported, "requested": version })),
                ));
            }
            if version.is_none()
                || meta
                    .get("io.modelcontextprotocol/clientCapabilities")
                    .is_none()
            {
                return Some(failure(id, -32602, "Missing required _meta fields", None));
            }
        }
        let mut result = match method {
            "initialize" if !modern => {
                let asked = params["protocolVersion"].as_str().unwrap_or_default();
                let speak = if LEGACY.contains(&asked) {
                    asked
                } else {
                    LEGACY[0]
                };
                json!({
                    "protocolVersion": speak,
                    "capabilities": { "tools": {} },
                    "serverInfo": server_info(),
                    "instructions": INSTRUCTIONS,
                })
            }
            "ping" if !modern => json!({}),
            "server/discover" => json!({
                "supportedVersions": [MODERN],
                "capabilities": { "tools": {} },
                "instructions": INSTRUCTIONS,
                "ttlMs": 300_000,
                "cacheScope": "private",
            }),
            "tools/list" => {
                let mut result = json!({ "tools": tools() });
                if modern {
                    result["ttlMs"] = 300_000.into();
                    result["cacheScope"] = "private".into();
                }
                result
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                let Some(command) = commands::registry()
                    .iter()
                    .find(|c| tool_name(c.name) == name)
                else {
                    return Some(failure(id, -32602, &format!("Unknown tool: {name}"), None));
                };
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                self.call(command.name, arguments)
            }
            _ => return Some(failure(id, -32601, "Method not found", None)),
        };
        if modern {
            result["resultType"] = "complete".into();
            result["_meta"] = json!({ "io.modelcontextprotocol/serverInfo": server_info() });
        }
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    /// Runs a command in the app and writes it as a tool result.
    fn call(&mut self, command: &str, arguments: Value) -> Value {
        let failed = |error: Value| {
            json!({
                "content": [{ "type": "text", "text": json!({ "error": error }).to_string() }],
                "isError": true,
            })
        };
        let mut response = match self.forward(command, &arguments) {
            Ok(response) => response,
            Err((code, message)) => {
                return failed(json!({ "code": code, "message": message }));
            }
        };
        if let Some(error) = response.get_mut("error") {
            return failed(error.take());
        }
        let mut value = response["ok"].take();
        let mut content = Vec::new();
        if let Some(image) = value
            .as_object_mut()
            .and_then(|v| v.remove("image_png_base64"))
        {
            content.push(json!({ "type": "image", "data": image, "mimeType": "image/png" }));
        }
        content.push(json!({ "type": "text", "text": value.to_string() }));
        json!({ "content": content, "isError": false })
    }

    /// Sends one command. Never resends: once it has left, a lost answer is
    /// reported, because the edit may have happened.
    fn forward(
        &mut self,
        command: &str,
        arguments: &Value,
    ) -> Result<Value, (&'static str, String)> {
        let unavailable = || ("not_running", UNAVAILABLE.to_owned());
        if self.link.as_ref().is_some_and(|l| closed(l.get_ref())) {
            self.link = None;
        }
        let link = match &mut self.link {
            Some(link) => link,
            None => {
                let link = self.connect().ok_or_else(unavailable)?;
                self.link.insert(link)
            }
        };
        let request = json!({ "command": command, "arguments": arguments });
        if writeln!(link.get_mut(), "{request}").is_err() {
            self.link = None;
            return Err(unavailable());
        }
        let answer = receive(link);
        if answer.is_none() {
            self.link = None;
        }
        answer.ok_or_else(|| {
            (
                "connection_lost",
                "The connection to TECTA was lost before it answered. The command may have \
                 run: check history_list before repeating it."
                    .to_owned(),
            )
        })
    }

    fn connect(&self) -> Option<BufReader<TcpStream>> {
        let bytes = std::fs::read(self.dir.as_ref()?.join(super::ENDPOINT)).ok()?;
        let endpoint: Value = serde_json::from_slice(&bytes).ok()?;
        let port = u16::try_from(endpoint["port"].as_u64()?).ok()?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).ok()?;
        stream.set_nodelay(true).ok()?;
        stream
            .set_read_timeout(Some(super::REPLY_TIME + Duration::from_secs(10)))
            .ok()?;
        let mut link = BufReader::new(stream);
        writeln!(
            link.get_mut(),
            "{}",
            json!({ "secret": endpoint["secret"] })
        )
        .ok()?;
        receive(&mut link)?.get("ok")?;
        Some(link)
    }
}

fn receive(link: &mut BufReader<TcpStream>) -> Option<Value> {
    let mut line = String::new();
    link.read_line(&mut line).ok().filter(|n| *n > 0)?;
    serde_json::from_str(&line).ok()
}

/// Whether the app has closed its end (it sends nothing unasked).
fn closed(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let gone = match stream.peek(&mut [0]) {
        Ok(0) => true,
        Ok(_) => false,
        Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
    };
    gone || stream.set_nonblocking(false).is_err()
}
