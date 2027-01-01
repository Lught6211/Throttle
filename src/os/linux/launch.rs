//! Starting the watchdog, with or without root rights.

use super::process::Process;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Command, Stdio};

pub use crate::shared::StartError;

/// Starts a program. With `admin` the system asks for your password first.
pub fn start(exe: &Path, args: &[String], admin: bool) -> Result<Process, StartError> {
    let mut c = if admin && !super::is_admin() {
        let mut c = Command::new("pkexec");
        // Without a window for the question we do not want one in the terminal either.
        c.arg("--disable-internal-agent").arg(exe);
        c
    } else {
        Command::new(exe)
    };
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn().map(Process::from_child).map_err(|e| {
        StartError::Other(match e.kind() {
            std::io::ErrorKind::NotFound if admin => {
                "Could not ask for root rights, because pkexec is not installed".into()
            }
            _ => format!("Could not start {}: {e}", exe.display()),
        })
    })
}

/// Only Windows has such pages.
pub fn open(_page: &str) {}

/// Restarts the PC right into the BIOS.
pub fn restart_into_bios() -> Result<(), StartError> {
    let args = ["reboot", "--firmware-setup"].map(String::from);
    start(Path::new("/usr/bin/systemctl"), &args, true).map(|_| ())
}

/// Starts a program in its own folder.
pub fn program(path: &Path) -> Result<(), String> {
    let mut c = Command::new(path);
    c.current_dir(path.parent().unwrap_or(path));
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn().map(|_| ()).map_err(|e| format!("Could not start {}: {e}", path.display()))
}

/// pkexec ends with these codes when you cancel or may not do it.
pub fn was_declined(exit_code: Option<i32>) -> bool {
    matches!(exit_code, Some(126 | 127))
}

/// Makes sure only one Throttle window runs. False if there is one already.
pub fn first_copy() -> bool {
    let dir = super::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let Ok(f) = std::fs::File::create(dir.join("lock")) else { return true };
    let free = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    // The lock must live as long as the app.
    std::mem::forget(f);
    free
}
