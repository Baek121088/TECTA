//! The operating system's own file windows. Each runs on its own thread, so
//! the viewport keeps drawing while it is open.
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
};

/// One file window is open at a time.
static OPEN: AtomicBool = AtomicBool::new(false);

/// Files a window can be limited to: a name and its patterns.
pub(crate) type Filter = (&'static str, &'static str);
pub(crate) const PROJECTS: Filter = ("TECTA project", "*.tecta");
pub(crate) const MODELS: Filter = (
    "3D models",
    "*.glb;*.gltf;*.obj;*.fbx;*.usd;*.usda;*.usdc;*.usdz",
);
pub(crate) const SKIES: Filter = ("Environment pictures", "*.hdr;*.png");
pub(crate) const PICTURES: Filter = ("Pictures", "*.png");

/// What a window asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Open,
    OpenMany,
    Save,
}

/// Why the last file window could not be shown.
static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

/// Takes the reason the last file window did not open, if it did not.
pub(crate) fn problem() -> Option<String> {
    PROBLEM.lock().ok()?.take()
}

/// The answer of a file window, taken once it closes.
pub(crate) struct Pending(Mutex<Receiver<Vec<PathBuf>>>);

impl Pending {
    /// The chosen files once the window has closed (none if cancelled), or
    /// `None` while it is still open.
    pub(crate) fn poll(&self) -> Option<Vec<PathBuf>> {
        match self.0.lock().ok()?.try_recv() {
            Ok(files) => Some(files),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Vec::new()),
        }
    }
}

/// Takes the answer out of `slot` once there is one.
pub(crate) fn take(slot: &mut Option<Pending>) -> Option<Vec<PathBuf>> {
    let files = slot.as_ref()?.poll()?;
    *slot = None;
    Some(files)
}

/// Opens a file window titled `title`, starting at `start` (a folder, or a
/// file whose name is filled in). `None` if one is open already.
pub(crate) fn show(kind: Kind, title: &str, filter: Filter, start: &Path) -> Option<Pending> {
    if OPEN.swap(true, Ordering::SeqCst) {
        return None;
    }
    let (send, receive) = channel();
    let (title, start) = (title.to_owned(), start.to_owned());
    let owner = native::owner();
    let started = std::thread::Builder::new()
        .name("file window".into())
        .spawn(move || {
            let files = native::ask(owner, kind, &title, filter, &start);
            OPEN.store(false, Ordering::SeqCst);
            let _ = send.send(files);
        });
    if started.is_err() {
        OPEN.store(false, Ordering::SeqCst);
        return None;
    }
    Some(Pending(Mutex::new(receive)))
}

/// The files in a window's answer: one path, or a folder and then the names
/// in it.
fn chosen(answer: &[u16]) -> Vec<PathBuf> {
    let mut parts = answer
        .split(|c| *c == 0)
        .take_while(|part| !part.is_empty())
        .map(|part| PathBuf::from(String::from_utf16_lossy(part)));
    let Some(first) = parts.next() else {
        return Vec::new();
    };
    let names: Vec<_> = parts.map(|name| first.join(name)).collect();
    if names.is_empty() { vec![first] } else { names }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::ffi::c_void;

    #[repr(C)]
    struct OpenFileName {
        size: u32,
        owner: isize,
        instance: isize,
        filter: *const u16,
        custom_filter: *mut u16,
        max_custom_filter: u32,
        filter_index: u32,
        file: *mut u16,
        max_file: u32,
        file_title: *mut u16,
        max_file_title: u32,
        initial_dir: *const u16,
        title: *const u16,
        flags: u32,
        file_offset: u16,
        file_extension: u16,
        default_extension: *const u16,
        custom_data: isize,
        hook: *const c_void,
        template_name: *const u16,
        reserved: *mut c_void,
        reserved_flags: u32,
        flags_ex: u32,
    }
    const OVERWRITE_PROMPT: u32 = 0x2;
    const HIDE_READ_ONLY: u32 = 0x4;
    const NO_CHANGE_DIR: u32 = 0x8;
    const ALLOW_MULTI_SELECT: u32 = 0x200;
    const PATH_MUST_EXIST: u32 = 0x800;
    const FILE_MUST_EXIST: u32 = 0x1000;
    const EXPLORER: u32 = 0x80000;

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(request: *mut OpenFileName) -> i32;
        fn GetSaveFileNameW(request: *mut OpenFileName) -> i32;
        fn CommDlgExtendedError() -> u32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    }

    /// The app's window, if it is the one being used.
    pub(super) fn owner() -> isize {
        let mut process = 0;
        // SAFETY: plain queries; `process` outlives the call.
        unsafe {
            let window = GetForegroundWindow();
            if window != 0 {
                GetWindowThreadProcessId(window, &mut process);
            }
            if process == std::process::id() {
                window
            } else {
                0
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub(super) fn ask(
        owner: isize,
        kind: Kind,
        title: &str,
        (label, patterns): Filter,
        start: &Path,
    ) -> Vec<PathBuf> {
        let mut file = vec![0u16; 32768];
        let folder = if start.is_dir() {
            start
        } else {
            // Names no file can have are refused as a starting value.
            if let Some(name) = start.file_name().and_then(|n| n.to_str())
                && (kind == Kind::Save || start.is_file())
            {
                for (to, from) in file.iter_mut().zip(name.encode_utf16().take(255)) {
                    *to = from;
                }
            }
            start.parent().unwrap_or(start)
        };
        let folder = wide(&folder.to_string_lossy());
        let title = wide(title);
        let mut filter = wide(&format!("{label} ({patterns})\0{patterns}"));
        if kind != Kind::Save {
            filter.extend(wide("All files\0*.*"));
        }
        filter.push(0);
        let extension = wide(
            patterns
                .split(';')
                .next()
                .unwrap_or_default()
                .trim_start_matches("*."),
        );
        let mut request = OpenFileName {
            size: size_of::<OpenFileName>() as u32,
            owner,
            instance: 0,
            filter: filter.as_ptr(),
            custom_filter: std::ptr::null_mut(),
            max_custom_filter: 0,
            filter_index: 1,
            file: file.as_mut_ptr(),
            max_file: file.len() as u32,
            file_title: std::ptr::null_mut(),
            max_file_title: 0,
            initial_dir: folder.as_ptr(),
            title: title.as_ptr(),
            flags: EXPLORER
                | HIDE_READ_ONLY
                | NO_CHANGE_DIR
                | PATH_MUST_EXIST
                | match kind {
                    Kind::Open => FILE_MUST_EXIST,
                    Kind::OpenMany => FILE_MUST_EXIST | ALLOW_MULTI_SELECT,
                    Kind::Save => OVERWRITE_PROMPT,
                },
            file_offset: 0,
            file_extension: 0,
            default_extension: extension.as_ptr(),
            custom_data: 0,
            hook: std::ptr::null(),
            template_name: std::ptr::null(),
            reserved: std::ptr::null_mut(),
            reserved_flags: 0,
            flags_ex: 0,
        };
        // SAFETY: every pointer is to a zero-terminated buffer that outlives
        // the call, and `max_file` is the length of `file`.
        let accepted = unsafe {
            if kind == Kind::Save {
                GetSaveFileNameW(&mut request)
            } else {
                GetOpenFileNameW(&mut request)
            }
        };
        if accepted == 0 {
            // Zero also when the user cancelled, but then with no error.
            // SAFETY: a plain query about this thread's last window.
            let code = unsafe { CommDlgExtendedError() };
            if code != 0
                && let Ok(mut problem) = PROBLEM.lock()
            {
                *problem = Some(format!(
                    "Windows could not show the file window ({code:#x})"
                ));
            }
            return Vec::new();
        }
        chosen(&file)
    }
}

#[cfg(not(windows))]
mod native {
    use super::*;
    pub(super) fn owner() -> isize {
        0
    }
    pub(super) fn ask(_: isize, _: Kind, _: &str, _: Filter, _: &Path) -> Vec<PathBuf> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answers_hold_one_path_or_a_folder_and_names() {
        let answer = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        assert_eq!(
            chosen(&answer("C:\\집\\a.tecta\0\0")),
            [PathBuf::from("C:\\집\\a.tecta")]
        );
        assert_eq!(
            chosen(&answer("C:\\m\0a.glb\0b.obj\0\0")),
            [
                Path::new("C:\\m").join("a.glb"),
                Path::new("C:\\m").join("b.obj")
            ]
        );
        assert!(chosen(&answer("\0\0")).is_empty());
    }
}
