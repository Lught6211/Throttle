//! Gets a file from the internet with what Windows has on board. Used for updates, and for the buttons that say so.
//! Windows checks the certificate, and a secure address never leads to an insecure one.

use super::wide;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows::core::{PCWSTR, w};

/// Closes itself.
struct Net(*mut core::ffi::c_void);

impl Net {
    fn new(h: *mut core::ffi::c_void) -> Result<Self, String> {
        if h.is_null() { Err(why()) } else { Ok(Self(h)) }
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn why() -> String {
    let e = windows::core::Error::from_thread();
    match e.code().0 as u32 & 0xFFFF {
        12007 | 12029 | 12030 => "There is no connection to GitHub".into(),
        12002 => "GitHub did not answer in time".into(),
        12175 => "The connection is not safe, so it was closed".into(),
        n => format!("The download did not work (error {n})"),
    }
}

/// Server, port and path of an address.
fn split(url: &str) -> Option<(bool, String, u16, String)> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        // Only for tests on this PC.
        None if cfg!(debug_assertions) => (false, url.strip_prefix("http://127.0.0.1")?),
        None => return None,
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = if secure { host.to_owned() } else { format!("127.0.0.1{host}") };
    let (name, port) = match host.split_once(':') {
        Some((n, p)) => (n.to_owned(), p.parse().ok()?),
        None => (host, INTERNET_DEFAULT_PORT),
    };
    Some((secure, name, port, format!("/{path}")))
}

/// Reads the whole answer. `progress` gets the number of bytes so far.
pub fn get(url: &str, most: usize, progress: impl Fn(usize)) -> Result<Vec<u8>, String> {
    let (secure, host, port, path) = split(url).ok_or("this address is not allowed")?;
    let (host, path) = (wide(&host), wide(&path));
    unsafe {
        let no = PCWSTR::null();
        let kind = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        // GitHub wants to know who asks. The name is all we say.
        let session = Net::new(WinHttpOpen(w!("Throttle"), kind, no, no, 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let server = Net::new(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), port as _, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let path = PCWSTR(path.as_ptr());
        let r = WinHttpOpenRequest(server.0, w!("GET"), path, no, no, std::ptr::null(), flags);
        let request = Net::new(r)?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|_| why())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|_| why())?;

        let (mut code, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            no,
            Some((&raw mut code).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|_| why())?;
        match code {
            200 => {}
            403 | 429 => return Err("GitHub wants a break. Try again in an hour".into()),
            404 => return Err("GitHub does not show this page".into()),
            c => return Err(format!("GitHub answered with error {c}")),
        }
        let (mut all, mut part) = (vec![], vec![0u8; 64 * 1024]);
        loop {
            let mut n = 0;
            let to = part.as_mut_ptr().cast();
            WinHttpReadData(request.0, to, part.len() as u32, &mut n).map_err(|_| why())?;
            if n == 0 {
                return Ok(all);
            }
            all.extend_from_slice(&part[..n as usize]);
            if all.len() > most {
                return Err("The answer was much too big".into());
            }
            progress(all.len());
        }
    }
}

/// The fingerprint of some bytes, in small letters.
pub fn sha256(bytes: &[u8]) -> Result<String, String> {
    let mut out = [0u8; 32];
    let r = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut out) };
    r.ok().map_err(|e| format!("Windows could not check the file: {}", e.message()))?;
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Opens a file so that others can only read it, and gives its content too.
pub fn hold(path: &Path) -> std::io::Result<(std::fs::File, Vec<u8>)> {
    let mut f = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(path)?;
    let mut all = vec![];
    f.read_to_end(&mut all)?;
    Ok((f, all))
}

/// Shows a web page in your browser.
pub fn open_page(url: &str) {
    super::launch::open(url);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_addresses() {
        let a = split("https://api.github.com/repos/a/b?x=1").unwrap();
        assert_eq!((a.0, a.1.as_str(), a.3.as_str()), (true, "api.github.com", "/repos/a/b?x=1"));
        assert!(split("http://github.com/").is_none());
        assert!(split("file:///c:/x").is_none());
        assert_eq!(split("http://127.0.0.1:8123/a").unwrap().2, 8123);
    }
}
