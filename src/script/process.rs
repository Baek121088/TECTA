//! The installed Python, running one script in its own process.
//!
//! Everything that can take time (finding Python, starting it, reading what
//! it prints) happens on threads; the editor only looks at [`Process`]. The
//! process lives in a Windows job object, so Stop, closing TECTA or a crash
//! of TECTA also end it and whatever it started.

use std::collections::VecDeque;
use std::io::Read;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};

/// The module scripts import.
const MODULE: &str = include_str!("../../python/tecta.py");
const BOOTSTRAP: &str = include_str!("bootstrap.py");
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Output lines kept, and the length one is cut at.
const MAX_LINES: usize = 2000;
const MAX_LINE: usize = 2000;
/// Names a Python to use instead of the one found on the PC.
const OVERRIDE: &str = "TECTA_PYTHON";

pub const NO_PYTHON: &str = "Python 3.8 or newer was not found on this PC. Install it from \
    python.org (keep \"py launcher\" or \"Add python.exe to PATH\" checked), then press Run again.";

/// One line of output; `open` while its end has not arrived.
pub struct Line {
    pub error: bool,
    pub text: String,
    open: bool,
}

/// What a script printed, the oldest lines dropped.
#[derive(Default)]
pub struct Output {
    pub lines: VecDeque<Line>,
    pub dropped: usize,
}

impl Output {
    pub fn push(&mut self, error: bool, text: &str) {
        for piece in text.split_inclusive('\n') {
            let ends = piece.ends_with('\n');
            let mut rest = piece.trim_end_matches(['\n', '\r']);
            // The other stream may have written since this one's open line.
            let mut open = self
                .lines
                .iter()
                .enumerate()
                .rev()
                .take(2)
                .find(|(_, l)| l.error == error)
                .filter(|(_, l)| l.open)
                .map(|(i, _)| i);
            // A line longer than the limit goes on in the next one.
            loop {
                let index = match open.take() {
                    Some(index) => index,
                    None => self.new_line(error),
                };
                let line = &mut self.lines[index];
                let mut room = MAX_LINE.saturating_sub(line.text.len()).min(rest.len());
                while !rest.is_char_boundary(room) {
                    room -= 1;
                }
                line.text.push_str(&rest[..room]);
                rest = &rest[room..];
                line.open = rest.is_empty() && !ends;
                if rest.is_empty() {
                    break;
                }
            }
        }
    }

    fn new_line(&mut self, error: bool) -> usize {
        self.lines.push_back(Line {
            error,
            text: String::new(),
            open: true,
        });
        if self.lines.len() > MAX_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.len() - 1
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.dropped = 0;
    }

    pub fn text(&self) -> String {
        let lines: Vec<&str> = self.lines.iter().map(|l| l.text.as_str()).collect();
        lines.join("\n")
    }
}

/// How a run ended by itself.
#[derive(Debug, PartialEq)]
pub enum End {
    Finished,
    /// With the line of the script and Python's message, when known.
    Failed {
        line: Option<usize>,
        message: String,
    },
    /// Python did not start.
    NotStarted(String),
}

/// What to run, and how the script reaches the editor.
pub struct Launch {
    /// A folder of this run's own, removed afterwards.
    pub dir: PathBuf,
    /// The editor's text.
    pub source: String,
    /// The script's file, when it has one.
    pub path: Option<PathBuf>,
    /// Where relative paths start when the script has no folder of its own.
    /// Never the run's folder, which is removed with what is in it.
    pub home: PathBuf,
    pub port: u16,
    pub secret: String,
}

#[derive(Default)]
struct State {
    job: Option<OwnedHandle>,
    cancelled: bool,
    end: Option<End>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    output: Arc<Mutex<Output>>,
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A script on its way; dropping it ends the process.
pub struct Process {
    shared: Arc<Shared>,
}

impl Process {
    pub fn start(launch: Launch, output: Arc<Mutex<Output>>) -> Self {
        let shared = Arc::new(Shared {
            output,
            ..Default::default()
        });
        let worker = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("script".into())
            .spawn(move || {
                let end = run(&launch, &worker);
                let _ = std::fs::remove_dir_all(&launch.dir);
                lock(&worker.state).end = Some(end);
            });
        if let Err(error) = spawned {
            lock(&shared.state).end = Some(End::NotStarted(error.to_string()));
        }
        Self { shared }
    }

    /// How it ended, once it has and all it printed has arrived.
    pub fn end(&self) -> Option<End> {
        lock(&self.shared.state).end.take()
    }

    /// Ends the script at once, whatever it is doing.
    pub fn stop(&self) {
        let mut state = lock(&self.shared.state);
        state.cancelled = true;
        if let Some(job) = &state.job {
            terminate(job);
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.stop();
    }
}

fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONDONTWRITEBYTECODE", "1");
    command
}

/// The interpreter itself. Asked rather than started through the `py`
/// launcher or the Store's alias, which may be stand-ins or wrappers.
fn find_python(chosen: Option<String>) -> Option<PathBuf> {
    let candidates: Vec<(&str, &[&str])> = match &chosen {
        Some(path) => vec![(path.as_str(), &[])],
        None => vec![("py", &["-3"]), ("python", &[]), ("python3", &[])],
    };
    candidates.into_iter().find_map(|(program, args)| {
        let output = command(program)
            .args(args)
            .args([
                "-c",
                "import sys; sys.exit(3) if sys.version_info < (3, 8) else print(sys.executable)",
            ])
            .output()
            .ok()?;
        let path = PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
        (output.status.success() && path.is_file()).then_some(path)
    })
}

fn run(launch: &Launch, shared: &Arc<Shared>) -> End {
    let chosen = std::env::var(OVERRIDE).ok().filter(|v| !v.is_empty());
    let Some(python) = find_python(chosen) else {
        return End::NotStarted(NO_PYTHON.into());
    };
    match spawn(&python, launch, shared) {
        Ok(end) => end,
        Err(error) => End::NotStarted(format!("Cannot run {}: {error}", python.display())),
    }
}

fn spawn(python: &Path, launch: &Launch, shared: &Arc<Shared>) -> std::io::Result<End> {
    let dir = &launch.dir;
    std::fs::create_dir_all(dir)?;
    let source = dir.join("_source.py");
    let bootstrap = dir.join("_tecta_run.py");
    let report = dir.join("_error.json");
    std::fs::write(&source, &launch.source)?;
    std::fs::write(&bootstrap, BOOTSTRAP)?;
    std::fs::write(dir.join("tecta.py"), MODULE)?;
    let name = launch
        .path
        .as_deref()
        .map_or_else(|| "untitled.py".into(), |p| p.display().to_string());
    // A saved script's relative paths start in its own folder.
    let spare;
    let cwd = match launch
        .path
        .as_deref()
        .and_then(Path::parent)
        .filter(|p| p.is_dir())
    {
        Some(own) => own,
        None if std::fs::create_dir_all(&launch.home).is_ok() => &launch.home,
        // TECTA's own folder may be read-only; this one is kept as well.
        None => {
            spare = std::env::temp_dir().join("tecta-scripts");
            std::fs::create_dir_all(&spare)?;
            &spare
        }
    };

    let job = new_job()?;
    let mut child = {
        // Held across the start, so Stop finds the job or keeps it from starting.
        let mut state = lock(&shared.state);
        if state.cancelled {
            return Ok(End::Finished);
        }
        let mut child = command(python)
            .arg("-u")
            .arg(&bootstrap)
            .args([source.as_os_str(), name.as_ref(), report.as_os_str()])
            .current_dir(cwd)
            .env("TECTA_SCRIPT_PORT", launch.port.to_string())
            .env("TECTA_SCRIPT_SECRET", &launch.secret)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Err(error) = assign(&job, child.as_raw_handle()) {
            let _ = child.kill();
            return Err(error);
        }
        state.job = Some(job);
        child
    };
    let readers = [
        child
            .stdout
            .take()
            .map(|pipe| read(pipe, false, shared.output.clone())),
        child
            .stderr
            .take()
            .map(|pipe| read(pipe, true, shared.output.clone())),
    ];
    let status = child.wait()?;
    // Ends anything the script left running, which would keep the pipes open.
    if let Some(job) = &lock(&shared.state).job {
        terminate(job);
    }
    for reader in readers.into_iter().flatten().flatten() {
        let _ = reader.join();
    }
    if status.success() {
        return Ok(End::Finished);
    }
    let report: Option<serde_json::Value> = std::fs::read(&report)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    Ok(End::Failed {
        line: report
            .as_ref()
            .and_then(|r| r["line"].as_u64())
            .map(|line| line as usize),
        message: report
            .as_ref()
            .and_then(|r| r["message"].as_str())
            .map_or_else(
                || match status.code() {
                    Some(code) => format!("The script exited with code {code}"),
                    None => "Python ended unexpectedly".into(),
                },
                str::to_owned,
            ),
    })
}

/// Moves what arrives on `pipe` into the output until the process closes it.
fn read(
    mut pipe: impl Read + Send + 'static,
    error: bool,
    output: Arc<Mutex<Output>>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("script-output".into())
        .spawn(move || {
            let mut chunk = [0u8; 4096];
            // The bytes of a character split between two reads.
            let mut pending: Vec<u8> = Vec::new();
            loop {
                let n = match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                pending.extend_from_slice(&chunk[..n]);
                let complete = match std::str::from_utf8(&pending) {
                    Ok(_) => pending.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => pending.len(),
                };
                lock(&output).push(error, &String::from_utf8_lossy(&pending[..complete]));
                pending.drain(..complete);
            }
            if !pending.is_empty() {
                lock(&output).push(error, &String::from_utf8_lossy(&pending));
            }
        })
}

// ------------------------------------------------------------ job object

#[repr(C)]
#[derive(Default)]
struct BasicLimits {
    process_time: i64,
    job_time: i64,
    flags: u32,
    min_working_set: usize,
    max_working_set: usize,
    active_processes: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    basic: BasicLimits,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process_memory: usize,
    peak_job_memory: usize,
}

const EXTENDED_LIMIT_INFORMATION: i32 = 9;
const KILL_ON_JOB_CLOSE: u32 = 0x2000;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const u8, name: *const u16) -> RawHandle;
    fn SetInformationJobObject(job: RawHandle, class: i32, info: *const u8, length: u32) -> i32;
    fn AssignProcessToJobObject(job: RawHandle, process: RawHandle) -> i32;
    fn TerminateJobObject(job: RawHandle, code: u32) -> i32;
}

fn check(ok: i32) -> std::io::Result<()> {
    if ok == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// A job whose processes end when its last handle closes, as it does when
/// TECTA ends in any way.
fn new_job() -> std::io::Result<OwnedHandle> {
    // SAFETY: no attributes and no name; the result is checked and owned.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a new handle that nothing else owns.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let limits = ExtendedLimits {
        basic: BasicLimits {
            flags: KILL_ON_JOB_CLOSE,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the structure matches the class and its own length.
    check(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            EXTENDED_LIMIT_INFORMATION,
            (&raw const limits).cast(),
            size_of::<ExtendedLimits>() as u32,
        )
    })?;
    Ok(job)
}

fn assign(job: &OwnedHandle, process: RawHandle) -> std::io::Result<()> {
    // SAFETY: both handles are open for the duration of the call.
    check(unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) })
}

fn terminate(job: &OwnedHandle) {
    // SAFETY: the handle is open. Failure means nothing is left to end.
    unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_joins_pieces_cuts_long_lines_and_stays_bounded() {
        let mut output = Output::default();
        output.push(false, "a");
        output.push(true, "bad\n");
        output.push(false, "b\nc\r\n\n");
        let lines: Vec<_> = output
            .lines
            .iter()
            .map(|l| (l.error, l.text.as_str()))
            .collect();
        assert_eq!(
            lines,
            [(false, "ab"), (true, "bad"), (false, "c"), (false, "")]
        );
        output.clear();
        let long = "벽".repeat(5000);
        output.push(false, &long);
        assert!(output.lines.iter().all(|l| l.text.len() <= MAX_LINE));
        assert_eq!(output.text().replace('\n', ""), long);
        for _ in 0..3 * MAX_LINES {
            output.push(false, "x\n");
        }
        assert_eq!(output.lines.len(), MAX_LINES);
        assert!(output.dropped >= 2 * MAX_LINES);
    }

    #[test]
    fn a_python_that_is_not_there_is_not_found() {
        assert_eq!(find_python(Some("Z:/no/python.exe".into())), None);
    }
}
