//! Linux desktops have no common way for tray icons, and some have none at all.
//! So the X closes Throttle there.

use crate::shared::{Click, Item, MenuColors};

pub struct Tray;

impl Tray {
    pub fn new(_wake: impl Fn() + Send + 'static) -> Option<Self> {
        None
    }

    pub fn clicks(&self) -> Vec<Click> {
        vec![]
    }

    pub fn set(&self, _tip: String, _menu: Vec<Item>, _colors: MenuColors) {}

    pub fn say(&self, _text: &str) {}
}

pub fn open_other() -> bool {
    false
}
