//! How the window looks. You pick it in Settings.
//!
//! A design is the shape of things: surfaces, gauges, letters and where the pages are.
//! A theme is a set of colors. Every theme works with every design.
//!
//! To add a theme: add its name here and its colors in `ui/theme.rs`.
//! To add a design: add its name here and say how it paints in `surface`, `backdrop` and
//! `Dial::draw`. The compiler shows you every place that is missing.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Design {
    /// Solid panels and gauges like in a car.
    #[default]
    Cockpit,
    /// Panels you can look through, with colored light behind them.
    Glass,
    /// Flat and calm, with the pages on the left side.
    Studio,
    /// Thin lines and letters like in a console.
    Terminal,
}

impl Design {
    pub const ALL: [Design; 4] = [Design::Cockpit, Design::Glass, Design::Studio, Design::Terminal];

    pub fn name(self) -> &'static str {
        match self {
            Design::Cockpit => "Cockpit",
            Design::Glass => "Glass",
            Design::Studio => "Studio",
            Design::Terminal => "Terminal",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Cockpit,
    Black,
    Midnight,
    Graphite,
    Neon,
    Ember,
    Forest,
    Ocean,
    Light,
    Sand,
}

impl Theme {
    pub const ALL: [Theme; 10] = [
        Theme::Cockpit,
        Theme::Black,
        Theme::Midnight,
        Theme::Graphite,
        Theme::Neon,
        Theme::Ember,
        Theme::Forest,
        Theme::Ocean,
        Theme::Light,
        Theme::Sand,
    ];

    pub fn name(self) -> &'static str {
        match self {
            // The design has this name too, so the colors get another one.
            Theme::Cockpit => "Night",
            Theme::Black => "Black",
            Theme::Midnight => "Midnight",
            Theme::Graphite => "Graphite",
            Theme::Neon => "Neon",
            Theme::Ember => "Ember",
            Theme::Forest => "Forest",
            Theme::Ocean => "Ocean",
            Theme::Light => "Light",
            Theme::Sand => "Sand",
        }
    }
}

/// The color of everything that is on or that you can click.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tint {
    /// Each mode has its own color.
    #[default]
    Mode,
    Blue,
    Violet,
    Teal,
    Orange,
    Green,
    Gold,
    Pink,
    Red,
}

impl Tint {
    pub const FIXED: [Tint; 8] = [
        Tint::Blue,
        Tint::Violet,
        Tint::Teal,
        Tint::Orange,
        Tint::Green,
        Tint::Gold,
        Tint::Pink,
        Tint::Red,
    ];
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corners {
    #[default]
    Round,
    Soft,
    Sharp,
}

/// What the first page shows in the middle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Drive {
    #[default]
    Gauges,
    Numbers,
    Graph,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub design: Design,
    pub theme: Theme,
    pub tint: Tint,
    pub corners: Corners,
    pub drive: Drive,
}
