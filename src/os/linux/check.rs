//! What the system can tell us for the speed check. Only reads.

use super::{on_battery, power_plan};
use crate::check::Facts;

/// Everything apart from the card connection, which comes from the driver.
pub fn facts() -> Facts {
    Facts {
        on_battery: on_battery(),
        power_saver: power_plan::active().as_deref() == Some(power_plan::POWER_SAVER),
        ..Default::default()
    }
}
