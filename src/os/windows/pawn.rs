//! Gets PawnIO for the processor undervolt, but only after you clicked the button for it.
//! Both files come straight from their maker on GitHub. We know their fingerprints,
//! so nothing else ever gets installed. Runs in the watchdog, because it needs admin rights.

use super::{msr, net};
use std::path::{Path, PathBuf};
use std::process::Command;

struct File {
    url: &'static str,
    sha256: &'static str,
    size: usize,
}

/// The driver itself, signed by its maker.
const SETUP: File = File {
    url: "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe",
    sha256: "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032",
    size: 3_410_960,
};
/// The small parts for it. We only take the one for Intel processors out of there.
const MODULES: File = File {
    url: "https://github.com/namazso/PawnIO.Modules/releases/download/0.2.11/release_0_2_11.zip",
    sha256: "43608cb89bc84247fef1368a139013f7d043e17db6d6c8dfc9b46bf0905a81f4",
    size: 69_582,
};
const MODULE: &str = "IntelMSR.bin";
/// The setup is done, but Windows wants a restart first.
const RESTART: i32 = 3010;

fn get(f: &File) -> Result<Vec<u8>, String> {
    let bytes = net::get(f.url, f.size, |_| {})?;
    match net::sha256(&bytes)? == f.sha256 {
        true => Ok(bytes),
        false => Err("The file is not the one we know, so it was thrown away".into()),
    }
}

/// Takes one packed file out of a zip.
fn unpack(zip: &[u8], name: &str) -> Option<Vec<u8>> {
    let word = |at: usize| Some(u16::from_le_bytes(zip.get(at..at + 2)?.try_into().ok()?) as usize);
    let long = |at: usize| Some(u32::from_le_bytes(zip.get(at..at + 4)?.try_into().ok()?) as usize);
    let mut at = 0;
    // Every file starts with these four letters, then come its sizes, its name and its content.
    while zip.get(at..at + 4)? == b"PK\x03\x04" {
        let (packed, full) = (long(at + 18)?, long(at + 22)?);
        let start = at + 30;
        let content = start + word(at + 26)? + word(at + 28)?;
        if zip.get(start..start + word(at + 26)?)? == name.as_bytes() {
            let part = zip.get(content..content + packed)?;
            let out = miniz_oxide::inflate::decompress_to_vec_with_limit(part, full).ok()?;
            return (out.len() == full).then_some(out);
        }
        at = content + packed;
    }
    None
}

/// Installs what is missing. True means the PC has to restart first.
pub fn install() -> Result<bool, String> {
    let home = msr::folder();
    let mut restart = false;
    if !home.join("PawnIOLib.dll").exists() {
        let setup = get(&SETUP)?;
        // Next to the other programs, because normal programs can not change files there.
        let place = home.with_file_name("Throttle PawnIO setup");
        let done = run(&place, &setup);
        let _ = std::fs::remove_dir_all(&place);
        restart = done?;
    }
    let zip = get(&MODULES)?;
    let module = unpack(&zip, MODULE).ok_or("The download has no part for Intel")?;
    let text = |e: std::io::Error| format!("Could not save {MODULE}: {e}");
    std::fs::create_dir_all(&home).map_err(text)?;
    std::fs::write(home.join(MODULE), module).map_err(text)?;
    Ok(restart)
}

fn run(place: &Path, setup: &[u8]) -> Result<bool, String> {
    let text = |e: std::io::Error| format!("Could not start the setup of PawnIO: {e}");
    // Somebody else's folder with that name is not to be trusted.
    let _ = std::fs::remove_dir_all(place);
    std::fs::create_dir(place).map_err(text)?;
    let exe: PathBuf = place.join("PawnIO_setup.exe");
    std::fs::write(&exe, setup).map_err(text)?;
    let r = Command::new(&exe).args(["-install", "-silent"]).current_dir(place).status();
    match r.map_err(text)?.code() {
        Some(0) => Ok(false),
        Some(RESTART) => Ok(true),
        c => Err(format!("The setup of PawnIO stopped with error {}", c.unwrap_or(-1))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_right_file_in_a_zip() {
        let mut zip = vec![];
        for (name, text) in [("Other.bin", "no"), (MODULE, "yes yes yes yes")] {
            let packed = miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6);
            zip.extend(b"PK\x03\x04");
            zip.extend([0; 14]);
            zip.extend((packed.len() as u32).to_le_bytes());
            zip.extend((text.len() as u32).to_le_bytes());
            zip.extend((name.len() as u16).to_le_bytes());
            zip.extend([0; 2]);
            zip.extend(name.as_bytes());
            zip.extend(packed);
        }
        assert_eq!(unpack(&zip, MODULE).unwrap(), b"yes yes yes yes");
        assert_eq!(unpack(&zip, "Missing.bin"), None);
        for end in 0..zip.len() {
            assert_eq!(unpack(&zip[..end], MODULE), None, "half a file is no file");
        }
    }

    #[test]
    fn only_their_own_page_is_used() {
        for f in [SETUP, MODULES] {
            assert!(f.url.starts_with("https://github.com/namazso/PawnIO."));
            assert_eq!(f.sha256.len(), 64);
        }
    }
}
