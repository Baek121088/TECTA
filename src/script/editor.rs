//! The editor's text, its file, and the draft that keeps unsaved text.
//!
//! Unsaved text is written to `%LOCALAPPDATA%\TECTA\script-drafts` as it is
//! typed and when TECTA closes, and comes back at the next start. Each
//! running TECTA holds a lock on its own draft, so two never share one.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::project::Fallible;

/// Largest script the editor opens.
const MAX_BYTES: u64 = 1024 * 1024;

/// What to do once the user has agreed to it.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    /// Drop unsaved text for an empty script.
    New,
    /// Drop unsaved text for the file.
    Open(PathBuf),
    /// Write over a file that is not the one being edited.
    Replace(PathBuf),
    /// Write over changes made to the file by something else.
    Overwrite(PathBuf),
}

#[derive(Default)]
pub struct Editor {
    pub text: String,
    /// The file the text belongs to.
    pub path: Option<PathBuf>,
    /// The text as that file holds it; empty for a new script.
    saved: String,
    /// The file uses CR LF line ends; the editor itself uses LF.
    crlf: bool,
    pub confirm: Option<Pending>,
    /// Changes when another text is loaded, so the text box starts afresh.
    pub generation: u64,
}

/// A typed path as the editor takes it.
pub fn script_path(text: &str) -> Fallible<PathBuf> {
    let text = text.trim().trim_matches('"');
    let mut path = PathBuf::from(text);
    if path.file_name().is_none() || text.ends_with(['/', '\\']) || path.is_dir() {
        return Err("Enter a script file name".into());
    }
    if path.extension().is_none() {
        path.set_extension("py");
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("py"))
    {
        return Err("Choose a .py file".into());
    }
    std::path::absolute(path).map_err(|e| e.to_string())
}

/// The file's text with LF line ends, and whether it had CR LF.
fn read(path: &Path) -> Fallible<(String, bool)> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    if std::fs::metadata(path).map_err(fail)?.len() > MAX_BYTES {
        return Err(format!("{} is larger than 1 MB", path.display()));
    }
    let text = String::from_utf8(std::fs::read(path).map_err(fail)?)
        .map_err(|_| format!("{} is not UTF-8 text", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Ok((text.replace("\r\n", "\n"), text.contains("\r\n")))
}

/// Replaces `path` in one move, so a failed write leaves the old file.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}.tmp", std::process::id()));
    let part = PathBuf::from(part);
    std::fs::write(&part, text)
        .and_then(|()| std::fs::rename(&part, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })
}

impl Editor {
    pub fn unsaved(&self) -> bool {
        self.text != self.saved
    }

    pub fn name(&self) -> String {
        self.path.as_deref().and_then(Path::file_name).map_or_else(
            || "untitled.py".into(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    fn load(&mut self, text: String, path: Option<PathBuf>, crlf: bool) {
        self.saved.clone_from(&text);
        self.text = text;
        self.path = path;
        self.crlf = crlf;
        self.confirm = None;
        self.generation += 1;
    }

    /// An empty script, after asking if that drops unsaved text.
    pub fn new_script(&mut self) {
        if self.unsaved() {
            self.confirm = Some(Pending::New);
        } else {
            self.load(String::new(), None, false);
        }
    }

    /// Opens `path`, after asking if that drops unsaved text.
    pub fn open(&mut self, path: PathBuf) -> Fallible<Option<String>> {
        if self.unsaved() {
            self.confirm = Some(Pending::Open(path));
            return Ok(None);
        }
        self.open_now(path).map(Some)
    }

    fn open_now(&mut self, path: PathBuf) -> Fallible<String> {
        let (text, crlf) = read(&path)?;
        let message = format!("Opened {}", path.display());
        self.load(text, Some(path), crlf);
        Ok(message)
    }

    /// Writes the text to `path`, after asking if that replaces something the
    /// editor has not seen: another file, or an outside change to this one.
    pub fn save(&mut self, path: PathBuf) -> Fallible<Option<String>> {
        if self.path.as_ref() != Some(&path) {
            if std::fs::symlink_metadata(&path).is_ok() {
                self.confirm = Some(Pending::Replace(path));
                return Ok(None);
            }
        } else if path.is_file() && read(&path).map_or(true, |(disk, _)| disk != self.saved) {
            self.confirm = Some(Pending::Overwrite(path));
            return Ok(None);
        }
        self.save_now(path).map(Some)
    }

    fn save_now(&mut self, path: PathBuf) -> Fallible<String> {
        let out = if self.crlf {
            self.text.replace('\n', "\r\n")
        } else {
            self.text.clone()
        };
        write(&path, &out).map_err(|e| format!("Cannot save {}: {e}", path.display()))?;
        self.saved.clone_from(&self.text);
        self.confirm = None;
        let message = format!("Saved {}", path.display());
        self.path = Some(path);
        Ok(message)
    }

    /// Does what was asked about.
    pub fn agree(&mut self) -> Fallible<String> {
        match self.confirm.take() {
            Some(Pending::New) => {
                self.load(String::new(), None, false);
                Ok("New script".into())
            }
            Some(Pending::Open(path)) => self.open_now(path),
            Some(Pending::Replace(path) | Pending::Overwrite(path)) => self.save_now(path),
            None => Ok(String::new()),
        }
    }
}

/// This instance's draft: a JSON file and the lock that claims it.
pub struct Draft {
    dir: PathBuf,
    name: String,
    lock: Option<File>,
    /// What the file holds, to write only changes.
    written: Option<String>,
}

fn claim(dir: &Path, name: &str) -> Option<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(dir.join(format!("{name}.lock")))
        .ok()
}

impl Draft {
    /// Takes over the newest draft no running TECTA holds, if there is one.
    pub fn open(dir: PathBuf) -> (Self, Option<Editor>) {
        let mut drafts: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                (path.extension()? == "json").then_some(())?;
                let time = entry.metadata().ok()?.modified().ok()?;
                Some((time, path.file_stem()?.to_str()?.to_owned()))
            })
            .collect();
        drafts.sort();
        for (_, name) in drafts.into_iter().rev() {
            let Some(lock) = claim(&dir, &name) else {
                continue;
            };
            let Some(editor) = load_draft(&dir.join(format!("{name}.json"))) else {
                continue;
            };
            let draft = Self {
                dir,
                name,
                lock: Some(lock),
                written: None,
            };
            return (draft, Some(editor));
        }
        // Two drafts opened within a millisecond still get their own names.
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let draft = Self {
            name: format!(
                "{now}-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ),
            dir,
            lock: None,
            written: None,
        };
        (draft, None)
    }

    fn file(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.name))
    }

    /// Keeps unsaved text; removes the draft of saved text.
    pub fn keep(&mut self, editor: &Editor) -> std::io::Result<()> {
        if !editor.unsaved() {
            self.written = None;
            return match std::fs::remove_file(self.file()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let draft = json!({
            "text": editor.text,
            "path": editor.path,
            "saved": editor.saved,
            "crlf": editor.crlf,
        })
        .to_string();
        if self.written.as_ref() == Some(&draft) {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir)?;
        if self.lock.is_none() {
            self.lock = claim(&self.dir, &self.name);
        }
        write(&self.file(), &draft)?;
        self.written = Some(draft);
        Ok(())
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        // A lock with no draft behind it is only litter.
        if self.lock.take().is_some() && !self.file().exists() {
            let _ = std::fs::remove_file(self.dir.join(format!("{}.lock", self.name)));
        }
    }
}

fn load_draft(path: &Path) -> Option<Editor> {
    let draft: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some(Editor {
        text: draft["text"].as_str()?.to_owned(),
        path: draft["path"].as_str().map(PathBuf::from),
        saved: draft["saved"].as_str().unwrap_or_default().to_owned(),
        crlf: draft["crlf"].as_bool().unwrap_or(false),
        confirm: None,
        generation: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tecta-editor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn script_paths_take_py_files_only() {
        assert!(
            script_path("a/build")
                .unwrap()
                .ends_with(Path::new("a/build.py"))
        );
        assert!(script_path("\"C:\\x\\A.PY\"").is_ok());
        for bad in ["", "a/", "scene.tecta", "notes.txt"] {
            assert!(script_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn saves_and_reopens_and_asks_before_losing_or_replacing() {
        let dir = folder("files");
        let (one, two) = (dir.join("one.py"), dir.join("two.py"));
        std::fs::write(&two, "\u{feff}print('two')\r\n").unwrap();
        let mut editor = Editor {
            text: "print('하나')\n".into(),
            ..Default::default()
        };
        assert!(editor.save(one.clone()).unwrap().is_some());
        assert!(!editor.unsaved());

        editor.text.push_str("x = 1\n");
        assert_eq!(editor.open(two.clone()), Ok(None));
        assert_eq!(editor.confirm, Some(Pending::Open(two.clone())));
        editor.confirm = None;
        editor.new_script();
        assert_eq!(editor.confirm, Some(Pending::New));
        editor.confirm = None;
        assert!(editor.text.ends_with("x = 1\n"));

        // Another file is not written over unasked.
        assert_eq!(editor.save(two.clone()), Ok(None));
        assert!(std::fs::read_to_string(&two).unwrap().contains("two"));
        // Nor is an outside change to this one.
        std::fs::write(&one, "outside\n").unwrap();
        assert_eq!(editor.save(one.clone()), Ok(None));
        assert_eq!(editor.confirm, Some(Pending::Overwrite(one.clone())));
        editor.agree().unwrap();
        assert_eq!(
            std::fs::read_to_string(&one).unwrap(),
            "print('하나')\nx = 1\n"
        );

        // CR LF and the BOM's file come back with its line ends.
        assert!(editor.open(two.clone()).unwrap().is_some());
        assert_eq!(editor.text, "print('two')\n");
        editor.text.push_str("y = 2\n");
        editor.save(two.clone()).unwrap();
        assert_eq!(
            std::fs::read_to_string(&two).unwrap(),
            "print('two')\r\ny = 2\r\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsaved_text_comes_back_and_two_editors_keep_their_own() {
        let dir = folder("drafts");
        let (mut first, none) = Draft::open(dir.clone());
        assert!(none.is_none());
        let editor = Editor {
            text: "first".into(),
            ..Default::default()
        };
        first.keep(&editor).unwrap();

        // While the first TECTA runs, a second does not take its draft.
        let (mut second, none) = Draft::open(dir.clone());
        assert!(none.is_none());
        std::thread::sleep(std::time::Duration::from_millis(5));
        second
            .keep(&Editor {
                text: "second".into(),
                ..Default::default()
            })
            .unwrap();
        drop(first);
        drop(second);

        let (held, newest) = Draft::open(dir.clone());
        let newest = newest.unwrap();
        assert_eq!(newest.text, "second");
        assert!(newest.unsaved());
        let (mut other, older) = Draft::open(dir.clone());
        assert_eq!(older.unwrap().text, "first");
        // Saved text leaves no draft.
        other.keep(&Editor::default()).unwrap();
        drop(other);
        drop(held);
        let (_, left) = Draft::open(dir.clone());
        assert_eq!(left.unwrap().text, "second");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
