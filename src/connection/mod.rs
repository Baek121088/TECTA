//! The "AI connection": while the switch in the TECTA menu is on, the app
//! listens on 127.0.0.1 and runs the commands a local client sends. Off (the
//! default) there is no socket at all.
//!
//! The port and a random secret are written to
//! `%LOCALAPPDATA%\TECTA\mcp.json`, which only this user can read. The
//! protocol, the one the `--mcp` relay ([`mcp`]) and later clients use, is
//! one JSON object per line:
//!
//! 1. client: `{"secret": "..."}`  server: `{"ok": {"tecta": "0.0.1"}}`
//! 2. client: `{"command": "wall.create", "arguments": {...}}`
//!    server: `{"ok": result}` or `{"error": {"code", "message", ...}}`
//!
//! Anything else closes the connection at once, so a web page that posts to
//! the port never gets a line read as a command.

pub mod mcp;
#[cfg(test)]
mod tests;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::prelude::*;
use bevy::winit::{EventLoopProxyWrapper, WinitUserEvent};
use serde_json::{Value, json};

use crate::commands::{Job, Queue, Submit};
use crate::project::Project;

/// Wakes the event loop from another thread.
pub(crate) fn waker(proxy: Option<&EventLoopProxyWrapper>) -> Arc<dyn Fn() + Send + Sync> {
    match proxy {
        Some(proxy) => {
            let proxy = (**proxy).clone();
            Arc::new(move || {
                let _ = proxy.send_event(WinitUserEvent::WakeUp);
            })
        }
        None => Arc::new(|| {}),
    }
}

/// Whether the switch is on, remembered between runs.
const SETTING: &str = "ai-connection";
/// Port and secret of the running app.
pub const ENDPOINT: &str = "mcp.json";
/// Longest request line.
const MAX_LINE: u64 = 4 * 1024 * 1024;
/// Time a client has to present the secret.
const AUTH_TIME: Duration = Duration::from_secs(5);
/// Time the editor has to answer a command.
pub const REPLY_TIME: Duration = Duration::from_secs(120);
const MAX_CLIENTS: usize = 16;

/// `%LOCALAPPDATA%\TECTA`.
pub fn default_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join("TECTA"))
}

#[derive(Resource)]
pub struct Connection {
    dir: Option<PathBuf>,
    server: Option<Server>,
    /// The switch as last acted on.
    on: bool,
}

impl Connection {
    pub fn in_dir(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            server: None,
            on: false,
        }
    }
}

pub struct ConnectionPlugin;

impl Plugin for ConnectionPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<Connection>() {
            app.insert_resource(Connection::in_dir(default_dir()));
        }
        app.add_message::<AppExit>()
            .add_systems(Startup, remember)
            .add_systems(Update, follow_switch)
            .add_systems(Last, close_on_exit);
    }
}

fn remember(connection: Res<Connection>, mut project: ResMut<Project>) {
    project.ai = connection.dir.as_ref().is_some_and(|dir| {
        std::fs::read_to_string(dir.join(SETTING)).is_ok_and(|text| text.trim() == "on")
    });
}

fn follow_switch(
    mut connection: ResMut<Connection>,
    project: Res<Project>,
    queue: Res<Queue>,
    proxy: Option<Res<EventLoopProxyWrapper>>,
) {
    if project.ai == connection.on {
        return;
    }
    connection.on = project.ai;
    connection.server = None;
    let Some(dir) = connection.dir.clone() else {
        warn!("AI connection: LOCALAPPDATA is not set");
        return;
    };
    let setting = if project.ai { "on" } else { "off" };
    if let Err(error) =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(SETTING), setting))
    {
        warn!("AI connection: cannot remember the switch: {error}");
    }
    if !project.ai {
        return;
    }
    // Waking the event loop answers a request at once, also when the window
    // is unfocused or minimised, without drawing while nothing happens.
    match Server::start(&dir, queue.submit(waker(proxy.as_deref()))) {
        Ok(server) => connection.server = Some(server),
        Err(error) => warn!("AI connection: cannot listen: {error}"),
    }
}

pub(crate) fn close_on_exit(mut exits: MessageReader<AppExit>, mut connection: ResMut<Connection>) {
    if exits.read().next().is_some() {
        connection.server = None;
    }
}

/// A listening socket and its clients; dropping it closes them all.
pub struct Server {
    address: SocketAddr,
    /// The file announcing the server, if it has one.
    endpoint: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    clients: Arc<Mutex<Vec<(u64, TcpStream)>>>,
}

impl Server {
    pub fn start(dir: &Path, submit: Submit) -> std::io::Result<Self> {
        let (mut server, secret) = Self::private(submit)?;
        let endpoint = dir.join(ENDPOINT);
        std::fs::create_dir_all(dir)?;
        std::fs::write(
            &endpoint,
            json!({ "port": server.port(), "secret": secret, "pid": std::process::id() })
                .to_string(),
        )?;
        server.endpoint = Some(endpoint);
        Ok(server)
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// A server announced nowhere, for a process TECTA starts itself and
    /// gives the port and the returned secret.
    pub fn private(submit: Submit) -> std::io::Result<(Self, String)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let secret = secret()?;
        let stop = Arc::new(AtomicBool::new(false));
        let clients = Arc::new(Mutex::new(Vec::new()));
        let server = Self {
            address,
            endpoint: None,
            stop: stop.clone(),
            clients: clients.clone(),
        };
        let key = secret.clone();
        std::thread::Builder::new()
            .name("ai-connection".into())
            .spawn(move || accept(listener, key, submit, stop, clients))?;
        Ok((server, secret))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the accept loop, which then drops the listener.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_secs(1));
        if let Ok(clients) = self.clients.lock() {
            for (_, client) in clients.iter() {
                let _ = client.shutdown(Shutdown::Both);
            }
        }
        // Another instance may have written its own since.
        if let Some(endpoint) = &self.endpoint {
            let ours = std::fs::read(endpoint)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .is_some_and(|v| {
                    v["port"] == self.address.port() && v["pid"] == std::process::id()
                });
            if ours {
                let _ = std::fs::remove_file(endpoint);
            }
        }
    }
}

fn accept(
    listener: TcpListener,
    secret: String,
    submit: Submit,
    stop: Arc<AtomicBool>,
    clients: Arc<Mutex<Vec<(u64, TcpStream)>>>,
) {
    let mut serial = 0;
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        serial += 1;
        let id = serial;
        {
            let (Ok(mut list), Ok(copy)) = (clients.lock(), stream.try_clone()) else {
                continue;
            };
            if list.len() >= MAX_CLIENTS {
                continue;
            }
            list.push((id, copy));
        }
        let (secret, submit, stop, list) = (
            secret.clone(),
            submit.clone(),
            stop.clone(),
            clients.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("ai-client".into())
            .spawn(move || {
                let _ = serve(&stream, &secret, &submit, &stop);
                let _ = stream.shutdown(Shutdown::Both);
                if let Ok(mut list) = list.lock() {
                    list.retain(|(other, _)| *other != id);
                }
            });
        if spawned.is_err()
            && let Ok(mut list) = clients.lock()
        {
            list.retain(|(other, _)| *other != id);
        }
    }
}

/// The next line, `None` at the end or past the length limit.
fn read_line(reader: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    let n = reader.by_ref().take(MAX_LINE).read_line(&mut line)?;
    Ok((n > 0 && line.ends_with('\n')).then_some(line))
}

fn serve(
    stream: &TcpStream,
    secret: &str,
    submit: &Submit,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(AUTH_TIME))?;
    let mut reader = BufReader::new(stream);
    let mut writer = stream;
    let Some(first) = read_line(&mut reader)? else {
        return Ok(());
    };
    let trusted = !looks_like_http(&first)
        && serde_json::from_str::<Value>(&first).is_ok_and(|v| v["secret"] == secret);
    if !trusted {
        return Ok(());
    }
    send(
        &mut writer,
        &json!({ "ok": { "tecta": env!("CARGO_PKG_VERSION") } }),
    )?;
    stream.set_read_timeout(None)?;
    while let Some(line) = read_line(&mut reader)? {
        if stop.load(Ordering::SeqCst) || looks_like_http(&line) {
            break;
        }
        let Ok(mut request) = serde_json::from_str::<Value>(&line) else {
            break;
        };
        let Some(command) = request["command"].as_str().map(str::to_owned) else {
            break;
        };
        let (reply, answer) = channel();
        let sent = submit.send(Job {
            run: submit.run(),
            command,
            args: request["arguments"].take(),
            reply,
        });
        let response = match sent.then(|| answer.recv_timeout(REPLY_TIME)) {
            Some(Ok(Ok(value))) => json!({ "ok": value }),
            Some(Ok(Err(error))) => json!({ "error": error.to_json() }),
            _ => json!({ "error": {
                "code": "no_answer",
                "message": "TECTA did not answer. The command may still run: check \
                    history.list before repeating it.",
            } }),
        };
        send(&mut writer, &response)?;
    }
    Ok(())
}

fn send(writer: &mut impl Write, value: &Value) -> std::io::Result<()> {
    let mut line = value.to_string();
    line.push('\n');
    writer.write_all(line.as_bytes())?;
    writer.flush()
}

fn looks_like_http(line: &str) -> bool {
    let start = line.trim_start();
    [
        "GET ", "POST ", "PUT ", "HEAD ", "OPTIONS ", "DELETE ", "PATCH ", "CONNECT ",
    ]
    .iter()
    .any(|m| start.starts_with(m))
}

/// 32 random bytes from the system, in hex.
fn secret() -> std::io::Result<String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
    }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let mut bytes = [0u8; 32];
    // SAFETY: the buffer is valid for the length passed, and no algorithm
    // handle is needed with this flag.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(std::io::Error::other("no random numbers"));
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
