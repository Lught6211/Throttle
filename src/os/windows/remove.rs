//! Removing the app itself.

use super::{launch, read_text};
use crate::shared::StartError;
use std::os::windows::process::CommandExt;
use std::path::Path;
use windows::core::w;

/// Did our setup put this exe here? Some other program may have an uninstall.exe too,
/// so look at what the setup wrote down.
pub fn is_installed(exe: &Path) -> bool {
    let folder = read_text(w!("Software\\Throttle"), w!("Folder"));
    let here = exe.parent().map(|p| p.to_string_lossy().into_owned());
    folder.zip(here).is_some_and(|(a, b)| a.eq_ignore_ascii_case(&b))
}

/// Starts the uninstaller. It waits until we are gone.
/// Windows does not let a running program delete itself, so for the single exe
/// we open its folder instead.
pub fn app(exe: &Path) -> Result<(), StartError> {
    if is_installed(exe) {
        let uninstaller = exe.with_file_name("uninstall.exe");
        if !uninstaller.exists() {
            return Err(StartError::Other(
                "The uninstaller is missing. Run the setup again".into(),
            ));
        }
        return launch::start(&uninstaller, &["/S".into()], true).map(|_| ());
    }
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", exe.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| StartError::Other(e.to_string()))
}

/// True if you have to delete the file yourself.
pub fn by_hand(exe: &Path) -> bool {
    !is_installed(exe)
}
