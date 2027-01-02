//! Looks for things that quietly cost speed and says how to fix them, the worst first.
//! It only tells you, it never changes anything.

use crate::gpu::{Brake, Link, Stats};
use crate::sessions::{Cause, Slower};

/// What the system knows about itself. None means it does not tell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub on_battery: bool,
    pub power_saver: bool,
    /// The charger is in, but the battery still gets empty.
    pub weak_charger: bool,
    /// Under load the laptop only gave the GPU the first number of milliwatts, not the second one.
    pub low_watts: Option<(u32, u32)>,
    pub sticks: Option<Sticks>,
    /// A game runs slower than some weeks ago.
    pub slower: Option<Slower>,
    /// Screen refresh rate: now and at most, at the size that is on.
    pub hertz: Option<(u32, u32)>,
    /// Name of the chip that drives the main screen.
    pub screen_chip: Option<String>,
    pub game_mode: Option<bool>,
    /// Lets the GPU plan its own work. NVIDIA frame generation needs it.
    pub gpu_scheduling: Option<bool>,
    /// Protection of Windows against bad drivers. It costs a bit of speed.
    pub memory_integrity: Option<bool>,
    /// Degrees hotter than some weeks ago for the same work.
    pub hotter_by: Option<f64>,
    pub link: Link,
}

/// RAM sticks in the PC, and places for them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sticks {
    pub used: u32,
    pub slots: u32,
}

/// Reads the list of RAM sticks out of the SMBIOS table, which every PC has.
/// None if the RAM is not made of sticks that you can change.
pub fn sticks(mut table: &[u8]) -> Option<Sticks> {
    const MEMORY_DEVICE: u8 = 17;
    /// DIMM and SODIMM.
    const STICK: [u8; 2] = [9, 13];
    let mut s = Sticks::default();
    while let [kind, size, ..] = *table {
        let size = usize::from(size);
        if size < 4 || size > table.len() {
            break;
        }
        if kind == MEMORY_DEVICE && size > 0x0E && STICK.contains(&table[0x0E]) {
            s.slots += 1;
            s.used += u32::from(table[0x0C..0x0E] != [0, 0]);
        }
        // After each entry come its texts, and two zeros end them.
        let Some(end) = table[size..].windows(2).position(|w| w == [0, 0]) else { break };
        table = &table[size + end + 2..];
    }
    (s.used > 0).then_some(s)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Costs speed right now.
    Bad,
    /// Worth a look.
    Tip,
    Good,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub level: Level,
    pub title: &'static str,
    pub text: String,
}

/// A button that brings you to the right place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The setup of the PC, before Windows starts.
    Bios,
    /// A page of Windows, with the text for the button.
    Windows(&'static str, &'static str),
}

/// What you can do about it, step by step, in words for somebody who never did this.
pub fn steps(title: &str) -> (&'static [&'static str], Option<Place>) {
    match title {
        "Weak charger" => (
            &[
                "Use the charger that came with the laptop. A small USB C charger is not enough for games.",
                "Put it straight into the wall, not into a long extension cable.",
                "Still the same? Then the charger or the battery may be worn out.",
            ],
            None,
        ),
        "GPU gets too few watts" => (
            &[
                "On an HP, keep Throttle open while you play. It turns on the performance mode of the laptop by itself after a few seconds.",
                "On others, open the tool of your laptop maker and pick its performance mode. On ASUS it is Armoury Crate, on Lenovo Vantage, on MSI the MSI Center, on Acer NitroSense or PredatorSense.",
                "Use the charger that came with the laptop.",
                "Shut the PC down, unplug the charger, hold the power button for 15 seconds, plug the charger in again and start the PC.",
                "Play for a minute and come back. If this is gone, run the scan again, because it was measured with too few watts.",
            ],
            None,
        ),
        "Power plan" => (&["Pick Balanced or Highest under Battery and power on this page."], None),
        "RAM sticks" => (
            &[
                "Look up your exact laptop model and \"RAM upgrade\". Some models have no second place, and then you can not change it.",
                "Buy a stick with the same type, size and speed as the one you have.",
                "Shut down, unplug the charger and put it in. If you never opened a laptop, a repair shop does it in a few minutes.",
                "Come back here. This line should be green then.",
            ],
            None,
        ),
        "Screen connection" => (
            &[
                "Open the tool of your laptop maker. On HP it is OMEN Gaming Hub, on ASUS Armoury Crate, on Lenovo Vantage, on MSI the MSI Center, on Acer NitroSense or PredatorSense.",
                "Look for a graphics switch, GPU mode or MUX switch and pick \"Discrete\". It needs a restart.",
                "Nothing there? Some laptops have it in the BIOS. Look for \"Discrete\", \"Hybrid\" or \"Switchable graphics\". Change only that.",
                "Not every laptop has this switch. The battery empties faster with it, so switch back when you travel.",
            ],
            Some(Place::Bios),
        ),
        "Heat" => (
            &[
                "Lift the back of the laptop by two or three centimeters, so it can breathe.",
                "Blow the dust out of the fans while the laptop is off.",
                "Pick a stronger curve on the Fans page.",
                "Run the scan on the Speed up page. Less voltage means less heat.",
            ],
            None,
        ),
        "Slower since the driver" => (
            &[
                "Look on the NVIDIA page if there is an even newer driver, and try that one first.",
                "If not, install the old driver again. Pick \"Custom\" and \"Clean installation\" in its setup.",
                "Run the scan on the Speed up page again, because every driver is a bit different.",
            ],
            Some(Place::Windows(
                "Open the driver page",
                "https://www.nvidia.com/Download/Find.aspx",
            )),
        ),
        "Slower because of heat" => (
            &[
                "Blow the dust out of the fans while the laptop is off.",
                "Lift the back of the laptop by two or three centimeters.",
                "If that does not help, a repair shop can renew the paste under the cooler.",
            ],
            None,
        ),
        "Slower than before" => (
            &[
                "Restart the PC and play once more.",
                "Look at the Programs page for something new that uses the GPU.",
                "Check that you use the original charger, and that the power level is not on Saver.",
            ],
            None,
        ),
        "Cooling" => (
            &[
                "Clean the fans first, that helps most of the time.",
                "If it stays hot, a repair shop can renew the paste under the cooler.",
            ],
            None,
        ),
        "Screen" => (
            &["Open the display settings and pick the highest number under refresh rate."],
            Some(Place::Windows("Open display settings", "ms-settings:display-advanced")),
        ),
        "Resizable BAR" => (
            &[
                "Restart into the BIOS and look for \"Resizable BAR\" or \"Above 4G decoding\". Turn both on, save and leave.",
                "You do not find them? Then your PC does not offer it. Change nothing else there.",
                "An update of the BIOS from the page of your PC maker sometimes adds it.",
            ],
            Some(Place::Bios),
        ),
        "RAM" => (
            &[
                "Look at RAM on this page. It shows who uses the most, with a button to close it.",
                "On Windows, press Free RAM there, or let Throttle do it by itself while you play.",
                "Still full in every game? Then more RAM helps, if your laptop has a place for it.",
            ],
            None,
        ),
        "Windows Game Mode" => (
            &["Open the page and turn the switch on."],
            Some(Place::Windows("Open Game Mode", "ms-settings:gaming-gamemode")),
        ),
        "GPU scheduling" => (
            &["Open the page, turn on hardware accelerated GPU scheduling and restart the PC."],
            Some(Place::Windows("Open graphics settings", "ms-settings:display-advancedgraphics")),
        ),
        _ => (&[], None),
    }
}

/// What usually costs the most comes first.
const ORDER: [&str; 13] = [
    "Battery",
    "Weak charger",
    "GPU gets too few watts",
    "Power plan",
    "Slower since the driver",
    "Slower because of heat",
    "Slower than before",
    "Heat",
    "RAM sticks",
    "RAM",
    "Screen connection",
    "Cooling",
    "Screen",
];

/// Goes through everything. The worst things come first.
/// `ram` is used and total. `brakes` is what held the GPU back in the last two minutes.
pub fn look(f: &Facts, s: &Stats, ram: (u64, u64), brakes: &[Brake]) -> Vec<Finding> {
    let mut all = vec![];
    let mut add = |level, title, text: String| all.push(Finding { level, title, text });
    let has_battery_or_plan = f.on_battery || f.power_saver;

    if f.on_battery {
        add(Level::Bad, "Battery", "The PC runs on battery, and laptops slow the GPU down a lot then. Plug in the charger.".into());
    }
    if f.power_saver {
        add(
            Level::Bad,
            "Power plan",
            "The power saver plan is on. Pick Balanced or High performance.".into(),
        );
    }
    if f.weak_charger {
        add(
            Level::Bad,
            "Weak charger",
            "The charger is in, but the battery still gets empty. So the laptop gets too little power, and then it slows the GPU down.".into(),
        );
    }
    if let Some((now, normal)) = f.low_watts {
        add(
            Level::Bad,
            "GPU gets too few watts",
            format!(
                "The laptop only gives your GPU {} W, and {} W are normal for it. That costs far more speed than any overclock can bring.",
                now / 1000,
                normal / 1000
            ),
        );
    }
    if !has_battery_or_plan && !f.weak_charger {
        add(Level::Good, "Power", "Plugged in and no power saver.".into());
    }
    if let Some(s) = &f.slower {
        let why = match &s.cause {
            Cause::Driver(old, new) => {
                format!("It started with NVIDIA driver {new}. With {old} it was faster.")
            }
            Cause::Heat => "Heat slows it down more than before.".into(),
            Cause::Unknown => {
                "The driver and the heat look normal, so it is something else.".into()
            }
        };
        let title = match s.cause {
            Cause::Driver(..) => "Slower since the driver",
            Cause::Heat => "Slower because of heat",
            Cause::Unknown => "Slower than before",
        };
        let (game, percent) = (&s.program, s.percent);
        add(
            Level::Bad,
            title,
            format!(
                "In {game} your GPU runs at a {percent} % lower clock than it used to, with the same settings. {why}"
            ),
        );
    }
    match f.sticks {
        Some(Sticks { used: 1, slots }) => {
            let place = match slots {
                0 | 1 => "",
                _ => " Your PC says it has a free place for a second one.",
            };
            add(
                Level::Bad,
                "RAM sticks",
                format!(
                    "You have one RAM stick. With two, the processor gets its data twice as fast. In tests some games gained nothing and others more than 15 %, and most stutter less.{place}"
                ),
            );
        }
        Some(s) => add(Level::Good, "RAM sticks", format!("{} sticks work together.", s.used)),
        None => {}
    }

    let busy: Vec<&Brake> = brakes.iter().filter(|b| **b != Brake::Idle).collect();
    if busy.len() >= 10 {
        let hot = busy.iter().filter(|b| ***b == Brake::Heat).count() * 100 / busy.len();
        if hot >= 20 {
            add(
                Level::Bad,
                "Heat",
                format!(
                    "Heat slowed the GPU down for {hot} % of the time it worked. Lift the back of the laptop, clean the fans, or turn processor turbo off for Gaming."
                ),
            );
        } else {
            add(
                Level::Good,
                "Heat",
                "Heat did not slow the GPU down in the last two minutes.".into(),
            );
        }
    } else {
        add(
            Level::Tip,
            "Heat",
            "Play or run Auto optimize for a moment, then look here again.".into(),
        );
    }

    if let Some((now, max)) = f.hertz {
        match now + 1 < max {
            true => add(
                Level::Bad,
                "Screen",
                format!(
                    "Your screen runs at {now} Hz but can do {max} Hz. Change it in the display settings of your system."
                ),
            ),
            false => add(Level::Good, "Screen", format!("Runs at its full {now} Hz.")),
        }
    }
    if let Some(chip) = &f.screen_chip
        && !chip.to_lowercase().contains("nvidia")
    {
        add(
            Level::Tip,
            "Screen connection",
            format!(
                "Your main screen is connected to the {chip}, so every frame takes a detour. If the tool of your laptop maker or the BIOS has a switch for \"discrete GPU only\", games often run 5 to 15 % faster with it."
            ),
        );
    }

    if let Some((now, max)) = f.link.lanes {
        match now < max {
            true => add(
                Level::Bad,
                "Card connection",
                format!(
                    "The card uses {now} of {max} PCIe lanes. In a desktop PC, check that it sits right and in the top slot."
                ),
            ),
            false => {
                add(Level::Good, "Card connection", format!("All {max} PCIe lanes are in use."))
            }
        }
    }
    if let (Some(window), Some(vram)) = (f.link.window, s.vram_total) {
        // Without it, Windows sees 256 MB of the card at a time.
        match window >= vram / 10 * 9 {
            true => add(Level::Good, "Resizable BAR", "On.".into()),
            false => add(Level::Tip, "Resizable BAR", "Off. Some games run a few percent faster with it. If your BIOS has a switch for it, turn it on.".into()),
        }
    }

    if let Some(more) = f.hotter_by {
        match more {
            5.0.. => add(
                Level::Bad,
                "Cooling",
                format!(
                    "For the same work your GPU is about {more:.0} °C hotter than some weeks ago. Clean the fans. If that does not help, the paste under the cooler may be old."
                ),
            ),
            _ => add(Level::Good, "Cooling", "As good as in the beginning.".into()),
        }
    }
    if f.memory_integrity == Some(true) {
        add(
            Level::Tip,
            "Memory integrity",
            "On. It protects Windows against bad drivers and costs a few percent in games. The Lab page tells you more.".into(),
        );
    }

    let (used, total) = ram;
    if let Some(percent) = (used * 100).checked_div(total) {
        match percent {
            88.. => add(
                Level::Bad,
                "RAM",
                format!(
                    "{percent} % of your RAM is full. Games stutter when it runs out. Close some programs."
                ),
            ),
            _ => add(Level::Good, "RAM", format!("{percent} % in use.")),
        }
    }
    if let (Some(used), Some(total)) = (s.vram_used, s.vram_total)
        && s.load_pct.is_some_and(|l| l < 40)
        && let Some(percent) = (used * 100).checked_div(total)
        && percent >= 35
    {
        add(
            Level::Tip,
            "VRAM",
            format!(
                "{percent} % of the VRAM is taken without a game. The Programs page shows by whom."
            ),
        );
    }

    match f.game_mode {
        Some(false) => add(Level::Tip, "Windows Game Mode", "Off. It keeps updates and other work away while you play. You find it in the Windows settings under Gaming.".into()),
        Some(true) => add(Level::Good, "Windows Game Mode", "On.".into()),
        None => {}
    }
    if f.gpu_scheduling == Some(false) {
        add(
            Level::Tip,
            "GPU scheduling",
            "Off. DLSS frame generation needs it. You find it in the Windows graphics settings."
                .into(),
        );
    }
    let place = |t: &str| ORDER.iter().position(|o| *o == t).unwrap_or(ORDER.len());
    all.sort_by_key(|f| (f.level, place(f.title)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(all: &'a [Finding], title: &str) -> Option<&'a Finding> {
        all.iter().find(|f| f.title == title)
    }

    #[test]
    fn a_healthy_pc_has_nothing_bad() {
        let f = Facts {
            hertz: Some((165, 165)),
            screen_chip: Some("NVIDIA GeForce RTX 4050 Laptop GPU".into()),
            game_mode: Some(true),
            gpu_scheduling: Some(true),
            link: Link { lanes: Some((8, 8)), generation: Some((4, 4)), window: Some(8 << 30) },
            ..Default::default()
        };
        let s = Stats { vram_total: Some(6 << 30), vram_used: Some(1 << 30), ..Default::default() };
        let all = look(&f, &s, (8, 16), &[Brake::Free; 60]);
        assert!(all.iter().all(|f| f.level == Level::Good), "{all:?}");
    }

    #[test]
    fn finds_what_costs_speed() {
        let f = Facts {
            on_battery: true,
            hertz: Some((60, 165)),
            screen_chip: Some("Intel(R) UHD Graphics".into()),
            game_mode: Some(false),
            memory_integrity: Some(true),
            hotter_by: Some(7.6),
            link: Link { lanes: Some((4, 8)), generation: None, window: Some(256 << 20) },
            ..Default::default()
        };
        let s = Stats {
            vram_total: Some(6 << 30),
            vram_used: Some(3 << 30),
            load_pct: Some(3),
            ..Default::default()
        };
        let mut brakes = vec![Brake::Heat; 30];
        brakes.extend([Brake::Free; 30]);
        let all = look(&f, &s, (15, 16), &brakes);
        for bad in ["Battery", "Screen", "Card connection", "RAM", "Heat", "Cooling"] {
            assert_eq!(find(&all, bad).unwrap().level, Level::Bad, "{bad}");
        }
        let tips =
            ["Screen connection", "Resizable BAR", "VRAM", "Windows Game Mode", "Memory integrity"];
        for tip in tips {
            assert_eq!(find(&all, tip).unwrap().level, Level::Tip, "{tip}");
        }
        assert!(find(&all, "Heat").unwrap().text.contains("50 %"));
        assert_eq!(all[0].level, Level::Bad, "the worst comes first");
    }

    /// One entry of the table: size, form and a text after it.
    fn entry(kind: u8, size: u16, form: u8) -> Vec<u8> {
        let mut e = vec![0; 0x15];
        (e[0], e[1], e[0x0E]) = (kind, 0x15, form);
        e[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
        e.extend(b"Bottom slot\0\0");
        e
    }

    #[test]
    fn counts_the_ram_sticks() {
        let one = [entry(1, 0, 0), entry(17, 16384, 13), entry(17, 0, 13)].concat();
        assert_eq!(sticks(&one), Some(Sticks { used: 1, slots: 2 }));
        let two = [entry(17, 8192, 13), entry(17, 8192, 13)].concat();
        assert_eq!(sticks(&two), Some(Sticks { used: 2, slots: 2 }));
        // RAM that is soldered in is not made of sticks.
        assert_eq!(sticks(&entry(17, 16384, 11)), None);
        for end in 0..one.len() {
            let _ = sticks(&one[..end]);
        }
        assert_eq!(sticks(&[]), None);

        let f = Facts { sticks: sticks(&one), weak_charger: true, ..Default::default() };
        let all = look(&f, &Stats::default(), (0, 0), &[]);
        let bad: Vec<_> = all.iter().filter(|f| f.level == Level::Bad).map(|f| f.title).collect();
        assert_eq!(bad, ["Weak charger", "RAM sticks"]);
    }

    #[test]
    fn every_bad_thing_has_steps() {
        let can_not_help = ["Battery", "Card connection"];
        for title in ORDER.iter().filter(|t| !can_not_help.contains(t)) {
            assert!(!steps(title).0.is_empty(), "{title}");
        }
    }

    #[test]
    fn a_resting_gpu_says_nothing_about_heat() {
        let all = look(&Facts::default(), &Stats::default(), (0, 0), &[Brake::Idle; 120]);
        assert_eq!(find(&all, "Heat").unwrap().level, Level::Tip);
        assert!(find(&all, "RAM").is_none());
    }
}
