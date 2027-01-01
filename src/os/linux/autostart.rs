//! Starting Throttle when you sign in, with a small file in your autostart folder.

use std::path::{Path, PathBuf};

fn file() -> PathBuf {
    super::config_home().join("autostart/throttle.desktop")
}

pub fn is_on() -> bool {
    file().exists()
}

pub fn set(on: bool, exe: &Path) -> Result<(), String> {
    let file = file();
    let run = || -> std::io::Result<()> {
        if !on {
            return match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let exe = exe.display();
        std::fs::write(
            &file,
            format!(
                "[Desktop Entry]\nType=Application\nName=Throttle\nExec=\"{exe}\" --minimized\n"
            ),
        )
    };
    run().map_err(|e| format!("Could not save that: {e}"))
}
