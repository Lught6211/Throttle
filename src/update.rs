//! New versions from GitHub. Asks GitHub for the list of releases and sends nothing about you.
//! Only installs a file if its fingerprint is the one GitHub shows for it.

use crate::os::{launch, net, remove};
use crate::shared::StartError;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// Where the releases are. The button opens this page.
pub const PAGE: &str = "https://github.com/DaniDoneOne/Throttle/releases";
const LIST: &str = "https://api.github.com/repos/DaniDoneOne/Throttle/releases?per_page=20";
/// Files may only come from here.
const FILES: &str = "https://github.com/DaniDoneOne/Throttle/releases/download/";
/// The setup has about 2 MB and the exe 6. Much more than that is not ours.
const BIGGEST: usize = 60 << 20;
/// Started with this after an update. The old window may need a moment to go away.
pub const RESTARTED: &str = "--restarted";

type Version = (u32, u32, u32);

/// "v2.3.0" and "2.3" are both fine.
fn version(s: &str) -> Option<Version> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let mut parts = s.split('.').map(|p| p.parse::<u32>().ok());
    let all = (parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0))?);
    parts.next().is_none().then_some(all)
}

pub fn here() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(Debug, Clone, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    /// "sha256:" and then the fingerprint. Very old files have none.
    digest: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Entry {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct New {
    pub version: String,
    /// What the release page says about it.
    pub notes: String,
    pub setup: Option<File>,
    /// The single exe without a setup.
    pub single: Option<File>,
}

/// The newest release above `now`. None if there is nothing new.
fn newest(list: &str, now: &str, files: &str) -> Result<Option<New>, String> {
    let all: Vec<Entry> =
        serde_json::from_str(list).map_err(|_| "GitHub sent something we can not read")?;
    let now = version(now).ok_or("our own version is broken")?;
    // Test versions count as well, because you may mark all of yours like that.
    let best = all
        .into_iter()
        .filter(|e| !e.draft)
        .filter_map(|e| Some((version(&e.tag_name)?, e)))
        .filter(|(v, _)| *v > now)
        .max_by_key(|(v, _)| *v);
    let Some(((a, b, c), e)) = best else { return Ok(None) };
    let version = format!("{a}.{b}.{c}");
    let file = |name: String| {
        let f = e.assets.iter().find(|x| x.name.eq_ignore_ascii_case(&name))?;
        let sha256 = f.digest.as_ref()?.strip_prefix("sha256:")?.to_lowercase();
        let ok = f.browser_download_url.starts_with(files)
            && sha256.len() == 64
            && (1..=BIGGEST as u64).contains(&f.size);
        ok.then(|| File {
            name: f.name.clone(),
            url: f.browser_download_url.clone(),
            size: f.size,
            sha256,
        })
    };
    let (setup, single) =
        (file(format!("Throttle-Setup-{version}.exe")), file(format!("Throttle-{version}.exe")));
    Ok(Some(New { notes: e.body.unwrap_or_default().trim().into(), version, setup, single }))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum State {
    #[default]
    Nothing,
    Looking,
    /// You have the newest one.
    Newest,
    New(New),
    /// Percent of the download.
    Loading(New, u32),
    /// Windows asks for permission or the setup starts.
    Starting(New),
    /// Close the window now, the rest happens by itself. True means we start again ourselves.
    Leave {
        version: String,
        restart: bool,
    },
    /// The new version is still there, only this try did not work.
    Failed(New, String),
    /// We could not even look.
    Offline(String),
}

impl State {
    pub fn new_one(&self) -> Option<&New> {
        match self {
            State::New(n) | State::Loading(n, _) | State::Starting(n) | State::Failed(n, _) => {
                Some(n)
            }
            _ => None,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, State::Looking | State::Loading(..) | State::Starting(_))
    }
}

/// Works on its own thread, so the window never waits for the internet.
#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The download goes here.
    dir: PathBuf,
}

impl Updater {
    pub fn new(dir: PathBuf, wake: impl Fn() + Send + Sync + 'static) -> Self {
        // Left from last time.
        let _ = std::fs::remove_dir_all(dir.join("update"));
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::fs::remove_file(old_name(&exe));
        }
        Self { state: Default::default(), wake: Arc::new(wake), dir: dir.join("update") }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> State {
        self.lock().clone()
    }

    fn set(&self, s: State) {
        *self.lock() = s;
        (self.wake)();
    }

    pub fn look(&self) {
        if self.state().is_busy() {
            return;
        }
        self.set(State::Looking);
        let me = self.clone();
        std::thread::spawn(move || {
            me.set(match ask() {
                Ok(Some(new)) => State::New(new),
                Ok(None) => State::Newest,
                Err(e) => State::Offline(e),
            });
        });
    }

    /// Downloads the new version and puts it in the place of this one.
    pub fn install(&self, exe: PathBuf) {
        let Some(new) = self.state().new_one().cloned().filter(|_| !self.state().is_busy()) else {
            return;
        };
        self.set(State::Loading(new.clone(), 0));
        let me = self.clone();
        std::thread::spawn(move || {
            let version = new.version.clone();
            me.set(match me.run(&new, &exe) {
                Ok(restart) => State::Leave { version, restart },
                Err(e) => State::Failed(new, e),
            });
        });
    }

    fn run(&self, new: &New, exe: &Path) -> Result<bool, String> {
        // Right after a release GitHub may not list its files yet, so our list can be too old.
        let fresh = ask()?;
        let new = fresh.as_ref().unwrap_or(new);
        let installed = remove::is_installed(exe);
        let file = if installed { &new.setup } else { &new.single };
        let file = file.as_ref().ok_or(
            "GitHub does not list the files of this version yet. Wait a minute and try again",
        )?;
        let bytes = net::get(&file.url, BIGGEST, |done| {
            let percent = (done as u64 * 100 / file.size).min(100) as u32;
            let was = match &*self.lock() {
                State::Loading(_, p) => *p,
                _ => 0,
            };
            if percent != was {
                self.set(State::Loading(new.clone(), percent));
            }
        })?;
        if bytes.len() as u64 != file.size || net::sha256(&bytes)? != file.sha256 {
            return Err("The file did not arrive in one piece, so it was thrown away".into());
        }
        self.set(State::Starting(new.clone()));
        match installed {
            true => self.start_setup(file, &bytes).map(|_| false),
            false => swap(exe, &bytes).map(|_| true),
        }
    }

    fn start_setup(&self, file: &File, bytes: &[u8]) -> Result<(), String> {
        let text = |e: std::io::Error| format!("Could not save the setup: {e}");
        std::fs::create_dir_all(&self.dir).map_err(text)?;
        let path = self.dir.join(&file.name);
        std::fs::write(&path, bytes).map_err(text)?;
        // Nobody can change the file while we hold it, not even between the check and the start.
        let held = net::hold(&path).map_err(text)?;
        if net::sha256(&held.1)? != file.sha256 {
            return Err("Somebody changed the setup file, so it was not started".into());
        }
        // `/S` asks nothing, `/START` opens the new version at the end.
        match launch::start(&path, &["/S".into(), "/START".into()], true) {
            Ok(_) => Ok(()),
            Err(StartError::Declined) => Err("There was no permission, so nothing changed".into()),
            Err(StartError::Other(e)) => Err(e),
        }
    }
}

fn old_name(exe: &Path) -> PathBuf {
    exe.with_extension("old")
}

/// A running exe can not be replaced, but it can get a new name.
fn swap(exe: &Path, bytes: &[u8]) -> Result<(), String> {
    let (new, old) = (exe.with_extension("new"), old_name(exe));
    let text = |e: std::io::Error| format!("Could not replace the file: {e}");
    std::fs::write(&new, bytes).map_err(text)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        text(e)
    })?;
    std::fs::rename(&new, exe).map_err(|e| {
        // Better the old one than none.
        let _ = std::fs::rename(&old, exe);
        text(e)
    })
}

/// Can Throttle put a new version in place by itself here?
pub fn supported() -> bool {
    cfg!(windows)
}

/// Gets the list of releases and finds the newest one.
fn ask() -> Result<Option<New>, String> {
    let (list, files) = places();
    let bytes = net::get(&list, 4 << 20, |_| {})?;
    newest(&String::from_utf8_lossy(&bytes), here(), &files)
}

/// The list of releases, and where files may come from.
/// Test builds can use a server on this PC instead.
fn places() -> (String, String) {
    #[cfg(debug_assertions)]
    if let Ok(server) = std::env::var("THROTTLE_TEST_SERVER") {
        return (format!("{server}/releases.json"), format!("{server}/"));
    }
    (LIST.into(), FILES.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, more: &str) -> String {
        let v = tag.trim_start_matches('v');
        let digest = "A".repeat(64);
        let file = |name: String| {
            format!(
                r#"{{"name":"{name}","size":100,"digest":"sha256:{digest}","browser_download_url":"{FILES}{tag}/{name}"}}"#
            )
        };
        format!(
            r#"{{"tag_name":"{tag}","body":" News ","assets":[{},{}]{more}}}"#,
            file(format!("Throttle-{v}.exe")),
            file(format!("Throttle-Setup-{v}.exe"))
        )
    }

    fn look(list: &[String], now: &str) -> Option<New> {
        newest(&format!("[{}]", list.join(",")), now, FILES).unwrap()
    }

    #[test]
    fn versions_are_numbers_and_not_texts() {
        assert_eq!(version("v2.10.0"), Some((2, 10, 0)));
        assert!(version("2.10.0") > version("2.9.9"));
        assert_eq!(version(" 2.3 "), Some((2, 3, 0)));
        for bad in ["", "v", "latest", "2", "2.3.0.1", "2.x.0", "2.3.0-beta"] {
            assert_eq!(version(bad), None, "{bad}");
        }
        assert!(version(here()).is_some());
    }

    #[test]
    fn the_newest_release_wins() {
        let list = [
            release("v2.4.0", r#","prerelease":true"#),
            release("v2.10.0", ""),
            release("v9.0.0", r#","draft":true"#),
            release("nightly", ""),
        ];
        let new = look(&list, "2.3.0").unwrap();
        assert_eq!((new.version.as_str(), new.notes.as_str()), ("2.10.0", "News"));
        assert_eq!(new.setup.unwrap().name, "Throttle-Setup-2.10.0.exe");
        assert_eq!(new.single.unwrap().sha256, "a".repeat(64));
        assert_eq!(look(&list, "2.10.0"), None, "never the same one again");
        assert_eq!(look(&list, "3.0.0"), None, "never back to an older one");
        assert_eq!(look(&[], "2.3.0"), None);
        assert!(newest("<html>", "2.3.0", FILES).is_err());
    }

    #[test]
    fn strange_files_are_never_used() {
        let good = release("v2.4.0", "");
        let bad = [
            good.replace(FILES, "https://example.com/"),
            good.replace(FILES, "http://github.com/DaniDoneOne/Throttle/releases/download/"),
            good.replace("sha256:", "md5:"),
            good.replace(r#""size":100"#, r#""size":99999999999"#),
            good.replace(&"A".repeat(64), "short"),
        ];
        for list in bad {
            let new =
                look(std::slice::from_ref(&list), "2.3.0").expect("you can still open the page");
            assert!(new.setup.is_none() && new.single.is_none(), "{list}");
        }
    }

    #[test]
    fn the_exe_changes_places() {
        let dir = std::env::temp_dir().join(format!("throttle_swap_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Throttle-2.3.0.exe");
        std::fs::write(&exe, "old").unwrap();
        swap(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(old_name(&exe)).unwrap(), b"old");
        swap(&exe, b"newer").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"newer", "also with an old file in the way");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fingerprints_are_right() {
        let known = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(net::sha256(b"abc").unwrap(), known);
    }
}
