//! Linux has everything for the processor undervolt on board, so there is nothing to get.

pub fn install() -> Result<bool, String> {
    Err("Linux does not need this".into())
}
