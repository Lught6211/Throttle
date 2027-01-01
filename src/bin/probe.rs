//! Shows which controls your GPU and driver support.
//!
//! probe               only reads, changes nothing. In an administrator terminal it sees more.
//! probe --write-test  also writes the current values back to see if the driver takes them

use std::io::{Read, Write};
use throttle::gpu::{Gpu, nvml};
use throttle::os;
use throttle::watchdog::rig::{Rig, Source};

fn main() {
    let write_test = std::env::args().any(|a| a == "--write-test");
    let text = run(write_test);
    print!("{text}");

    // Keep a copy next to the exe, easy to send to someone.
    let file = std::env::current_exe().ok().map(|p| p.with_file_name("throttle_probe.txt"));
    if let Some(file) = file
        && std::fs::write(&file, &text).is_ok()
    {
        println!("\nSaved to {}", file.display());
    }
    print!("\nPress Enter to close.");
    let _ = std::io::stdout().flush();
    let _ = std::io::stdin().read(&mut [0]);
}

fn run(write_test: bool) -> String {
    let mut out = String::from("Throttle GPU probe\n");
    let mut say = |line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    let admin = os::is_admin();
    say(&format!("Administrator: {}", if admin { "yes" } else { "no" }));
    say(&format!("PC: {}", os::pc_model()));

    let gpus = match nvml::list() {
        Ok(g) if g.is_empty() => {
            say("No NVIDIA GPU found.");
            return out;
        }
        Ok(g) => g,
        Err(e) => {
            say(&format!("Can not talk to an NVIDIA GPU: {e}"));
            return out;
        }
    };

    for info in gpus {
        say("");
        say(&format!("{}  (driver {})", info.name, info.driver));
        let mut gpu = match nvml::NvmlGpu::open(&info.uuid) {
            Ok(g) => g,
            Err(e) => {
                say(&format!("Could not open it: {e}"));
                continue;
            }
        };
        // The rig also knows the laptop around the GPU, but only with admin rights.
        let controls = Rig::open(Source::Nvidia(info.uuid.clone())).map(|mut rig| {
            if admin {
                rig.open_lab();
            }
            rig.controls()
        });
        for line in controls.unwrap_or_else(|_| gpu.controls()).lines() {
            say(&line);
        }
        match gpu.read() {
            Ok(now) => say(&format!("Current values: {}", now.describe())),
            Err(e) => say(&format!("Could not read current values: {e}")),
        }
        if write_test {
            say("Write test (same values written back, nothing changes):");
            match gpu.write_test() {
                Err(e) => say(&format!("Could not run it: {e}")),
                Ok(results) => {
                    for (control, result) in results {
                        let name = control.name();
                        match result {
                            Ok(()) => say(&format!("{name:<20} OK")),
                            Err(e) => say(&format!("{name:<20} FAILED  {e}")),
                        }
                    }
                }
            }
        } else {
            say("YES means the driver gives a range. Run probe --write-test in an");
            say("administrator terminal to see if it also takes writes.");
        }
    }
    out
}
