//! Listens to the frame events that Windows writes, with its documented event tracing.
//! Works from the outside. We never load anything into a game, so anti cheat has no reason to care.

use super::{process::Process, wide};
use crate::frames::{Frames, Meter, Source};
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, ControlTraceW, ENABLE_TRACE_PARAMETERS, ENABLE_TRACE_PARAMETERS_VERSION_2,
    EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_FILTER_DESCRIPTOR, EVENT_FILTER_TYPE_EVENT_ID,
    EVENT_HEADER_FLAG_32_BIT_HEADER, EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE, EnableTraceEx2, OpenTraceW,
    PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME, ProcessTrace, StartTraceW,
    WNODE_FLAG_TRACED_GUID,
};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::core::{GUID, PCWSTR, PWSTR};

const SESSION: &str = "ThrottleFrames";

/// Same events that Intel's open source PresentMon uses.
struct Provider {
    id: GUID,
    /// The event that means "a new frame goes to the screen".
    event: u16,
    keyword: u64,
}

const DXGI: Provider = Provider {
    id: GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9),
    event: 42,
    keyword: 0x2,
};
const D3D9: Provider = Provider {
    id: GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9),
    event: 1,
    keyword: 0x2,
};
const CORE: Provider = Provider {
    id: GUID::from_u128(0x802ec45a_1e99_4b83_9920_87c98277ba9d),
    event: 184,
    keyword: 0x800_0000,
};

static METER: Mutex<Option<Meter>> = Mutex::new(None);

pub fn supported() -> bool {
    true
}

/// The settings block has to be followed by room for the name.
#[repr(C)]
struct Properties {
    head: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Properties {
    let mut p = Properties { head: EVENT_TRACE_PROPERTIES::default(), name: [0; 64] };
    p.head.Wnode.BufferSize = size_of::<Properties>() as u32;
    p.head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.head.Wnode.ClientContext = 1;
    p.head.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.head.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    p
}

/// Ends our session. Windows would keep it running even after we are gone.
pub fn stop() {
    let name = wide(SESSION);
    let mut p = properties();
    let none = CONTROLTRACE_HANDLE::default();
    let _ = unsafe {
        ControlTraceW(none, PCWSTR(name.as_ptr()), &mut p.head, EVENT_TRACE_CONTROL_STOP)
    };
}

fn enable(session: CONTROLTRACE_HANDLE, p: &Provider) -> Result<(), String> {
    // Only the one event we need. This keeps the work close to zero.
    #[repr(C)]
    struct OnlyThis {
        filter_in: u8,
        reserved: u8,
        count: u16,
        event: u16,
    }
    let only = OnlyThis { filter_in: 1, reserved: 0, count: 1, event: p.event };
    let mut filter = EVENT_FILTER_DESCRIPTOR {
        Ptr: &raw const only as u64,
        Size: size_of::<OnlyThis>() as u32,
        Type: EVENT_FILTER_TYPE_EVENT_ID,
    };
    let more = ENABLE_TRACE_PARAMETERS {
        Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
        EnableFilterDesc: &mut filter,
        FilterDescCount: 1,
        ..Default::default()
    };
    let on = EVENT_CONTROL_CODE_ENABLE_PROVIDER.0;
    let r = unsafe { EnableTraceEx2(session, &p.id, on, 4, p.keyword, 0, 0, Some(&more)) };
    match r {
        ERROR_SUCCESS => Ok(()),
        e => Err(format!("Windows did not turn the frame events on (error {})", e.0)),
    }
}

unsafe extern "system" fn on_event(e: *mut EVENT_RECORD) {
    // Windows calls this with a valid event for as long as the call runs.
    let Some(e) = (unsafe { e.as_ref() }) else { return };
    let h = &e.EventHeader;
    let id = h.EventDescriptor.Id;
    let source = match h.ProviderId {
        p if p == DXGI.id && id == DXGI.event => {
            // A pointer, then the flags. Flag 1 means "just asking", so no frame.
            let at = if h.Flags as u32 & EVENT_HEADER_FLAG_32_BIT_HEADER != 0 { 4 } else { 8 };
            if e.UserDataLength as usize >= at + 4 && !e.UserData.is_null() {
                let flags =
                    unsafe { e.UserData.cast::<u8>().add(at).cast::<u32>().read_unaligned() };
                if flags & 1 != 0 {
                    return;
                }
            }
            Source::DirectX
        }
        p if p == D3D9.id && id == D3D9.event => Source::DirectX,
        p if p == CORE.id && id == CORE.event => Source::Core,
        _ => return,
    };
    if let Ok(mut m) = METER.lock()
        && let Some(m) = m.as_mut()
    {
        m.add(h.ProcessId, source, h.TimeStamp as u64);
    }
}

/// Calls `send` once per second until it says stop. Needs admin rights.
pub fn run(send: impl Fn(Option<Frames>) -> bool + Send + 'static) -> Result<(), String> {
    // A session from a crashed run would block the name.
    stop();
    let name = wide(SESSION);
    let mut p = properties();
    let mut session = CONTROLTRACE_HANDLE::default();
    let r = unsafe { StartTraceW(&mut session, PCWSTR(name.as_ptr()), &mut p.head) };
    if r != ERROR_SUCCESS {
        return Err(format!("Windows did not start the frame events (error {})", r.0));
    }
    // Old DirectX 9 games and Vulkan are extras. Without them the rest still works.
    let result = enable(session, &DXGI);
    let _ = enable(session, &D3D9);
    let _ = enable(session, &CORE);
    if let Err(e) = result {
        stop();
        return Err(e);
    }
    *METER.lock().map_err(|_| "broken lock")? = Some(Meter::default());

    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if !send(read()) {
                stop();
                std::process::exit(0);
            }
        }
    });

    let mut name = wide(SESSION);
    let mut log =
        EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(name.as_mut_ptr()), ..Default::default() };
    log.Anonymous1.ProcessTraceMode =
        PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
    log.Anonymous2.EventRecordCallback = Some(on_event);
    // Waits in here for as long as the session runs.
    let r = unsafe { ProcessTrace(&[OpenTraceW(&mut log)], None, None) };
    stop();
    match r {
        ERROR_SUCCESS => Ok(()),
        e => Err(format!("Windows stopped the frame events (error {})", e.0)),
    }
}

/// Numbers for the window in front.
fn read() -> Option<Frames> {
    let pid = super::window::in_front()?;
    let t = unsafe { GetSystemTimeAsFileTime() };
    let now = (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    let (fps, low) = METER.lock().ok()?.as_mut()?.read(pid, now)?;
    // Some games guard themselves and hide their path. Their name is never a secret.
    let path = Process::open(pid).ok().and_then(|p| p.path());
    let program = match path {
        Some(p) => p.rsplit('\\').next().unwrap_or(&p).to_owned(),
        None => super::process::everything().into_iter().find(|e| e.pid == pid)?.name,
    };
    Some(Frames { program, fps, low })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_sits_behind_the_settings() {
        let p = properties();
        assert_eq!(p.head.LoggerNameOffset as usize, std::mem::offset_of!(Properties, name));
        assert_eq!(p.head.Wnode.BufferSize as usize, size_of_val(&p));
    }
}
