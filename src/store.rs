//! Small files in your own folder: your settings, and the old values we may have to put back.

use crate::bar;
use crate::cooling::Cooling;
use crate::fans::FanPlan;
use crate::frames::Played;
use crate::gpu::{Controls, Notes, Settings, Volt};
use crate::look::Look;
use crate::profiles::{Kind, Profile, Profiles};
use crate::sessions::Session;
use crate::shared::Level;
use crate::tune::logic::{Best, Load};
use crate::tune::prove::Gain;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub profiles: Profiles,
    pub last_profile: Kind,
    /// Leave confirmed values on when you close the app.
    pub keep_on_close: bool,
    /// Which GPU, if there is more than one.
    pub gpu: Option<String>,
    /// Window size from last time.
    pub window: Option<[f32; 2]>,
    /// Size of text and buttons in percent, 50 to 200. 0 means it follows the window.
    pub size: u32,
    /// Driver version whose warning you closed.
    pub seen_driver: Option<String>,
    /// Show every control, not only the simple page.
    pub advanced: bool,
    /// Turn the last mode back on when the app starts.
    pub on_start: bool,
    pub confirm_secs: u64,
    /// Switch modes by program.
    pub switches: Vec<Switch>,
    pub tuned: Option<Tuned>,
    /// The lowest voltage we found.
    pub undervolt: Option<Tuned>,
    /// You read what can go wrong on the Lab page.
    pub lab: bool,
    pub look: Look,
    /// What the fans do, also without a mode.
    pub fans: FanPlan,
    /// Your own curve, so it is still there after you tried something else.
    pub curve: [u32; 6],
    /// Power level with the charger and on battery. None leaves the plan alone.
    pub power: (Option<Level>, Option<Level>),
    /// The power plan from before we touched it.
    pub plan_before: Option<String>,
    /// Games you added yourself, with their full path.
    pub games: Vec<String>,
    /// A Resizable BAR test that goes on. The game has to start again for it, maybe Throttle too.
    pub bar_test: Option<bar::Test>,
    /// Look for new versions of Throttle on GitHub.
    pub look_for_updates: bool,
    /// The new version you were told about already.
    pub seen_update: Option<String>,
    /// We just tried to install this version.
    pub updating: Option<String>,
    /// Count the frames of your games.
    pub count_frames: bool,
    /// Get RAM back by itself while you play.
    pub auto_ram: bool,
    /// What the scan on the first page brought.
    pub faster: Option<Faster>,
    /// Things on the first page that you do not want to see again.
    pub skipped: Vec<String>,
    /// The X only hides the window. The icon next to the clock brings it back.
    pub stay_in_tray: bool,
    /// You saw the message about that.
    pub knows_tray: bool,
    /// Use the title bar of the system instead of our own.
    pub system_title_bar: bool,
}

/// While `program` runs, use this mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    pub program: String,
    pub mode: Kind,
    /// Own values for this program, from the test in the game. They win over the mode.
    #[serde(default)]
    pub own: Option<Profile>,
}

impl Switch {
    pub fn is_for(&self, program: &str) -> bool {
        self.program.eq_ignore_ascii_case(program)
    }
}

/// How much faster this GPU got, measured with and without Throttle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Faster {
    pub gpu: String,
    pub driver: String,
    pub gain: Gain,
}

/// What auto optimize found out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tuned {
    pub gpu: String,
    pub driver: String,
    pub best: Best,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            profiles: Profiles::default(),
            last_profile: Kind::Balanced,
            keep_on_close: false,
            gpu: None,
            window: None,
            seen_driver: None,
            size: 0,
            advanced: false,
            on_start: false,
            confirm_secs: 20,
            switches: vec![],
            tuned: None,
            undervolt: None,
            lab: false,
            look: Look::default(),
            fans: FanPlan::Auto,
            curve: crate::fans::NORMAL,
            power: (None, None),
            plan_before: None,
            games: vec![],
            bar_test: None,
            look_for_updates: true,
            seen_update: None,
            updating: None,
            count_frames: false,
            auto_ram: false,
            faster: None,
            skipped: vec![],
            stay_in_tray: true,
            knows_tray: false,
            system_title_bar: false,
        }
    }
}

/// Old values, saved before we change anything.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub gpu: String,
    pub old: Settings,
    /// What we turned on and can not read back, and when the PC was started.
    /// All of it is gone after a restart.
    #[serde(default)]
    pub notes: Option<Notes>,
    #[serde(default)]
    pub boot: u64,
    /// You closed the app on purpose with the change still on.
    pub kept: bool,
}

/// What we learned about a GPU. Only good for the same driver version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Learned {
    pub gpu: String,
    pub driver: String,
    pub controls: Controls,
}

/// What auto optimize is trying right now. If this file is still there at the next start,
/// the PC went down with these values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trying {
    pub gpu: String,
    pub core_mhz: i32,
    pub mem_mhz: i32,
    pub load: Load,
    #[serde(default)]
    pub volt: Volt,
}

/// Offsets that took the PC down before. We never go there again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Crashed {
    pub gpu: String,
    pub core_mhz: Option<i32>,
    pub mem_mhz: Option<i32>,
    #[serde(default)]
    pub mv: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn default_place() -> Self {
        Self::new(crate::os::data_dir())
    }

    /// The folder with all our files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn config_file(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    fn saved_file(&self) -> PathBuf {
        self.dir.join("old_values.json")
    }

    /// A missing or broken file just gives the default settings.
    pub fn config(&self) -> Config {
        read(&self.config_file()).unwrap_or_default()
    }

    pub fn save_config(&self, c: &Config) -> Result<(), String> {
        write(&self.config_file(), c)
    }

    pub fn trying(&self) -> Option<Trying> {
        read(&self.dir.join("trying.json"))
    }

    pub fn set_trying(&self, t: Option<&Trying>) -> Result<(), String> {
        let file = self.dir.join("trying.json");
        match t {
            Some(t) => write(&file, t),
            None => {
                let _ = std::fs::remove_file(file);
                Ok(())
            }
        }
    }

    pub fn crashed(&self, gpu: &str) -> Crashed {
        read(&self.dir.join("crashed.json"))
            .filter(|c: &Crashed| c.gpu == gpu)
            .unwrap_or_else(|| Crashed { gpu: gpu.into(), ..Default::default() })
    }

    pub fn set_crashed(&self, c: &Crashed) -> Result<(), String> {
        write(&self.dir.join("crashed.json"), c)
    }

    pub fn learned(&self) -> Option<Learned> {
        read(&self.dir.join("learned.json"))
    }

    pub fn set_learned(&self, l: &Learned) -> Result<(), String> {
        write(&self.dir.join("learned.json"), l)
    }

    pub fn played(&self) -> Vec<Played> {
        read(&self.dir.join("played.json")).unwrap_or_default()
    }

    pub fn save_played(&self, list: &[Played]) -> Result<(), String> {
        let file = self.dir.join("played.json");
        if list.is_empty() {
            let _ = std::fs::remove_file(file);
            return Ok(());
        }
        write(&file, &list)
    }

    /// Every game you played, the newest at the end.
    pub fn sessions(&self) -> Vec<Session> {
        read(&self.dir.join("sessions.json")).unwrap_or_default()
    }

    pub fn save_sessions(&self, list: &[Session]) -> Result<(), String> {
        write(&self.dir.join("sessions.json"), &list)
    }

    pub fn cooling(&self) -> Cooling {
        read(&self.dir.join("cooling.json")).unwrap_or_default()
    }

    pub fn save_cooling(&self, c: &Cooling) -> Result<(), String> {
        write(&self.dir.join("cooling.json"), c)
    }

    /// Removes every file of ours. Only files we know, so nothing else can ever get lost.
    pub fn delete_all(&self) -> Result<(), String> {
        let names = [
            "settings",
            "old_values",
            "trying",
            "crashed",
            "learned",
            "played",
            "cooling",
            "sessions",
        ];
        let ours = names.iter().flat_map(|n| [format!("{n}.json"), format!("{n}.tmp")]);
        for name in ours.chain(["lock".into()]) {
            let file = self.dir.join(name);
            match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("Could not delete {}: {e}", file.display()));
                }
                _ => {}
            }
        }
        // A setup we downloaded.
        let _ = std::fs::remove_dir_all(self.dir.join("update"));
        // Stays if you put something of your own in there.
        let _ = std::fs::remove_dir(&self.dir);
        Ok(())
    }

    pub fn saved(&self) -> Option<Saved> {
        read(&self.saved_file())
    }

    /// Saves old values. Nothing to save removes the file.
    pub fn set_saved(&self, s: &Saved) -> Result<(), String> {
        if s.old.is_empty() {
            let _ = std::fs::remove_file(self.saved_file());
            return Ok(());
        }
        write(&self.saved_file(), s)
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes to a temp file first, so a crash never leaves half a file.
fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    use std::io::Write;
    let run = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("tmp");
        let mut f = std::fs::File::create(&temp)?;
        f.write_all(&serde_json::to_vec_pretty(value)?)?;
        // Make sure it is really on the disk before we touch the GPU.
        f.sync_all()?;
        drop(f);
        std::fs::rename(&temp, path)
    };
    run().map_err(|e| format!("Could not save {}: {e}", path.display()))
}
