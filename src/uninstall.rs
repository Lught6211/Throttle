//! Taking Throttle off this PC. Runs last, when the old GPU settings are back already.

use crate::os::{autostart, power_plan, remove};
use crate::shared::StartError;
use crate::store::Store;
use std::path::Path;

/// With `everything` your modes, results and settings go too.
pub fn run(exe: &Path, store: &Store, everything: bool) -> Result<(), String> {
    // The app goes first. If you say no to the permission, nothing is lost.
    remove::app(exe).map_err(|e| match e {
        StartError::Declined => "Nothing was removed, because there was no permission.".to_owned(),
        StartError::Other(e) => format!("Nothing was removed. {e}."),
    })?;
    autostart::set(false, exe)?;
    power_plan::remove_ours();
    if everything {
        store.delete_all()?;
    }
    Ok(())
}
