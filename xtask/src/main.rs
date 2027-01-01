//! `cargo dist` builds every release file and puts them into the `dist` folder.
//! Old files in there are replaced. Works on Windows and on Linux.

use flate2::{Compression, write::GzEncoder};
use std::path::{Path, PathBuf};
use std::process::Command;

type Res<T> = Result<T, String>;

const LINUX: &str = "x86_64-unknown-linux-gnu";
/// Oldest system library the Linux app still runs with. That is Ubuntu 20.04 and newer.
const OLDEST_GLIBC: &str = "2.31";

fn main() {
    if let Err(e) = run() {
        eprintln!("\n{e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let version = version(&read(&root.join("Cargo.toml"))?)?;
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or(root.join("target"), PathBuf::from);
    let dist = root.join("dist");
    clean(&dist)?;

    let mut skipped = vec![];
    match windows(&root, &target, &dist, &version) {
        Ok(None) => {}
        Ok(Some(why)) => skipped.push(why),
        // On Windows this is the main thing, so do not hide it.
        Err(e) if cfg!(windows) => return Err(e),
        Err(e) => skipped.push(e),
    }
    if let Err(e) = linux(&root, &target, &dist, &version) {
        skipped.push(e);
    }

    println!("\nDone. Files in {}:", dist.display());
    let mut files: Vec<_> = std::fs::read_dir(&dist).map_err(text)?.flatten().collect();
    files.sort_by_key(|f| f.file_name());
    for f in files {
        let mb = f.metadata().map_or(0.0, |m| m.len() as f64 / 1e6);
        println!("  {:<42} {mb:.1} MB", f.file_name().to_string_lossy());
    }
    for s in &skipped {
        println!("\nNot built: {s}");
    }
    Ok(())
}

fn text(e: std::io::Error) -> String {
    e.to_string()
}

fn read(p: &Path) -> Res<String> {
    std::fs::read_to_string(p).map_err(|e| format!("Can not read {}: {e}", p.display()))
}

/// The first `version = "1.2.3"` line is the one of the app.
fn version(cargo_toml: &str) -> Res<String> {
    cargo_toml
        .lines()
        .find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"'))
        .map(str::to_owned)
        .ok_or_else(|| "No version in Cargo.toml".into())
}

fn is_ours(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("throttle") || name == "sha256sums.txt"
}

/// Removes the files of the last run, but nothing else that may be in there.
fn clean(dist: &Path) -> Res<()> {
    std::fs::create_dir_all(dist).map_err(text)?;
    for f in std::fs::read_dir(dist).map_err(text)?.flatten() {
        if is_ours(&f.file_name().to_string_lossy()) {
            std::fs::remove_file(f.path()).map_err(|e| {
                format!(
                    "Can not replace {}: {e}\nClose Throttle and try again.",
                    f.path().display()
                )
            })?;
        }
    }
    Ok(())
}

fn call(what: &str, c: &mut Command) -> Res<()> {
    println!("\n== {what}");
    match c.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err(format!("{what} failed, see the messages further up.")),
        Err(e) => Err(format!("{what} could not start: {e}")),
    }
}

fn cargo(root: &Path) -> Command {
    let mut c = Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()));
    c.current_dir(root);
    c
}

/// The exe and its setup. Gives back a note if only the setup is missing.
fn windows(root: &Path, target: &Path, dist: &Path, version: &str) -> Res<Option<String>> {
    let mut c = cargo(root);
    c.args(["build", "--release", "--bin", "throttle"]);
    let folder = if cfg!(windows) {
        target.join("release")
    } else {
        c.args(["--target", "x86_64-pc-windows-gnu"]);
        target.join("x86_64-pc-windows-gnu/release")
    };
    call("Windows app", &mut c)?;
    let exe = folder.join("throttle.exe");
    std::fs::copy(&exe, dist.join(format!("Throttle-{version}.exe"))).map_err(text)?;

    let Some(nsis) = find_nsis() else {
        return Ok(Some(
            "Windows setup. It needs NSIS, install it once with: winget install NSIS.NSIS".into(),
        ));
    };
    let define = |name: &str, value: &Path| format!("-D{name}={}", value.display());
    let mut c = Command::new(nsis);
    c.current_dir(root.join("packaging/windows"))
        .arg("-V2")
        .arg(format!("-DVERSION={version}"))
        .arg(define("EXE", &exe))
        .arg(define("ICON", &root.join("assets").join("throttle.ico")))
        .arg(define("LICENSE", &root.join("LICENSE.md")))
        .arg(define("THIRD", &root.join("THIRD_PARTY.txt")))
        .arg(define("OUT", &dist.join(format!("Throttle-Setup-{version}.exe"))))
        .arg("throttle.nsi");
    call("Windows setup", &mut c).map(|_| None)
}

/// NSIS does not put itself on the search path, so look in its usual places too.
fn find_nsis() -> Option<PathBuf> {
    let usual = ["ProgramFiles(x86)", "ProgramFiles"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|p| PathBuf::from(p).join("NSIS").join("makensis.exe"))
        .find(|p| p.exists());
    let on_path =
        || Command::new("makensis").arg("-VERSION").output().is_ok().then(|| "makensis".into());
    usual.or_else(on_path)
}

fn linux(root: &Path, target: &Path, dist: &Path, version: &str) -> Res<()> {
    let has_tool = cargo(root).args(["zigbuild", "--help"]).output();
    if !has_tool.is_ok_and(|o| o.status.success()) {
        return Err("Linux files. They need two tools, install them once with:\n  \
             winget install zig.zig\n  cargo install --locked cargo-zigbuild"
            .into());
    }
    // Does nothing if it is there already.
    let _ = Command::new("rustup").args(["target", "add", LINUX]).status();
    let mut c = cargo(root);
    c.args(["zigbuild", "--release", "--bin", "throttle", "--target"]);
    c.arg(format!("{LINUX}.{OLDEST_GLIBC}"));
    call("Linux app", &mut c)?;
    let app = std::fs::read(target.join(LINUX).join("release/throttle")).map_err(text)?;

    let license = std::fs::read(root.join("LICENSE.md")).map_err(text)?;
    let third = std::fs::read(root.join("THIRD_PARTY.txt")).map_err(text)?;
    let plain = pack(&[
        Entry { path: "throttle", mode: 0o755, data: &app },
        Entry { path: "LICENSE.md", mode: 0o644, data: &license },
        Entry { path: "THIRD_PARTY.txt", mode: 0o644, data: &third },
    ])?;
    let file = dist.join(format!("Throttle-{version}-linux-x86_64.tar.gz"));
    std::fs::write(file, plain).map_err(text)?;

    let desktop = std::fs::read(root.join("packaging/linux/throttle.desktop")).map_err(text)?;
    let icon = std::fs::read(root.join("assets/throttle.png")).map_err(text)?;
    let size_kb = (app.len() + icon.len()).div_ceil(1024).to_string();
    let control = read(&root.join("packaging/linux/control"))?
        .replace("\r\n", "\n")
        .replace("{version}", version)
        .replace("{size}", &size_kb);
    let deb = deb(
        &pack(&[Entry { path: "./control", mode: 0o644, data: control.as_bytes() }])?,
        &pack(&[
            Entry { path: "./usr/bin/throttle", mode: 0o755, data: &app },
            Entry { path: "./usr/share/doc/throttle-gpu/copyright", mode: 0o644, data: &license },
            Entry {
                path: "./usr/share/doc/throttle-gpu/THIRD_PARTY.txt",
                mode: 0o644,
                data: &third,
            },
            Entry {
                path: "./usr/share/applications/throttle.desktop",
                mode: 0o644,
                data: &desktop,
            },
            Entry {
                path: "./usr/share/icons/hicolor/256x256/apps/throttle.png",
                mode: 0o644,
                data: &icon,
            },
        ])?,
    );
    std::fs::write(dist.join(format!("throttle-gpu_{version}_amd64.deb")), deb).map_err(text)?;
    println!("\n== Linux setup");
    Ok(())
}

struct Entry<'a> {
    path: &'a str,
    mode: u32,
    data: &'a [u8],
}

/// A .tar.gz made by hand, because Windows does not know which files are programs.
fn pack(files: &[Entry]) -> Res<Vec<u8>> {
    let mut tar = tar::Builder::new(GzEncoder::new(vec![], Compression::best()));
    let mut done: Vec<PathBuf> = vec![];
    let mut add = |path: &str, kind, mode, data: &[u8]| {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(kind);
        h.set_mode(mode);
        h.set_size(data.len() as u64);
        h.set_uid(0);
        h.set_gid(0);
        h.set_mtime(0);
        // Sets the name as it is. A leading "./" is normal in a .deb.
        h.as_gnu_mut().unwrap().name[..path.len()].copy_from_slice(path.as_bytes());
        h.set_cksum();
        tar.append(&h, data)
    };
    for f in files {
        // Folders come first, from the outside to the inside.
        let mut folders: Vec<&Path> = Path::new(f.path).ancestors().skip(1).collect();
        folders.reverse();
        for d in folders.into_iter().filter(|d| !d.as_os_str().is_empty()) {
            if d != Path::new(".") && !done.contains(&d.to_path_buf()) {
                done.push(d.into());
                // Windows would use backslashes here.
                let name = d.to_string_lossy().replace('\\', "/") + "/";
                add(&name, tar::EntryType::Directory, 0o755, &[]).map_err(text)?;
            }
        }
        add(f.path, tar::EntryType::Regular, f.mode, f.data).map_err(text)?;
    }
    tar.into_inner().and_then(GzEncoder::finish).map_err(text)
}

/// A .deb is an old style `ar` archive with exactly three files in it.
fn deb(control: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = b"!<arch>\n".to_vec();
    for (name, data) in
        [("debian-binary", b"2.0\n".as_slice()), ("control.tar.gz", control), ("data.tar.gz", data)]
    {
        let head = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 100644, data.len());
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(b'\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app_version() {
        let toml = "[package]\nname = \"a\"\nversion = \"1.2.3\"\n[x]\nversion = \"9\"\n";
        assert_eq!(version(toml).unwrap(), "1.2.3");
        assert!(version("[package]").is_err());
    }

    #[test]
    fn only_our_own_files_are_replaced() {
        assert!(is_ours("Throttle-1.0.0.exe") && is_ours("throttle-gpu_1.0.0_amd64.deb"));
        assert!(!is_ours("my notes.txt"));
    }

    #[test]
    fn a_deb_has_the_right_shape() {
        let d = deb(b"abc", b"de");
        assert!(d.starts_with(b"!<arch>\ndebian-binary   "));
        // Start, three heads of 60 bytes, and the odd part filled up to an even size.
        assert_eq!(d.len(), 8 + 3 * 60 + 4 + 4 + 2);
    }
}
