//! Stage an export beside its destination so sidecar names stay relative.
//! Publish only after checking every generated output, with the primary last.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The computer a network or device path leads to, or `None` for a local
/// path. Looking at such a path signs in to that computer, so paths found
/// inside a file are checked with this first.
pub(crate) fn server(path: &Path) -> Option<String> {
    let text = path.to_string_lossy().replace('/', r"\");
    // Another spelling of device paths, which Windows passes on as it is.
    if text.starts_with(r"\??\") {
        return Some("?".into());
    }
    let mut parts = text.strip_prefix(r"\\")?.split('\\');
    let first = parts.next().unwrap_or_default();
    let name = if first == "?" || first == "." {
        let kind = parts.next().unwrap_or_default();
        if first == "?" && kind.len() == 2 && kind.ends_with(':') {
            return None;
        }
        if first == "?" && kind.eq_ignore_ascii_case("UNC") {
            parts.next().unwrap_or_default()
        } else {
            "?"
        }
    } else {
        first
    };
    Some(name.to_lowercase())
}

#[cfg(windows)]
pub(crate) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    }

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let absolute = fs::canonicalize(parent)?.join(name);
        Ok(absolute.as_os_str().encode_wide().chain([0]).collect())
    }

    let from = wide(from)?;
    let to = wide(to)?;
    // SAFETY: Both paths are NUL-terminated UTF-16 and live through the call.
    // MoveFileW fails if the destination already exists.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
pub(crate) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    if let Err(error) = fs::remove_file(from) {
        let _ = fs::remove_file(to);
        return Err(error);
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) enum PublishError {
    Collision(PathBuf),
    Io(io::Error),
}

impl From<io::Error> for PublishError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub(crate) struct StagedOutput {
    root: PathBuf,
    primary: PathBuf,
    target: PathBuf,
    keep_for_recovery: bool,
}

impl StagedOutput {
    pub(crate) fn new(target: PathBuf) -> io::Result<Self> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(parent)?;
        let root = loop {
            let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
            let root = parent.join(format!(".tecta-output-{}-{serial}", std::process::id()));
            match fs::create_dir(&root) {
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                result => {
                    result?;
                    break root;
                }
            }
        };
        let stage = Self {
            primary: root.join("files").join(name),
            root,
            target,
            keep_for_recovery: false,
        };
        fs::create_dir(stage.files())?;
        Ok(stage)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.primary
    }

    fn files(&self) -> PathBuf {
        self.root.join("files")
    }

    pub(crate) fn publish(mut self, overwrite: bool) -> Result<(), PublishError> {
        let files = self.files();
        let parent = self
            .target
            .parent()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mut outputs = Vec::new();
        let mut directories = Vec::new();
        for entry in fs::read_dir(files)? {
            let entry = entry?;
            let target = parent.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                match metadata(&target)? {
                    None => directories.push(target.clone()),
                    Some(meta) if meta.file_type().is_dir() => {}
                    Some(_) if !overwrite => return Err(PublishError::Collision(target)),
                    Some(_) => {
                        return Err(io::Error::other(format!(
                            "{} is not an output directory",
                            target.display()
                        ))
                        .into());
                    }
                }
                for texture in fs::read_dir(entry.path())? {
                    let texture = texture?;
                    outputs.push((texture.path(), target.join(texture.file_name())));
                }
            } else {
                outputs.push((entry.path(), target));
            }
        }
        outputs.sort_by(|(a, _), (b, _)| {
            (a == &self.primary)
                .cmp(&(b == &self.primary))
                .then_with(|| a.cmp(b))
        });
        if !outputs
            .last()
            .is_some_and(|(source, _)| source == &self.primary)
        {
            return Err(io::Error::other("The primary output was not written").into());
        }

        let mut writes = Vec::with_capacity(outputs.len());
        for (source, target) in outputs {
            let backup = match metadata(&target)? {
                None => None,
                Some(_) if !overwrite => return Err(PublishError::Collision(target)),
                Some(meta) if meta.file_type().is_file() => {
                    Some(self.root.join(format!("backup-{}", writes.len())))
                }
                Some(_) => {
                    return Err(io::Error::other(format!(
                        "{} is not a regular output file",
                        target.display()
                    ))
                    .into());
                }
            };
            writes.push((source, target, backup));
        }

        let mut created_dirs = Vec::new();
        let mut installed = Vec::new();
        let mut backed_up = Vec::new();
        let result: io::Result<()> = (|| {
            for dir in &directories {
                fs::create_dir(dir)?;
                created_dirs.push(dir);
            }
            for (source, target, backup) in &writes {
                if let Some(backup) = backup {
                    move_new(target, backup)?;
                    backed_up.push((target, backup));
                }
                move_new(source, target)?;
                installed.push(target);
            }
            Ok(())
        })();
        if let Err(error) = result {
            let mut recovery_errors = Vec::new();
            for path in installed.into_iter().rev() {
                if let Err(err) = fs::remove_file(path) {
                    recovery_errors.push(format!("{}: {err}", path.display()));
                }
            }
            for (target, backup) in backed_up.into_iter().rev() {
                if let Err(err) = move_new(backup, target) {
                    recovery_errors.push(format!("{}: {err}", target.display()));
                }
            }
            for dir in created_dirs.into_iter().rev() {
                if let Err(err) = fs::remove_dir(dir) {
                    recovery_errors.push(format!("{}: {err}", dir.display()));
                }
            }
            if !recovery_errors.is_empty() {
                self.keep_for_recovery = true;
                return Err(io::Error::other(format!(
                    "{error}. Could not restore {}. Recovery files are in {}",
                    recovery_errors.join(", "),
                    self.root.display(),
                ))
                .into());
            }
            return Err(error.into());
        }
        Ok(())
    }
}

impl Drop for StagedOutput {
    fn drop(&mut self) {
        if !self.keep_for_recovery {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn network_paths_name_their_server() {
        for (path, name) in [
            (r"C:\a\b.glb", None),
            (r"\\?\C:\a\b.glb", None),
            (r"a\b.glb", None),
            (r"\a\b.glb", None),
            (r"\\Nas\models\b.glb", Some("nas")),
            ("//nas/models/b.glb", Some("nas")),
            (r"/\nas\models\b.glb", Some("nas")),
            (r"\\?\UNC\nas\models\b.glb", Some("nas")),
            (r"\\.\UNC\nas\models\b.glb", Some("?")),
            (r"\\?\GLOBALROOT\Device\Mup\nas\b.glb", Some("?")),
            (r"\??\UNC\nas\models\b.glb", Some("?")),
        ] {
            assert_eq!(server(Path::new(path)).as_deref(), name, "{path}");
        }
    }

    #[test]
    fn a_late_publication_failure_restores_original_sidecar() {
        let dir = std::env::temp_dir().join(format!("tecta-publish-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("scene.gltf");
        let sidecar = dir.join("scene.bin");
        fs::write(&path, b"original primary").unwrap();
        fs::write(&sidecar, b"original sidecar").unwrap();
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let stage = StagedOutput::new(path.clone()).unwrap();
        fs::write(stage.path(), b"new primary").unwrap();
        fs::write(stage.path().with_extension("bin"), b"new sidecar").unwrap();
        assert!(matches!(stage.publish(true), Err(PublishError::Io(_))));
        drop(locked);
        assert_eq!(fs::read(&path).unwrap(), b"original primary");
        assert_eq!(fs::read(&sidecar).unwrap(), b"original sidecar");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
