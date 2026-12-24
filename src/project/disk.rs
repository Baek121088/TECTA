//! The primary file, last known good backup and crash recovery copy have
//! independent lifetimes. Replacement always happens on the same volume.
use super::{Fallible, codec::Data, document::Document};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAGIC: &[u8; 8] = b"TECTA\r\n\x1a";
const VERSION: u32 = 1;

// FNV-1a detects torn writes and accidental damage. Not an authenticity check.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, &byte| {
        (h ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    })
}

pub(super) fn encode(doc: &Document) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    VERSION.put(&mut out);
    doc.put(&mut out);
    checksum(&out).put(&mut out);
    out
}

pub(super) fn decode(bytes: &[u8]) -> Fallible<Document> {
    let mut input = bytes.strip_prefix(MAGIC).ok_or("Not a TECTA project")?;
    let version = u32::get(&mut input)?;
    if version != VERSION {
        return Err(format!(
            "Unsupported project version {version}. This build reads version {VERSION}."
        ));
    }
    let (body, mut check) = input
        .split_at_checked(input.len().saturating_sub(8))
        .ok_or("Missing checksum")?;
    if u64::get(&mut check)? != checksum(&bytes[..bytes.len() - 8]) {
        return Err("Damaged or incomplete project. Try the backup or autosave.".into());
    }
    let mut body = body;
    let doc = Document::get(&mut body)?;
    if !body.is_empty() {
        return Err("Unexpected trailing project data".into());
    }
    doc.validate()?;
    Ok(doc)
}

/// Last eight bytes of a freshly encoded or successfully decoded file.
pub(super) fn fingerprint(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.last_chunk().copied().expect("validated checksum"))
}

pub(super) fn read(path: &Path) -> Fallible<(Document, u64)> {
    let bytes = fs::read(path).map_err(|e| format!("{} · {e}", path.display()))?;
    Ok((decode(&bytes)?, fingerprint(&bytes)))
}

pub(super) fn sidecar(path: &Path, kind: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(kind);
    PathBuf::from(name)
}

fn atomic(path: &Path, bytes: &[u8], overwrite: bool) -> std::io::Result<()> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let temp = sidecar(
        path,
        &format!(
            "{}.{}.tmp",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ),
    );
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if overwrite {
            fs::rename(&temp, path)
        } else {
            crate::file_output::move_new(&temp, path)
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub(super) fn save(path: &Path, bytes: &[u8], manual: bool) -> Fallible<()> {
    if manual && let Some(old) = previous_project(path)? {
        atomic(&sidecar(path, "bak"), &old, true).map_err(|e| format!("Backup failed · {e}"))?;
    }
    atomic(path, bytes, true).map_err(|e| format!("{} · {e}", path.display()))
}

fn previous_project(path: &Path) -> Fallible<Option<Vec<u8>>> {
    let old = match fs::read(path) {
        Ok(old) => old,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    // A recovered scene can replace a corrupted primary without destroying
    // the last intact backup. Never overwrite an unrelated file format.
    if !old.starts_with(MAGIC) {
        return Err("Target is not a TECTA project. Choose a different path.".into());
    }
    if old.get(8..12) != Some(VERSION.to_le_bytes().as_slice()) {
        return Err("Cannot replace an incompatible project version".into());
    }
    Ok(decode(&old).is_ok().then_some(old))
}

pub(super) fn save_from_command(path: &Path, bytes: &[u8], overwrite: bool) -> Fallible<()> {
    use crate::file_output::{PublishError, StagedOutput};

    let failed = |err| format!("{} · {err}", path.display());
    if !overwrite {
        return atomic(path, bytes, false).map_err(failed);
    }
    let previous = previous_project(path)?;
    let stage = StagedOutput::new(path.to_owned()).map_err(failed)?;
    atomic(stage.path(), bytes, false).map_err(failed)?;
    if let Some(old) = previous {
        atomic(&sidecar(stage.path(), "bak"), &old, false).map_err(failed)?;
    }
    stage.publish(true).map_err(|error| match error {
        PublishError::Collision(path) => format!("Output already exists at {}", path.display()),
        PublishError::Io(error) => failed(error),
    })
}

pub(super) fn pending(path: &Path) -> bool {
    let modified = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    modified(&sidecar(path, "autosave"))
        .is_some_and(|saved| modified(path).is_none_or(|manual| saved > manual))
}

/// How long ago `path` was written, in words.
pub(super) fn age(path: &Path) -> Option<String> {
    let written = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let minutes = written.elapsed().unwrap_or_default().as_secs() / 60;
    let (n, unit) = match minutes {
        0 => return Some("just now".into()),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    Some(format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" }))
}

/// The kind of sidecar an autosave the user did not want becomes.
pub(super) const ASIDE: &str = "autosave-old";

/// Moves the autosave of `path` out of the way without deleting anything.
pub(super) fn set_aside(path: &Path) -> Fallible<()> {
    let to = std::iter::once(sidecar(path, ASIDE))
        .chain((2..).map(|n| sidecar(path, &format!("{ASIDE}-{n}"))))
        .find(|p| !p.exists())
        .ok_or("No free name")?;
    fs::rename(sidecar(path, "autosave"), to).map_err(|e| e.to_string())
}

fn recent() -> PathBuf {
    // Tests never touch the user's recent-project record.
    #[cfg(test)]
    return std::env::temp_dir().join(format!("tecta-test-{}-recent", std::process::id()));
    #[allow(unreachable_code)]
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("TECTA")
        .join("last-project.txt")
}
pub(super) fn remember(path: &Path) -> Fallible<()> {
    let mut list = vec![path.to_owned()];
    list.extend(recents().into_iter().filter(|p| p != path));
    list.truncate(RECENTS);
    let list: Vec<_> = list.iter().map(|p| p.to_string_lossy()).collect();
    atomic(&recent_list(), list.join("\n").as_bytes(), true)
        .and_then(|()| atomic(&recent(), path.to_string_lossy().as_bytes(), true))
        .map_err(|e| e.to_string())
}
/// How many projects the menu lists.
const RECENTS: usize = 8;
fn recent_list() -> PathBuf {
    recent().with_extension("list.txt")
}
/// The projects used last that still exist, newest first.
pub(super) fn recents() -> Vec<PathBuf> {
    fs::read_to_string(recent_list())
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect()
}
pub(super) fn last() -> Option<PathBuf> {
    fs::read_to_string(recent())
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file() || pending(p) || sidecar(p, "bak").is_file())
}
