//! Linux has no efficiency mode like Windows, and it already puts games on the fast cores.

use crate::watchdog::messages::Help;

pub fn supported() -> bool {
    false
}

/// Does this processor have fast and slow cores?
pub fn has_two_kinds_of_cores() -> bool {
    false
}

pub struct Saver;

impl Saver {
    pub fn new(_: Help) -> Self {
        Self
    }

    pub fn step(&mut self, _us: &[u32]) -> usize {
        0
    }
}
