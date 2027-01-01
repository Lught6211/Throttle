//! A private socket between the app and the watchdog. Never leaves this PC.
//!
//! Messages are JSON, one per line. Nothing here blocks, both sides just check often.

use serde::{Serialize, de::DeserializeOwned};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

pub use crate::shared::Closed;

pub const NAME_START: &str = "throttle-";
/// No real message comes close to this. More means something is wrong.
const MAX_WAITING: usize = 64 * 1024;

pub struct Link {
    stream: UnixStream,
    buf: Vec<u8>,
}

impl Link {
    fn new(stream: UnixStream) -> Result<Self, String> {
        stream.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok(Self { stream, buf: vec![] })
    }

    /// All full messages that are waiting. Lines we do not understand are skipped.
    pub fn receive<T: DeserializeOwned>(&mut self) -> Result<Vec<T>, Closed> {
        let mut ended = false;
        loop {
            let mut part = [0u8; 4096];
            match self.stream.read(&mut part) {
                Ok(0) => ended = true,
                Ok(n) => {
                    self.buf.extend_from_slice(&part[..n]);
                    if self.buf.len() > MAX_WAITING {
                        return Err(Closed);
                    }
                    continue;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => ended = true,
            }
            break;
        }
        let mut out = vec![];
        while let Some(end) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=end).collect();
            if let Ok(msg) = serde_json::from_slice(&line) {
                out.push(msg);
            }
        }
        // Hand out the last messages first, then say that it is over.
        if ended && out.is_empty() { Err(Closed) } else { Ok(out) }
    }

    pub fn send<T: Serialize>(&mut self, msg: &T) -> Result<(), Closed> {
        let mut line = serde_json::to_vec(msg).map_err(|_| Closed)?;
        line.push(b'\n');
        self.stream.write_all(&line).map_err(|_| Closed)
    }
}

/// A folder that only you can open.
fn folder() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(super::data_dir, PathBuf::from)
}

/// Process id of whoever is on the other end. The kernel tells us, so it can not be faked.
fn other_side(s: &UnixStream) -> Result<u32, String> {
    let mut c = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut c).cast(),
            &mut len,
        )
    };
    if r != 0 { Err("Could not check who is calling".into()) } else { Ok(c.pid as u32) }
}

/// The app's end, before the watchdog has joined.
pub struct Server {
    listener: UnixListener,
    path: PathBuf,
}

impl Server {
    pub fn new(name: &str) -> Result<Self, String> {
        let path = PathBuf::from(name);
        let run = || {
            let dir = folder();
            std::fs::create_dir_all(&dir)?;
            let listener = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(listener)
        };
        let listener = run()
            .map_err(|e: std::io::Error| format!("Could not open the watchdog socket: {e}"))?;
        Ok(Self { listener, path })
    }

    /// True once somebody joined. Does not wait.
    pub fn joined(&self) -> bool {
        let mut p =
            libc::pollfd { fd: self.listener.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        unsafe { libc::poll(&mut p, 1, 0) > 0 }
    }

    /// Finishes the connection. Only the process we started may join.
    pub fn accept(self, expected_pid: u32) -> Result<Link, String> {
        let (stream, _) = self.listener.accept().map_err(|e| e.to_string())?;
        if other_side(&stream)? != expected_pid {
            return Err("A different program tried to join the watchdog".into());
        }
        Link::new(stream)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Full name for a new socket.
pub fn full_name(unique: &str) -> String {
    folder().join(format!("{NAME_START}{unique}")).to_string_lossy().into_owned()
}

/// The watchdog's end. Refuses to talk to anyone but the app that started it.
pub fn connect(name: &str, app_pid: u32) -> Result<Link, String> {
    let file = std::path::Path::new(name).file_name().unwrap_or_default().to_string_lossy();
    if !file.starts_with(NAME_START) {
        return Err("That is not a Throttle socket".into());
    }
    let stream = UnixStream::connect(name).map_err(|e| format!("Could not join the app: {e}"))?;
    if other_side(&stream)? != app_pid {
        return Err("The socket belongs to a different program".into());
    }
    Link::new(stream)
}
