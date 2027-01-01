//! The process that counts frames. The watchdog starts it, because it needs the same rights.

use super::rig::Source;
use crate::frames::Frames;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

pub struct FrameHelper {
    child: Child,
    lines: Receiver<Option<Frames>>,
}

impl FrameHelper {
    pub fn start(source: &Source) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let pretend = !matches!(source, Source::Nvidia(_) | Source::PlanOnly);
        let mut c = Command::new(exe);
        // Our end of its input closes when we are gone, and then it stops too.
        c.arg("--frames").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        if pretend {
            c.arg("pretend");
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no console
        let mut child = c.spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take().ok_or("no output")?;
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(f) = serde_json::from_str(&line) else { continue };
                if tx.send(f).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, lines })
    }

    /// The newest numbers, if there are new ones. An error means the helper is gone.
    pub fn poll(&mut self) -> Result<Option<Option<Frames>>, String> {
        let mut newest = None;
        loop {
            match self.lines.try_recv() {
                Ok(f) => newest = Some(f),
                Err(TryRecvError::Empty) => return Ok(newest),
                Err(TryRecvError::Disconnected) => {
                    return Err("Windows did not let us count frames".into());
                }
            }
        }
    }
}

impl Drop for FrameHelper {
    fn drop(&mut self) {
        // Closing its input lets it clean up first.
        drop(self.child.stdin.take());
        for _ in 0..40 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        crate::os::frames::stop();
    }
}
