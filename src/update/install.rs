//! Putting a downloaded release in the place of this one.
//!
//! An installed TECTA is updated by the new installer. An unzipped one
//! exchanges its own files: Windows lets a running program be renamed, so
//! the old one steps aside and the new one takes its name. Only files of the
//! package are touched; projects, exports and captures are not.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use super::Fallible;
use super::fetch::{Package, Release, Transfer, Version, system};

/// Beside an unzipped TECTA: downloads, and the files of the version before.
const WORK: &str = ".tecta-update";
/// In a work folder whose update is in place, so that it can go.
const DONE: &str = "done";
/// In a work folder, held open by the TECTA it belongs to.
const LOCK: &str = "lock";
/// Beside the program in every release (`scripts/package.ps1`).
const MARK: &str = "BUILD-INFO.txt";
/// The installer starts the old TECTA with this after an update that failed.
pub(super) const FAILED: &str = "--update-failed";
/// What the installer renames a running program to, before its number.
const ASIDE: &str = "tecta.old-";

/// Where this TECTA is and how it got there.
#[derive(Clone, Debug)]
pub(super) struct Place {
    pub program: PathBuf,
    pub folder: PathBuf,
    pub package: Package,
}

/// How a copy of TECTA is updated. `None` for one that is not in the folder
/// of a release, where files of the same names may be the user's own.
pub(super) fn place(program: PathBuf) -> Option<Place> {
    let folder = program.parent()?.to_owned();
    let mark = std::fs::read_to_string(folder.join(MARK)).unwrap_or_default();
    if !mark.starts_with("TECTA ") {
        return None;
    }
    let package = if folder.join("installed.txt").is_file() {
        Package::Setup
    } else {
        Package::Zip
    };
    Some(Place {
        program,
        folder,
        package,
    })
}

/// A checked release, ready to take over.
#[derive(Debug)]
pub(super) struct Prepared {
    work: PathBuf,
    /// The installer, or the folder of the unpacked release.
    new: PathBuf,
    package: Package,
    /// Keeps other TECTA windows from tidying it away.
    _lock: std::fs::File,
}

impl Prepared {
    /// Whether it can still be installed, after a try that failed.
    pub fn whole(&self) -> bool {
        !self.work.join("old").exists()
            && match self.package {
                Package::Setup => self.new.is_file(),
                Package::Zip => self.new.join("tecta.exe").is_file(),
            }
    }

    /// Removes it unused.
    pub fn discard(self) {
        let Self { work, _lock, .. } = self;
        drop(_lock);
        let _ = std::fs::remove_dir_all(work);
    }
}

/// Makes a folder for an update in `root`, held until the file is dropped.
fn workshop(root: &Path, version: Version) -> std::io::Result<(PathBuf, std::fs::File)> {
    let id = std::process::id();
    let work = (1..)
        .map(|n| root.join(format!("{version}-{id}-{n}")))
        .find(|work| !work.exists())
        .unwrap_or_default();
    std::fs::create_dir_all(&work)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    let lock = options.open(work.join(LOCK))?;
    Ok((work, lock))
}

/// Fetches and unpacks `release` for `place`. `unpacking` is called when the
/// download is over.
pub(super) fn prepare(
    place: &Place,
    release: &Release,
    transfer: &Transfer,
    unpacking: impl FnOnce(),
) -> Fallible<Prepared> {
    let root = match place.package {
        // Same drive as the program, so that files move at once or not at all.
        Package::Zip => place.folder.join(WORK),
        Package::Setup => crate::connection::default_dir()
            .ok_or("LOCALAPPDATA is not set")?
            .join("updates"),
    };
    let (work, lock) = workshop(&root, release.version)
        .map_err(|e| format!("Cannot write in {}: {e}", root.display()))?;
    let result = (|| match place.package {
        Package::Setup => {
            transfer.fetch(release, &work, "setup.exe")?;
            Ok(work.join("setup.exe"))
        }
        Package::Zip => {
            transfer.fetch(release, &work, "package.zip")?;
            unpacking();
            unpack(&work, release)
        }
    })();
    match result {
        Ok(new) => Ok(Prepared {
            work,
            new,
            package: place.package,
            _lock: lock,
        }),
        Err(e) => {
            drop(lock);
            let _ = std::fs::remove_dir_all(&work);
            Err(e)
        }
    }
}

fn unpack(work: &Path, release: &Release) -> Fallible<PathBuf> {
    let output = system("tar.exe")?
        .args(["-xf", "package.zip"])
        .current_dir(work)
        .output()
        .map_err(|e| format!("Could not start tar: {e}"))?;
    let new = work.join(format!("tecta-{}-windows-x64", release.version));
    if !output.status.success() || !new.join("tecta.exe").is_file() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Could not unpack the update. {}", said.trim()));
    }
    let _ = std::fs::remove_file(work.join("package.zip"));
    Ok(new)
}

/// What to start once this TECTA has closed.
static NEXT: Mutex<Option<(PathBuf, Option<PathBuf>)>> = Mutex::new(None);

/// Puts the new version in place. If this fails, everything is as before;
/// if not, this TECTA is to close, and the new one opens `project`.
pub(super) fn install(place: &Place, prepared: &Prepared, project: Option<&Path>) -> Fallible<()> {
    let Prepared { work, new, .. } = prepared;
    if !prepared.whole() {
        return Err("The downloaded files are gone".into());
    }
    match prepared.package {
        Package::Setup => {
            // The installer itself starts TECTA again. What it did is written
            // beside the setting.
            let mut log = OsString::from("/LOG=");
            log.push(work.with_file_name("last-update.log"));
            Command::new(new)
                .args(setup_arguments(&place.folder, project))
                .arg(log)
                .spawn()
                .map_err(|e| format!("Could not start the installer: {e}"))?;
        }
        Package::Zip => {
            exchange(new, &place.folder, &place.program, &work.join("old"))?;
            let _ = std::fs::write(work.join(DONE), "");
            if let Ok(mut next) = NEXT.lock() {
                *next = Some((place.program.clone(), project.map(Path::to_owned)));
            }
        }
    }
    Ok(())
}

/// Known to `scripts/installer.iss`, and tried in `test-installer.ps1`.
fn setup_arguments(folder: &Path, project: Option<&Path>) -> Vec<OsString> {
    let with = |name: &str, path: &Path| {
        let mut argument = OsString::from(name);
        argument.push(path);
        argument
    };
    let mut arguments: Vec<OsString> = [
        "/SILENT",
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        // Other TECTA windows may hold unsaved work; they go on running.
        "/NOCLOSEAPPLICATIONS",
        // Half a change would mix two versions.
        "/NOCANCEL",
        "/TECTAUPDATE=1",
    ]
    .map(Into::into)
    .into();
    arguments.push(with("/DIR=", folder));
    if let Some(project) = project {
        arguments.push(with("/PROJECT=", project));
    }
    arguments
}

/// Starts the new version, after the app has run. An unzipped one only.
pub(crate) fn start_next() {
    let Some((program, project)) = NEXT.lock().ok().and_then(|mut next| next.take()) else {
        return;
    };
    let _ = Command::new(program).args(project).spawn();
}

/// Moves the files of `new` over those in `folder`, keeping these in `old`.
/// `tecta.exe` takes the name of `program` and goes last. All or nothing.
fn exchange(new: &Path, folder: &Path, program: &Path, old: &Path) -> Fallible<()> {
    let mut files = Vec::new();
    list(new, Path::new(""), &mut files).map_err(|e| e.to_string())?;
    files.sort_by_key(|file| file == Path::new("tecta.exe"));
    let mut moved: Vec<Move> = Vec::new();
    let mut result = Ok(());
    for file in &files {
        let to = if file == Path::new("tecta.exe") {
            program.to_owned()
        } else {
            folder.join(file)
        };
        if let Err(e) = replace(&new.join(file), &to, &old.join(file), &mut moved) {
            result = Err(format!("Could not replace {}: {e}", to.display()));
            break;
        }
    }
    let Err(error) = result else { return Ok(()) };
    let mut stuck = Vec::new();
    for Move { from, to, kept } in moved.into_iter().rev() {
        // The new file goes back, for another try, if it got here.
        if to.exists() {
            let _ = std::fs::rename(&to, from);
        }
        if let Some(kept) = kept
            && patiently(|| std::fs::rename(&kept, &to)).is_err()
        {
            stuck.push(to.display().to_string());
        }
    }
    if stuck.is_empty() {
        // Only empty folders are left in there.
        let _ = std::fs::remove_dir_all(old);
        return Err(format!("{error}. Nothing was changed."));
    }
    Err(format!(
        "{error}. These files could not be put back; they are in {}: {}",
        old.display(),
        stuck.join(", ")
    ))
}

/// Tries again for a second: virus scanners hold new files for a moment.
fn patiently(mut act: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut result = act();
    for _ in 0..10 {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        result = act();
    }
    result
}

/// A file on its way in, and where the one it replaces went.
struct Move {
    from: PathBuf,
    to: PathBuf,
    kept: Option<PathBuf>,
}

fn replace(from: &Path, to: &Path, kept: &Path, moved: &mut Vec<Move>) -> std::io::Result<()> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let was = to.exists();
    if was {
        if let Some(folder) = kept.parent() {
            std::fs::create_dir_all(folder)?;
        }
        patiently(|| std::fs::rename(to, kept))?;
    }
    moved.push(Move {
        from: from.to_owned(),
        to: to.to_owned(),
        kept: was.then(|| kept.to_owned()),
    });
    patiently(|| std::fs::rename(from, to))
}

fn list(root: &Path, folder: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(root.join(folder))? {
        let entry = entry?;
        let path = folder.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            list(root, &path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// Removes what earlier updates left. The version before may still be
/// closing, so this tries for a while.
pub(super) fn tidy(place: &Place) {
    for _ in 0..20 {
        if tidied(place) {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Whether nothing is left that could go.
fn tidied(place: &Place) -> bool {
    let mut clean = true;
    let mut roots = vec![place.folder.join(WORK)];
    if place.package == Package::Setup {
        roots.extend(crate::connection::default_dir().map(|dir| dir.join("updates")));
        let entries = std::fs::read_dir(&place.folder).into_iter().flatten();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with(ASIDE) && name.ends_with(".exe") {
                clean &= std::fs::remove_file(entry.path()).is_ok();
            }
        }
    }
    for root in roots {
        for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let work = entry.path();
            if !work.is_dir() {
                continue;
            }
            // A TECTA that still runs holds the lock of its own.
            let lock = work.join(LOCK);
            if lock.exists() && std::fs::remove_file(lock).is_err() {
                clean &= !work.join(DONE).exists();
                continue;
            }
            let old = work.join("old");
            if old.exists() {
                // Without the mark these could not be put back: the only copy.
                if !work.join(DONE).exists() {
                    continue;
                }
                // The mark goes last, or what is still in use would stay.
                if std::fs::remove_dir_all(old).is_err() {
                    clean = false;
                    continue;
                }
            }
            clean &= std::fs::remove_dir_all(&work).is_ok();
        }
        // Only if it is empty.
        let _ = std::fs::remove_dir(root);
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("tecta-업데이트 {name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn write(&self, file: &str, text: &str) {
            let file = self.0.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        fn read(&self, file: &str) -> Option<String> {
            std::fs::read_to_string(self.0.join(file)).ok()
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn app(name: &str) -> (Scratch, Place, PathBuf, PathBuf) {
        let s = Scratch::new(name);
        for (file, text) in [
            (MARK, "TECTA 0.0.1"),
            ("My TECTA.exe", "old program"),
            ("README.md", "old"),
            ("assets/library/door.glb", "old"),
            ("projects/house.tecta", "mine"),
            (".tecta-update/1/new/tecta.exe", "new program"),
            (".tecta-update/1/new/README.md", "new"),
            (".tecta-update/1/new/assets/library/door.glb", "new"),
            (".tecta-update/1/new/assets/library/new/lamp.glb", "new"),
        ] {
            s.write(file, text);
        }
        let place = place(s.0.join("My TECTA.exe")).unwrap();
        let work = s.0.join(".tecta-update/1");
        (s, place, work.join("new"), work.join("old"))
    }

    #[test]
    fn files_are_exchanged_and_the_users_stay() {
        let (s, place, new, old) = app("exchange");
        exchange(&new, &place.folder, &place.program, &old).unwrap();
        for (file, text) in [
            ("My TECTA.exe", "new program"),
            ("README.md", "new"),
            ("assets/library/door.glb", "new"),
            ("assets/library/new/lamp.glb", "new"),
            ("projects/house.tecta", "mine"),
            (".tecta-update/1/old/tecta.exe", "old program"),
        ] {
            assert_eq!(s.read(file).as_deref(), Some(text), "{file}");
        }
        assert_eq!(s.read("tecta.exe"), None);
        std::fs::write(s.0.join(".tecta-update/1").join(DONE), "").unwrap();
        assert!(tidied(&place));
        assert!(!s.0.join(WORK).exists());
        assert_eq!(s.read("My TECTA.exe").as_deref(), Some("new program"));
    }

    /// A file in use stops the update, and everything is put back.
    #[cfg(windows)]
    #[test]
    fn a_failed_exchange_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let (s, place, new, old) = app("failed");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&place.program)
            .unwrap();
        let error = exchange(&new, &place.folder, &place.program, &old).unwrap_err();
        assert!(error.contains("My TECTA.exe"), "{error}");
        drop(held);
        for (file, text) in [
            ("My TECTA.exe", "old program"),
            ("README.md", "old"),
            ("assets/library/door.glb", "old"),
            ("projects/house.tecta", "mine"),
        ] {
            assert_eq!(s.read(file).as_deref(), Some(text), "{file}");
        }
        assert_eq!(s.read("assets/library/new/lamp.glb"), None);
        // Once it is free, a second try has all it needs.
        exchange(&new, &place.folder, &place.program, &old).unwrap();
        assert_eq!(s.read("My TECTA.exe").as_deref(), Some("new program"));
        assert_eq!(
            s.read("assets/library/new/lamp.glb").as_deref(),
            Some("new")
        );
    }

    /// Also after a day: a download may wait as long as its TECTA runs.
    #[cfg(windows)]
    #[test]
    fn only_what_nobody_needs_is_tidied() {
        let (s, place, ..) = app("busy");
        let root = s.0.join(WORK);
        let (mine, lock) = workshop(&root, Version::current()).unwrap();
        // Files a failed exchange could not put back.
        s.write(".tecta-update/2/old/README.md", "the only copy");
        assert!(tidied(&place));
        assert!(mine.exists());
        assert!(!root.join("1").exists());
        assert!(root.join("2/old/README.md").exists());
        drop(lock);
        assert!(tidied(&place));
        assert!(!mine.exists());
    }

    #[test]
    fn a_download_that_lost_files_is_not_installed() {
        let (s, place, new, _) = app("lost");
        let (work, _lock) = workshop(&s.0.join(WORK), Version::current()).unwrap();
        let prepared = Prepared {
            work,
            new: new.clone(),
            package: Package::Zip,
            _lock,
        };
        assert!(prepared.whole());
        std::fs::remove_file(new.join("tecta.exe")).unwrap();
        assert!(install(&place, &prepared, None).is_err());
        assert_eq!(s.read("README.md").as_deref(), Some("old"));
    }

    #[test]
    fn each_copy_is_updated_its_own_way() {
        let s = Scratch::new("place");
        let program = s.0.join("tecta.exe");
        // Not a folder of a release: what is there may be the user's.
        s.write("README.md", "mine");
        assert!(place(program.clone()).is_none());
        s.write(MARK, "TECTA 0.0.2\r\nCommit: 1");
        assert_eq!(place(program.clone()).unwrap().package, Package::Zip);
        s.write("installed.txt", "");
        assert_eq!(place(program).unwrap().package, Package::Setup);
        let arguments = setup_arguments(Path::new(r"C:\My apps"), Some(Path::new("a b.tecta")));
        assert_eq!(arguments[6], r"/DIR=C:\My apps");
        assert_eq!(arguments[7], "/PROJECT=a b.tecta");
    }
}
