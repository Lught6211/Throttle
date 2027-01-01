//! Linux has no common way to see the frames of other programs without loading something into them.

use crate::frames::Frames;

pub fn supported() -> bool {
    false
}

pub fn stop() {}

pub fn run(_send: impl Fn(Option<Frames>) -> bool + Send + 'static) -> Result<(), String> {
    Err("Measuring frames only works on Windows".into())
}
