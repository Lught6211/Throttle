//! Window helpers. Linux desktops do most of this themselves.

/// Linux has no safe way to ask a window if it still answers. Under Wayland a hidden window
/// may even stop on purpose. So here the watchdog listens for a sign of life from the app instead.
pub fn answers(_pid: u32, _title: &str, _wait_ms: u32) -> bool {
    true
}

/// Only used to get RAM back, which Linux does by itself.
pub fn front_is_full_screen() -> bool {
    false
}

pub fn show(_title: &str) {}

/// For when our own window can not open.
pub fn error_box(text: &str) {
    eprintln!("{text}");
}

/// Asks for a program with the file window of the desktop. None if you cancel.
pub fn pick_program() -> Option<std::path::PathBuf> {
    let ask = |tool: &str, args: &[&str]| std::process::Command::new(tool).args(args).output();
    let out = ask("zenity", &["--file-selection", "--title=Pick the program of your game"])
        .or_else(|_| ask("kdialog", &["--getopenfilename"]))
        .ok()?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!path.is_empty()).then(|| path.into())
}
