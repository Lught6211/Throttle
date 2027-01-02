//! Gets a file from the internet with curl, which is on almost every Linux. Used for updates, and for the buttons that say so.

use std::path::Path;
use std::process::{Command, Stdio};

/// Reads the whole answer.
pub fn get(url: &str, most: usize, progress: impl Fn(usize)) -> Result<Vec<u8>, String> {
    let local = cfg!(debug_assertions) && url.starts_with("http://127.0.0.1");
    let kind = if local { "=http" } else { "=https" };
    let most = most.to_string();
    let args = ["-fsSL", "--max-time", "60", "--max-filesize", &most, "--proto", kind];
    let out = Command::new("curl")
        .args(args)
        .args(["-A", "Throttle", "--", url])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "Throttle needs curl to look for updates")?;
    match out.status.code() {
        Some(0) => {
            progress(out.stdout.len());
            Ok(out.stdout)
        }
        Some(6 | 7) => Err("There is no connection to GitHub".into()),
        Some(28) => Err("GitHub did not answer in time".into()),
        Some(22) => Err("GitHub did not give us the list. Try again later".into()),
        c => Err(format!("The download did not work (curl error {})", c.unwrap_or(-1))),
    }
}

/// The fingerprint of some bytes, in small letters.
pub fn sha256(bytes: &[u8]) -> Result<String, String> {
    use std::io::Write;
    let no = |_| "Could not check the file".to_owned();
    let mut c = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(no)?;
    c.stdin.take().unwrap().write_all(bytes).map_err(no)?;
    let out = c.wait_with_output().map_err(no)?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace().next().map(str::to_owned).ok_or("Could not check the file".into())
}

pub fn hold(path: &Path) -> std::io::Result<(std::fs::File, Vec<u8>)> {
    Ok((std::fs::File::open(path)?, std::fs::read(path)?))
}

/// Shows a web page in your browser.
pub fn open_page(url: &str) {
    let mut c = Command::new("xdg-open");
    let _ = c.arg(url).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}
