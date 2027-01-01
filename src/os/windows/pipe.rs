//! A private pipe between the app and the watchdog. Never leaves this PC.
//!
//! Messages are JSON, one per line. Nothing here blocks, both sides just check often.

use super::{raw, wide};
use serde::{Serialize, de::DeserializeOwned};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
};
use windows::core::PCWSTR;

pub const NAME_START: &str = r"\\.\pipe\throttle-";
/// No real message comes close to this. More means something is wrong.
const MAX_WAITING: usize = 64 * 1024;

pub use crate::shared::Closed;

pub struct Link {
    file: File,
    buf: Vec<u8>,
}

impl Link {
    /// All full messages that are waiting. Lines we do not understand are skipped.
    pub fn receive<T: DeserializeOwned>(&mut self) -> Result<Vec<T>, Closed> {
        let mut waiting = 0u32;
        let handle = HANDLE(self.file.as_raw_handle());
        unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut waiting), None) }
            .map_err(|_| Closed)?;
        if waiting > 0 {
            let start = self.buf.len();
            self.buf.resize(start + waiting as usize, 0);
            let n = self.file.read(&mut self.buf[start..]).map_err(|_| Closed)?;
            self.buf.truncate(start + n);
        }
        let mut out = vec![];
        while let Some(end) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=end).collect();
            if let Ok(msg) = serde_json::from_slice(&line) {
                out.push(msg);
            }
        }
        if self.buf.len() > MAX_WAITING {
            return Err(Closed);
        }
        Ok(out)
    }

    pub fn send<T: Serialize>(&mut self, msg: &T) -> Result<(), Closed> {
        let mut line = serde_json::to_vec(msg).map_err(|_| Closed)?;
        line.push(b'\n');
        self.file.write_all(&line).map_err(|_| Closed)
    }
}

/// The app's end, before the watchdog has joined.
pub struct Server {
    handle: OwnedHandle,
}

impl Server {
    pub fn new(name: &str) -> Result<Self, String> {
        let name = wide(name);
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(name.as_ptr()),
                // First instance only, so nobody can sit on our pipe name.
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX_WAITING as u32,
                MAX_WAITING as u32,
                0,
                None,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let e = std::io::Error::last_os_error();
            return Err(format!("Could not open the watchdog pipe: {e}"));
        }
        Ok(Self { handle: unsafe { OwnedHandle::from_raw_handle(handle.0) } })
    }

    /// True once somebody joined. Does not wait.
    pub fn joined(&self) -> bool {
        unsafe { PeekNamedPipe(raw(&self.handle), None, 0, None, None, None) }.is_ok()
    }

    /// Finishes the connection. Only the process we started may join.
    pub fn accept(self, expected_pid: u32) -> Result<Link, String> {
        let h = raw(&self.handle);
        // The other side is already here, so this returns right away.
        if let Err(e) = unsafe { ConnectNamedPipe(h, None) }
            && e.code() != ERROR_PIPE_CONNECTED.to_hresult()
        {
            return Err(format!("Could not talk to the watchdog: {e}"));
        }
        let mut pid = 0;
        unsafe { GetNamedPipeClientProcessId(h, &mut pid) }.map_err(|e| e.to_string())?;
        if pid != expected_pid {
            return Err("A different program tried to join the watchdog pipe".into());
        }
        Ok(Link { file: File::from(self.handle), buf: vec![] })
    }
}

/// Full name for a new pipe.
pub fn full_name(unique: &str) -> String {
    format!("{NAME_START}{unique}")
}

/// The watchdog's end. Refuses to talk to anyone but the app that started it.
pub fn connect(name: &str, app_pid: u32) -> Result<Link, String> {
    if !name.starts_with(NAME_START) {
        return Err("That is not a Throttle pipe".into());
    }
    let file = File::options()
        .read(true)
        .write(true)
        // The app may look at who we are, but can not borrow our admin rights.
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(name)
        .map_err(|e| format!("Could not join the app: {e}"))?;
    let handle = OwnedHandle::from(file);
    let mut pid = 0;
    unsafe { GetNamedPipeServerProcessId(raw(&handle), &mut pid) }.map_err(|e| e.to_string())?;
    if pid != app_pid {
        return Err("The pipe belongs to a different program".into());
    }
    Ok(Link { file: File::from(handle), buf: vec![] })
}
