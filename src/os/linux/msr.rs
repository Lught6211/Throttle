//! Special numbers inside the processor, through the msr module of the kernel.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;

pub struct Msr(File);

impl Msr {
    pub fn open() -> Result<Self, String> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/cpu/0/msr")
            .map(Self)
            .map_err(|_| "load the msr module first with: sudo modprobe msr".into())
    }

    pub fn read(&self, id: u32) -> Result<u64, String> {
        let mut b = [0; 8];
        self.0.read_exact_at(&mut b, id.into()).map_err(|_| locked())?;
        Ok(u64::from_le_bytes(b))
    }

    pub fn write(&self, id: u32, v: u64) -> Result<(), String> {
        self.0.write_all_at(&v.to_le_bytes(), id.into()).map_err(|_| locked())
    }
}

fn locked() -> String {
    "the BIOS or the kernel locks the processor voltage".into()
}
