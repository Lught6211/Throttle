//! The app's side: starts the watchdog and talks to it.

use super::messages::{FromDog, ToDog};
use super::rig::Source;
use crate::gpu::{Controls, Notes};
use crate::os::launch::{self, StartError};
use crate::os::pipe::{self, Closed, Link, Server};
use crate::os::process::Process;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The watchdog gets this long to join after it started.
const JOIN_TIME: Duration = Duration::from_secs(15);
/// On Linux the password question is part of that time.
const PASSWORD_TIME: Duration = Duration::from_secs(180);

pub struct Client {
    link: Link,
    process: Process,
    admin: bool,
    /// What really works, tried by the watchdog when it started.
    controls: Controls,
    notes: Notes,
}

/// A name nobody else uses. Holds our process id, a counter and the time.
fn pipe_name() -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    pipe::full_name(&format!("{}-{n}-{time}", std::process::id()))
}

impl Client {
    /// Starts a watchdog and waits until it is ready. Shows the Windows admin prompt if `admin`.
    pub fn start(
        exe: &Path,
        source: Source,
        notes: Notes,
        admin: bool,
    ) -> Result<Self, StartError> {
        let name = pipe_name();
        let server = Server::new(&name).map_err(StartError::Other)?;
        let args = ["--watchdog".into(), name, std::process::id().to_string()];
        let process = launch::start(exe, &args, admin)?;

        let asks = admin && cfg!(unix) && !crate::os::is_admin();
        let give_up = Instant::now() + if asks { PASSWORD_TIME } else { JOIN_TIME };
        let slow = || StartError::Other("The watchdog did not start in time".into());
        while !server.joined() {
            if process.has_ended() && launch::was_declined(process.exit_code()) {
                return Err(StartError::Declined);
            }
            if process.has_ended() || Instant::now() > give_up {
                return Err(slow());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut link = server.accept(process.id()).map_err(StartError::Other)?;
        link.send(&ToDog::Start { source, notes }).map_err(|_| slow())?;
        while Instant::now() < give_up {
            match link.receive::<FromDog>().map_err(|_| slow())?.pop() {
                Some(FromDog::Ready(controls, notes)) => {
                    return Ok(Self { link, process, admin, controls, notes });
                }
                Some(FromDog::Failed(e)) => return Err(StartError::Other(e)),
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        Err(slow())
    }

    pub fn controls(&self) -> &Controls {
        &self.controls
    }

    pub fn notes(&self) -> Notes {
        self.notes
    }

    pub fn is_admin(&self) -> bool {
        self.admin
    }

    /// The pretend GPU takes changes without admin rights.
    pub fn trust_as_admin(&mut self) {
        self.admin = true;
    }

    pub fn process_id(&self) -> u32 {
        self.process.id()
    }

    pub fn send(&mut self, m: &ToDog) -> Result<(), Closed> {
        self.link.send(m)
    }

    /// New messages. An error means the watchdog is gone.
    pub fn receive(&mut self) -> Result<Vec<FromDog>, Closed> {
        self.link.receive()
    }

    /// Says goodbye and waits until the watchdog has put things back.
    /// Gives back its last messages.
    pub fn close(mut self, keep: bool, wait: Duration) -> Vec<FromDog> {
        let mut all = vec![];
        if self.send(&ToDog::Bye { keep }).is_err() {
            return all;
        }
        let end = Instant::now() + wait;
        while Instant::now() < end {
            match self.receive() {
                Ok(m) => all.extend(m),
                Err(Closed) => break,
            }
            if all.last() == Some(&FromDog::Done) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        all
    }
}
