//! Warns about driver versions with known problems. The list is built into the exe.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct BadDriver {
    pub versions: Vec<String>,
    /// "pulled", "fixed later" or "user reports".
    pub level: String,
    pub problem: String,
    pub advice: String,
    pub source: String,
}

pub fn all() -> Vec<BadDriver> {
    // A test makes sure this file is always valid.
    serde_json::from_str(include_str!("../data/bad_drivers.json")).unwrap_or_default()
}

/// Known problems for exactly this version.
pub fn problems_with(version: &str) -> Vec<BadDriver> {
    all().into_iter().filter(|d| d.versions.iter().any(|v| v == version.trim())).collect()
}
