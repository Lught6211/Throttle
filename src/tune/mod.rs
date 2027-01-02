//! Auto optimize: finds out how far your own GPU can go.
//!
//! logic   decides what to try next. No GPU in there, easy to test.
//! stress  the GPU test. Runs in its own process, so a crash does not hurt the app.
//! runner  starts the test process and reads its answer.
//! heat    keeps the GPU at the temperature you picked.

pub mod heat;
pub mod logic;
pub mod prove;
pub mod runner;
pub mod stress;
pub mod volt;
