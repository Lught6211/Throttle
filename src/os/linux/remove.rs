//! Removing the app itself.

use super::launch;
use crate::shared::StartError;
use std::path::Path;

/// Only Windows has a setup of ours.
pub fn is_installed(_exe: &Path) -> bool {
    false
}

/// Our .deb package, or just the single file.
pub fn app(exe: &Path) -> Result<(), StartError> {
    let from_deb = exe == Path::new("/usr/bin/throttle")
        && Path::new("/var/lib/dpkg/info/throttle-gpu.list").exists();
    if !from_deb {
        return std::fs::remove_file(exe).map_err(|e| StartError::Other(e.to_string()));
    }
    let args = ["-P".into(), "throttle-gpu".into()];
    let p = launch::start(Path::new("/usr/bin/dpkg"), &args, true)?;
    // Long enough to type a password.
    if !p.ended_within(180_000) {
        return Err(StartError::Other("The package manager did not answer".into()));
    }
    match p.exit_code() {
        Some(0) => Ok(()),
        c if launch::was_declined(c) => Err(StartError::Declined),
        _ => Err(StartError::Other("The package manager reported a problem".into())),
    }
}

/// Linux can delete a running program, so there is nothing left for you to do.
pub fn by_hand(_exe: &Path) -> bool {
    false
}
