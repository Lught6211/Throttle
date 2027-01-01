//! Power profiles through powerprofilesctl, which most desktops ship. No root rights needed.

use crate::gpu::Turbo;
use std::process::Command;

pub use crate::shared::{Level, Plan, PowerError};

pub const BALANCED: &str = "balanced";
pub const HIGH_PERFORMANCE: &str = "performance";
pub const POWER_SAVER: &str = "power-saver";

const KNOWN: [(&str, &str); 3] =
    [(HIGH_PERFORMANCE, "Performance"), (BALANCED, "Balanced"), (POWER_SAVER, "Power saver")];

fn run(args: &[&str]) -> Option<String> {
    let out = Command::new("powerprofilesctl").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The profile that is active now.
pub fn active() -> Option<String> {
    run(&["get"]).filter(|s| !s.is_empty())
}

pub fn set_active(id: &str) -> Result<(), String> {
    if !KNOWN.iter().any(|k| k.0 == id) {
        return Err("That power profile is not known".into());
    }
    run(&["set", id])
        .map(|_| ())
        .ok_or_else(|| "The system did not switch the power profile".into())
}

pub fn id_of(level: Level) -> &'static str {
    match level {
        Level::Highest => HIGH_PERFORMANCE,
        Level::Balanced => BALANCED,
        Level::Saver => POWER_SAVER,
    }
}

/// The system has its own levels, so there is nothing to make.
pub fn make_level(_level: Level) -> Result<(), PowerError> {
    Ok(())
}

/// The profiles of the system are all we need here.
pub fn use_level(level: Level) -> Result<(), PowerError> {
    set_active(id_of(level)).map_err(|text| PowerError { text, denied: false })
}

/// We never make own profiles on Linux.
pub fn remove_ours() {}

/// Profiles this PC offers. Empty if powerprofilesctl is missing.
pub fn list() -> Vec<Plan> {
    let text = run(&["list"]).unwrap_or_default();
    parse(&text)
}

/// Intel says "no turbo", everybody else says "boost".
const NO_TURBO: &str = "/sys/devices/system/cpu/intel_pstate/no_turbo";
const BOOST: &str = "/sys/devices/system/cpu/cpufreq/boost";

pub fn turbo() -> Option<Turbo> {
    let on = match super::read(NO_TURBO) {
        Some(s) => s == "0",
        None => super::read(BOOST)? == "1",
    };
    Some([("all".to_owned(), on as u32)].into())
}

pub fn set_turbo(t: &Turbo) -> Result<(), String> {
    let on = t.values().any(|v| *v != 0);
    let (file, value) = match std::path::Path::new(NO_TURBO).exists() {
        true => (NO_TURBO, !on),
        false => (BOOST, on),
    };
    std::fs::write(file, if value { "1" } else { "0" })
        .map_err(|e| format!("The system did not change the processor turbo: {e}"))
}

fn parse(text: &str) -> Vec<Plan> {
    // Lines look like "* performance:" or "  balanced:".
    let has = |id: &str| {
        text.lines().any(|l| l.trim_start_matches(['*', ' ']).strip_suffix(':') == Some(id))
    };
    KNOWN.iter().filter(|k| has(k.0)).map(|k| Plan { id: k.0.into(), name: k.1.into() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list() {
        let text =
            "  performance:\n    CpuDriver:\tintel_pstate\n\n* balanced:\n    PlatformDriver: x\n";
        let ids: Vec<String> = parse(text).into_iter().map(|p| p.id).collect();
        assert_eq!(ids, ["performance", "balanced"]);
        assert!(parse("").is_empty());
        assert!(set_active("nope").is_err());
    }
}
