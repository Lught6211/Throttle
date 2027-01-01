//! Undervolt of Intel processors. The processor has one mailbox for this, a 64 bit number that
//! you write a request to and read the answer from. Many laptop makers lock it.
//! The format is the same one that intel-undervolt and ThrottleStop use.

use crate::os::msr::Msr;

/// Number of the mailbox.
const MAILBOX: u32 = 0x150;
const READ: u64 = 0x8000_0010 << 32;
const WRITE: u64 = 0x8000_0011 << 32;
/// The cores and their cache. Both have to go down together, the higher one wins.
const PARTS: [u64; 2] = [0, 2];

fn pack(mv: i32) -> u64 {
    let steps = (f64::from(mv) * 1.024).round() as i32;
    u64::from(((steps << 21) as u32) & 0xFFE0_0000)
}

fn unpack(answer: u64) -> i32 {
    let steps = (answer as u32 as i32) >> 21;
    (f64::from(steps) / 1.024).round() as i32
}

/// Temperature of the whole processor. It only knows how far away it is from its limit.
pub fn temperature(msr: &Msr) -> Option<u32> {
    if !is_intel() {
        return None;
    }
    let away = (msr.read(0x1B1).ok()? >> 16) & 0x7F;
    let limit = (msr.read(0x1A2).ok()? >> 16) & 0xFF;
    limit.checked_sub(away).map(|t| t as u32)
}

pub struct CpuVolt {
    msr: Msr,
}

impl CpuVolt {
    /// Needs admin rights, and on Windows also PawnIO.
    pub fn open() -> Result<Self, String> {
        if !is_intel() {
            return Err("only Intel processors can do this".into());
        }
        let c = Self { msr: Msr::open()? };
        c.read()?;
        Ok(c)
    }

    fn ask(&self, request: u64, part: u64) -> Result<u64, String> {
        self.msr.write(MAILBOX, request | part << 40)?;
        let answer = self.msr.read(MAILBOX)?;
        match (answer >> 32) as u8 {
            0 => Ok(answer),
            _ => Err("the processor does not take it".into()),
        }
    }

    /// The offset of the cores right now.
    pub fn read(&self) -> Result<i32, String> {
        self.ask(READ, PARTS[0]).map(unpack)
    }

    pub fn set(&self, mv: i32) -> Result<(), String> {
        if !(crate::gpu::CPU_MV_MIN..=0).contains(&mv) {
            return Err("processor voltage is outside the safe range".into());
        }
        for part in PARTS {
            self.ask(WRITE | pack(mv), part)?;
        }
        match self.read()? {
            now if (now - mv).abs() <= 1 => Ok(()),
            _ => Err("the BIOS of this PC locks the processor voltage".into()),
        }
    }
}

#[cfg(target_arch = "x86_64")]
fn is_intel() -> bool {
    let r = std::arch::x86_64::__cpuid(0);
    [r.ebx, r.edx, r.ecx].map(u32::to_le_bytes).concat() == b"GenuineIntel"
}

#[cfg(not(target_arch = "x86_64"))]
fn is_intel() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_match_other_tools() {
        // From the documentation of intel-undervolt.
        assert_eq!(WRITE | pack(-100), 0x8000_0011_F340_0000);
        assert_eq!(pack(0), 0);
        for mv in crate::gpu::CPU_MV_MIN..=0 {
            assert!((unpack(pack(mv)) - mv).abs() <= 1, "{mv}");
        }
    }
}
