//! What GitHub has: the releases, and their files brought here and checked.
//!
//! Windows' own `curl.exe` does the talking, over HTTPS only. A file is used
//! only if it has the size and SHA-256 GitHub lists for it.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::Fallible;

/// Where releases are listed and where their files must come from. A build
/// for trying out updates can name a server on this computer instead, as
/// `<list>|<files>`; that is decided when TECTA is built, never while it runs.
const SOURCE: &str = match option_env!("TECTA_UPDATE_SOURCE") {
    Some(source) => source,
    None => {
        "https://api.github.com/repos/Baek121088/TECTA/releases?per_page=30|https://github.com/Baek121088/TECTA/releases/download/"
    }
};
pub(super) const RELEASES: &str = "https://github.com/Baek121088/TECTA/releases";

/// This TECTA's own version.
pub(super) const CURRENT: &str = match option_env!("TECTA_UPDATE_AS") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// `0.0.2` in parts, which compare as versions do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Version([u32; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut next = || {
            let part = parts.next()?;
            let plain = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| part.parse().ok()).flatten()
        };
        let version = [next()?, next()?, next()?];
        parts.next().is_none().then_some(Self(version))
    }

    pub fn current() -> Self {
        Self::parse(CURRENT).unwrap_or(Self([0; 3]))
    }

    /// The release's page.
    pub fn page(self) -> String {
        format!("{RELEASES}/tag/v{self}")
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

/// Which of a release's files this copy of TECTA is updated with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Package {
    Setup,
    Zip,
}

impl Package {
    fn name(self, version: Version) -> String {
        match self {
            Self::Setup => format!("tecta-{version}-setup.exe"),
            Self::Zip => format!("tecta-{version}-windows-x64.zip"),
        }
    }
}

/// A newer release and the file to update with.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Release {
    pub version: Version,
    /// The lines under "What's new" in its notes.
    pub news: Vec<String>,
    pub size: u64,
    url: String,
    sha256: String,
}

/// The newest release after `current` that has the file this copy needs.
pub(super) fn newest(
    list: &Value,
    current: Version,
    package: Package,
    files: &str,
) -> Fallible<Option<Release>> {
    let releases = list.as_array().ok_or("GitHub sent an unexpected answer")?;
    Ok(releases
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| {
            let version = Version::parse(r["tag_name"].as_str()?.strip_prefix('v')?)?;
            if version <= current {
                return None;
            }
            let name = package.name(version);
            let file = r["assets"].as_array()?.iter().find(|a| a["name"] == name)?;
            let url = file["browser_download_url"].as_str()?;
            let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?;
            let good = url == format!("{files}v{version}/{name}")
                && sha256.len() == 64
                && sha256.bytes().all(|b| b.is_ascii_hexdigit());
            good.then(|| Release {
                version,
                news: news(r["body"].as_str().unwrap_or_default()),
                size: file["size"].as_u64().unwrap_or_default(),
                url: url.to_owned(),
                sha256: sha256.to_ascii_lowercase(),
            })
        })
        .filter(|r| r.size > 0)
        .max_by_key(|r| r.version))
}

/// The list right under the heading "What's new", without its marks.
fn news(notes: &str) -> Vec<String> {
    notes
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.eq_ignore_ascii_case("## What's new"))
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with("- "))
        .filter_map(|line| line.strip_prefix("- "))
        .map(|line| line.replace("**", "").chars().take(200).collect())
        .take(8)
        .collect()
}

/// Asks GitHub for a newer release.
pub(super) fn check(package: Package) -> Fallible<Option<Release>> {
    let (list, files) = SOURCE.split_once('|').ok_or("No update source")?;
    let output = curl()?
        .args(["--max-time", "60", "--max-filesize", "8000000"])
        .args(["--header", "Accept: application/vnd.github+json"])
        .args(["--header", "X-GitHub-Api-Version: 2022-11-28"])
        .arg(list)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not start curl: {e}"))?;
    if !output.status.success() {
        return Err(reason(&output.stderr));
    }
    let list = serde_json::from_slice(&output.stdout)
        .map_err(|_| "GitHub sent an unexpected answer".to_owned())?;
    newest(&list, Version::current(), package, files)
}

/// curl's own words, without its "curl: (6) ".
fn reason(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().last().unwrap_or_default();
    let line = line.split_once(") ").map_or(line, |(_, rest)| rest);
    format!("Could not reach GitHub. {line}").trim().to_owned()
}

/// A program of Windows itself, never one of that name from elsewhere.
pub(super) fn system(program: &str) -> Fallible<Command> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let path = Path::new(&root).join("System32").join(program);
    if !path.is_file() {
        return Err(format!("This Windows has no {program}"));
    }
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(command)
}

fn curl() -> Fallible<Command> {
    let mut command = system("curl.exe")?;
    let https = if SOURCE.starts_with("https://") {
        "=https"
    } else {
        "=http"
    };
    // `-q` first: the user's own curl settings stay out of this.
    command
        .args(["-q", "--silent", "--show-error", "--fail", "--location"])
        .args(["--proto", https, "--proto-redir", https])
        .args(["--connect-timeout", "20", "--user-agent"])
        .arg(format!("TECTA/{CURRENT}"));
    Ok(command)
}

/// A download that can be watched, and stopped from another thread.
#[derive(Clone, Default)]
pub(super) struct Transfer {
    done: Arc<AtomicU64>,
    /// The running curl; `None` before and after.
    child: Arc<Mutex<Option<Child>>>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
}

impl Transfer {
    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock()
            && let Some(child) = child.as_mut()
        {
            let _ = child.kill();
        }
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Brings the release's file to `folder`/`name` and checks it.
    pub fn fetch(&self, release: &Release, folder: &Path, name: &str) -> Fallible<()> {
        let file = folder.join(name);
        let child = curl()?
            .args([
                "--retry",
                "2",
                "--speed-limit",
                "1000",
                "--speed-time",
                "60",
            ])
            .args(["--max-filesize", &release.size.to_string()])
            .args(["--output", name, &release.url])
            // A plain name in this folder: any letters may be in its path.
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start curl: {e}"))?;
        if let Ok(mut slot) = self.child.lock() {
            *slot = Some(child);
        }
        let status = loop {
            // Asked for before there was anything to stop, too.
            if self.stopped() {
                self.stop();
            }
            let status = self
                .child
                .lock()
                .map_err(|e| e.to_string())?
                .as_mut()
                .and_then(|child| child.try_wait().transpose());
            if let Some(status) = status {
                break status.map_err(|e| e.to_string())?;
            }
            if let Ok(file) = std::fs::metadata(&file) {
                self.done.store(file.len(), Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let child = self.child.lock().ok().and_then(|mut slot| slot.take());
        if self.stopped() {
            return Err("Stopped".into());
        }
        if !status.success() {
            let mut said = Vec::new();
            if let Some(mut stderr) = child.and_then(|c| c.stderr) {
                let _ = stderr.read_to_end(&mut said);
            }
            return Err(reason(&said));
        }
        verify(&file, release.size, &release.sha256)
    }
}

/// Whether `file` is, to the byte, the one GitHub lists.
fn verify(file: &Path, size: u64, sha256: &str) -> Fallible<()> {
    let damaged = "The download is damaged and was not used. Try again.";
    let mut file = std::fs::File::open(file).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() != size {
        return Err(damaged.into());
    }
    let mut hash = Sha256::default();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hash.add(&buffer[..read]);
    }
    if hash.hex() == sha256 {
        Ok(())
    } else {
        Err(damaged.into())
    }
}

/// SHA-256 (FIPS 180-4).
struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    length: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            block: [0; 64],
            length: 0,
        }
    }
}

#[rustfmt::skip]
const ROUNDS: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Sha256 {
    fn add(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let at = (self.length % 64) as usize;
            let n = data.len().min(64 - at);
            self.block[at..at + n].copy_from_slice(&data[..n]);
            self.length += n as u64;
            data = &data[n..];
            if self.length.is_multiple_of(64) {
                self.compress();
            }
        }
    }

    fn compress(&mut self) {
        let mut w = [0u32; 64];
        for (to, from) in w.iter_mut().zip(self.block.as_chunks::<4>().0) {
            *to = u32::from_be_bytes(*from);
        }
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (k, w) in ROUNDS.iter().zip(w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(*k)
                .wrapping_add(w);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e) = (g, f, e, d.wrapping_add(t1));
            (d, c, b, a) = (c, b, a, t1.wrapping_add(t2));
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    fn hex(mut self) -> String {
        let bits = self.length * 8;
        self.add(&[0x80]);
        while self.length % 64 != 56 {
            self.add(&[0]);
        }
        self.add(&bits.to_be_bytes());
        self.state.iter().map(|v| format!("{v:08x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FILES: &str = "https://github.com/Baek121088/TECTA/releases/download/";

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn release(version: &str) -> Value {
        let file = |name: String| {
            json!({
                "name": name,
                "size": 5,
                "digest": format!("sha256:{}", "aB".repeat(32)),
                "browser_download_url": format!("{FILES}v{version}/{name}"),
            })
        };
        json!({
            "tag_name": format!("v{version}"),
            "draft": false,
            "prerelease": true,
            "body": "Hello\r\n\r\n## What's new\r\n- **Doors** open\r\n- Walls\r\n\r\n**Good to know**\r\n- no\r\n",
            "assets": [
                file(format!("tecta-{version}-setup.exe")),
                file(format!("tecta-{version}-windows-x64.zip")),
            ],
        })
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(v("0.0.10") > v("0.0.9"));
        assert!(v("0.1.0") > v("0.0.99"));
        assert_eq!(v("1.2.3").to_string(), "1.2.3");
        for bad in [
            "", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.-3", "1.2.+3", "1..3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version::parse(env!("CARGO_PKG_VERSION")).is_some());
    }

    #[test]
    fn the_newest_release_is_found() {
        let find = |list: &Value, package| newest(list, v("0.0.2"), package, FILES).unwrap();
        let list = json!([release("0.0.9"), release("0.0.10"), release("0.0.1")]);
        let found = find(&list, Package::Zip).unwrap();
        assert_eq!(found.version, v("0.0.10"));
        assert_eq!(found.news, ["Doors open", "Walls"]);
        assert_eq!(found.sha256, "ab".repeat(32));
        assert!(found.url.ends_with("/v0.0.10/tecta-0.0.10-windows-x64.zip"));
        let setup = find(&list, Package::Setup).unwrap();
        assert!(setup.url.ends_with("/v0.0.10/tecta-0.0.10-setup.exe"));
        // Not itself, nor an older one.
        assert_eq!(find(&json!([release("0.0.2")]), Package::Zip), None);
        assert!(
            newest(
                &json!({"message": "limit"}),
                v("0.0.2"),
                Package::Zip,
                FILES
            )
            .is_err()
        );
    }

    #[test]
    fn unfit_releases_are_passed_over() {
        let spoil = |change: &dyn Fn(&mut Value)| {
            let mut bad = release("0.0.9");
            change(&mut bad);
            let list = json!([bad, release("0.0.3")]);
            let found = newest(&list, v("0.0.2"), Package::Zip, FILES).unwrap();
            found.unwrap().version
        };
        assert_eq!(spoil(&|_| {}), v("0.0.9"));
        assert_eq!(spoil(&|r| r["draft"] = json!(true)), v("0.0.3"));
        assert_eq!(spoil(&|r| r["assets"] = json!([])), v("0.0.3"));
        assert_eq!(spoil(&|r| r["tag_name"] = json!("nightly")), v("0.0.3"));
        for (key, value) in [
            ("digest", json!(null)),
            ("digest", json!("sha256:12")),
            ("size", json!(0)),
            ("browser_download_url", json!("https://example.com/a.zip")),
        ] {
            assert_eq!(
                spoil(&|r| r["assets"][1][key] = value.clone()),
                v("0.0.3"),
                "{key}"
            );
        }
    }

    #[test]
    fn hashes_match_the_standard() {
        let hash = |data: &[u8], step: usize| {
            let mut hash = Sha256::default();
            data.chunks(step).for_each(|c| hash.add(c));
            hash.hex()
        };
        assert_eq!(
            hash(b"", 1),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hash(b"abc", 2),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let million = vec![b'a'; 1_000_000];
        for step in [1, 63, 64, 65, 1 << 20] {
            assert_eq!(
                hash(&million, step),
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
            );
        }
    }

    #[test]
    fn only_the_listed_file_is_accepted() {
        let file = std::env::temp_dir().join(format!("tecta-verify-{}", std::process::id()));
        std::fs::write(&file, b"abc").unwrap();
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(&file, 3, good).is_ok());
        assert!(verify(&file, 4, good).is_err());
        assert!(verify(&file, 3, &good.replace('b', "c")).is_err());
        std::fs::remove_file(file).unwrap();
    }
}
