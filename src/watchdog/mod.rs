//! The safety net. A second small process does all changes and undoes them if anything goes wrong.
//!
//! rules     decides what to put back and when. No Windows calls, easy to test.
//! dog       the watchdog process itself.
//! fans      drives the fans, if the PC lets us.
//! client    the app's side: starts the watchdog and talks to it.
//! rig       the GPU and the power plan together.
//! messages  what the two processes say to each other.

pub mod client;
pub mod dog;
mod fans;
mod helper;
pub mod messages;
pub mod rig;
pub mod rules;
