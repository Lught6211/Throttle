//! Starts the GPU test in its own process and reads the answer.

use super::logic::{Load, Outcome};
use super::stress::{self, Card, Failure, Report};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Exit codes of the test process.
const LOST: i32 = 3;
const CAN_NOT_RUN: i32 = 4;
/// Starting Vulkan and cleaning up take a moment on top of the test itself.
const EXTRA_TIME: Duration = Duration::from_secs(20);

pub struct Test {
    child: Child,
    give_up: Instant,
}

/// What came out, or why there is no result at all.
pub type Answer = Result<Outcome, String>;

impl Test {
    pub fn start(exe: &Path, card: Card, load: Load, secs: u32) -> Result<Self, String> {
        let load = serde_json::to_string(&load).map_err(|e| e.to_string())?;
        let mut c = Command::new(exe);
        c.args(["--stress", &card.to_arg(), load.trim_matches('"'), &secs.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no console
        let child = c.spawn().map_err(|e| format!("Could not start the GPU test: {e}"))?;
        Ok(Self { child, give_up: Instant::now() + Duration::from_secs(secs.into()) + EXTRA_TIME })
    }

    /// The answer, once there is one.
    pub fn poll(&mut self) -> Option<Answer> {
        let status = match self.child.try_wait() {
            Ok(Some(s)) => s,
            // Way too late means the driver hangs.
            Ok(None) if Instant::now() > self.give_up => {
                self.stop();
                return Some(Ok(Outcome::Crashed));
            }
            Ok(None) => return None,
            Err(e) => return Some(Err(e.to_string())),
        };
        let mut text = String::new();
        if let Some(out) = &mut self.child.stdout {
            let _ = out.read_to_string(&mut text);
        }
        Some(match status.code() {
            Some(0) => match serde_json::from_str::<Report>(text.trim()) {
                Ok(r) if r.errors > 0 => Ok(Outcome::Wrong),
                Ok(r) => Ok(Outcome::Good { core: r.core, mem: r.mem }),
                Err(_) => Err("The GPU test gave no answer".into()),
            },
            Some(CAN_NOT_RUN) => Err(format!("The GPU test can not run: {}", text.trim())),
            // LOST, or the driver took the whole process down with it.
            _ => Ok(Outcome::Crashed),
        })
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The test process itself. Gives back the exit code.
pub fn main(args: &[String]) -> i32 {
    let [card, load, secs] = args else { return 2 };
    let load = serde_json::from_str::<Load>(&format!("\"{load}\""));
    let (Some(card), Ok(load), Ok(secs)) = (Card::from_arg(card), load, secs.parse::<u64>()) else {
        return 2;
    };
    match stress::run(card, load, Duration::from_secs(secs.min(600)), false) {
        Ok(r) => {
            println!("{}", serde_json::to_string(&r).unwrap_or_default());
            0
        }
        Err(Failure::Lost) => LOST,
        Err(Failure::CanNotRun(why)) => {
            println!("{why}");
            CAN_NOT_RUN
        }
    }
}
