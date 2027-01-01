//! NVIDIA driver settings for single games, the same ones as in the NVIDIA control panel.
//! These calls are documented by NVIDIA. The driver keeps the values by itself, so they stay
//! after Throttle is closed. That is why every value can go back to "not set by you".

use super::nvapi::{Api, Handle, ask, block, explain};
use serde::{Deserialize, Serialize};
use std::ptr::null_mut;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Knob {
    /// Highest frame rate. 0 is no limit.
    Fps,
    /// Frames that wait in line. 1 is the shortest line, 0 lets the game decide.
    Queue,
    /// 1 keeps the clocks up all the time.
    Power,
    /// Size of the shader cache in MB. Only for all games together.
    ShaderCache,
    /// Resizable BAR: 0 off, 1 the driver decides, 2 on.
    Bar,
}

impl Knob {
    pub const GAME: [Knob; 4] = [Knob::Fps, Knob::Queue, Knob::Power, Knob::Bar];

    /// From NvApiDriverSettings.h. The last one is not in there yet. It is the switch that
    /// the NVIDIA app uses since driver 616.56, known from the NVIDIA Profile Inspector.
    fn id(self) -> u32 {
        match self {
            Knob::Fps => 0x1083_5002,
            Knob::Queue => 0x007B_A09E,
            Knob::Power => 0x1057_EB71,
            Knob::ShaderCache => 0x00AC_8497,
            Knob::Bar => 0x000B_FA21,
        }
    }

    pub fn is_ok(self, v: u32) -> bool {
        match self {
            Knob::Fps => v == 0 || (20..=1000).contains(&v),
            Knob::Queue => v <= 4,
            Knob::Power => v <= 5,
            Knob::Bar => v <= 2,
            Knob::ShaderCache => v == u32::MAX || (256..=1_000_000).contains(&v),
        }
    }
}

/// Values that were set on purpose. None means the driver uses its normal value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
    pub fps: Option<u32>,
    pub queue: Option<u32>,
    pub power: Option<u32>,
    pub shader_cache: Option<u32>,
    pub bar: Option<u32>,
}

impl Values {
    pub fn get_mut(&mut self, k: Knob) -> &mut Option<u32> {
        match k {
            Knob::Fps => &mut self.fps,
            Knob::Queue => &mut self.queue,
            Knob::Power => &mut self.power,
            Knob::ShaderCache => &mut self.shader_cache,
            Knob::Bar => &mut self.bar,
        }
    }

    pub fn get(mut self, k: Knob) -> Option<u32> {
        *self.get_mut(k)
    }
}

const APP: usize = 20_492;
const PROFILE: usize = 4_116;
const SETTING: usize = 12_320;
/// Where things sit inside of a setting, in numbers of 4 bytes.
const S_ID: usize = 1025;
const S_LOCATION: usize = 1027;
const S_PREDEFINED: usize = 1028;
const S_VALUE: usize = 2055;
/// Texts are always 2048 letters long.
const TEXT: usize = 2048;

fn text(s: &str) -> Vec<u16> {
    let mut t: Vec<u16> = s.encode_utf16().take(TEXT - 1).collect();
    t.resize(TEXT, 0);
    t
}

/// Puts a text into a block, starting at this number.
fn put_text(b: &mut [u32], at: usize, s: &str) {
    for (i, two) in text(s).chunks(2).enumerate() {
        b[at + i] = u32::from(two[0]) | u32::from(two[1]) << 16;
    }
}

struct Session {
    api: &'static Api,
    h: Handle,
}

impl Session {
    fn open() -> Result<Self, String> {
        let api = Api::get()?;
        let mut h = null_mut();
        ask!(api, 0x0694_d52e; &mut h => *mut Handle).map_err(explain)?;
        let s = Self { api, h };
        ask!(api, 0x375d_bd6b; h => Handle).map_err(explain)?;
        Ok(s)
    }

    /// The profile for all games.
    fn base(&self) -> Result<Handle, String> {
        let mut p = null_mut();
        ask!(self.api, 0xda84_66a0; self.h => Handle, &mut p => *mut Handle).map_err(explain)?;
        Ok(p)
    }

    /// The profile of one program. NVIDIA ships one for most games.
    fn find(&self, program: &str) -> Option<Handle> {
        let (name, mut p, mut app) = (text(program), null_mut(), block(APP, 4));
        ask!(self.api, 0xeee5_66b2;
            self.h => Handle, name.as_ptr() => *const u16, &mut p => *mut Handle,
            app.as_mut_ptr() => *mut u32)
        .ok()
        .map(|_| p)
    }

    fn create(&self, program: &str) -> Result<Handle, String> {
        let mut profile = block(PROFILE, 1);
        put_text(&mut profile, 1, &format!("Throttle {program}"));
        let mut p = null_mut();
        ask!(self.api, 0xcc17_6068;
            self.h => Handle, profile.as_mut_ptr() => *mut u32, &mut p => *mut Handle)
        .map_err(explain)?;
        let mut app = block(APP, 4);
        put_text(&mut app, 2, program);
        ask!(self.api, 0x4347_a9de; self.h => Handle, p => Handle, app.as_mut_ptr() => *mut u32)
            .map_err(explain)?;
        Ok(p)
    }

    /// The value of this profile, if somebody set it on purpose.
    fn read(&self, p: Handle, k: Knob) -> Option<u32> {
        let mut s = block(SETTING, 1);
        ask!(self.api, 0x73bf_8338;
            self.h => Handle, p => Handle, k.id() => u32, s.as_mut_ptr() => *mut u32)
        .ok()?;
        // Location 0 is this very profile. Everything else comes from further up.
        (s[S_LOCATION] == 0 && s[S_PREDEFINED] == 0).then_some(s[S_VALUE])
    }

    fn write(&self, p: Handle, k: Knob, v: Option<u32>) -> Result<(), String> {
        let Some(v) = v else {
            return match self.read(p, k) {
                None => Ok(()),
                Some(_) => {
                    ask!(self.api, 0xe4a2_6362; self.h => Handle, p => Handle, k.id() => u32)
                        .map_err(explain)
                }
            };
        };
        let mut s = block(SETTING, 1);
        s[S_ID] = k.id();
        s[S_VALUE] = v;
        ask!(self.api, 0x577d_d202; self.h => Handle, p => Handle, s.as_mut_ptr() => *mut u32)
            .map_err(explain)
    }

    fn save(&self) -> Result<(), String> {
        ask!(self.api, 0xfcbc_7e14; self.h => Handle).map_err(explain)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = ask!(self.api, 0xdad9_cff8; self.h => Handle);
    }
}

/// What is set for this program, and for all games.
pub fn read(program: &str) -> Result<Values, String> {
    let s = Session::open()?;
    let mut all =
        Values { shader_cache: s.read(s.base()?, Knob::ShaderCache), ..Values::default() };
    if let Some(p) = s.find(program) {
        for k in Knob::GAME {
            *all.get_mut(k) = s.read(p, k);
        }
    }
    Ok(all)
}

/// Changes one value and saves it in the driver. Needs admin rights.
pub fn write(program: &str, k: Knob, v: Option<u32>) -> Result<(), String> {
    if v.is_some_and(|v| !k.is_ok(v)) {
        return Err("this value makes no sense".into());
    }
    let s = Session::open()?;
    let p = match (k, s.find(program)) {
        (Knob::ShaderCache, _) => s.base()?,
        (_, Some(p)) => p,
        // Nothing there means nothing to remove.
        (_, None) if v.is_none() => return Ok(()),
        (_, None) => s.create(program)?,
    };
    s.write(p, k, v)?;
    s.save()
}

/// The control panel only exists on Windows.
pub fn supported() -> bool {
    cfg!(windows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_sit_where_the_driver_looks() {
        let mut b = block(APP, 4);
        assert_eq!(b[0], 0x4500C, "size and version like in nvapi.h");
        assert_eq!(block(PROFILE, 1)[0], 0x11014);
        assert_eq!(block(SETTING, 1)[0], 0x13020);
        put_text(&mut b, 2, "game.exe");
        assert_eq!(b[2], u32::from(b'g') | u32::from(b'a') << 16);
        assert_eq!(b[6], 0, "zero at the end");
    }

    #[test]
    fn silly_values_never_reach_the_driver() {
        assert!(write("game.exe", Knob::Fps, Some(3)).is_err());
        assert!(Knob::Fps.is_ok(0) && Knob::Fps.is_ok(60) && !Knob::Fps.is_ok(5000));
    }
}
