//! Results of other people with the same laptop. Nothing leaves your PC by itself: sharing only
//! opens a page on GitHub with the text already in it, and you send it there or you do not.
//! What others wrote is only shown. It is never used for your GPU, because anybody can write
//! anything, and every chip is different anyway.

use crate::gpu::Volt;
use crate::os::net;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};

const NEW: &str = "https://github.com/DaniDoneOne/Throttle/issues/new";
/// Only open ones, so closing a bad one is enough to hide it.
const LIST: &str =
    "https://api.github.com/repos/DaniDoneOne/Throttle/issues?state=open&per_page=100";
const BIGGEST: usize = 4 << 20;
/// The line that Throttle can read again. People can write what they want around it.
const MARK: &str = "throttle-result: ";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shared {
    pub pc: String,
    pub gpu: String,
    pub driver: String,
    pub core_mhz: i32,
    pub mem_mhz: i32,
    #[serde(default)]
    pub volt: Volt,
    pub game: String,
    pub before: f64,
    pub after: f64,
}

impl Shared {
    pub fn percent(&self) -> f64 {
        (self.after / self.before - 1.0) * 100.0
    }

    /// Can this be true? Jokes and typing mistakes stay out.
    fn is_believable(&self) -> bool {
        let fps = 1.0..=2000.0;
        let volt = match self.volt {
            Volt::Off => true,
            Volt::At { mv, mhz } => (500..=1200).contains(&mv) && (900..=4000).contains(&mhz),
        };
        let texts = [&self.pc, &self.gpu, &self.driver, &self.game];
        fps.contains(&self.before)
            && fps.contains(&self.after)
            && self.percent().abs() <= 60.0
            && (0..=400).contains(&self.core_mhz)
            && (0..=3000).contains(&self.mem_mhz)
            && volt
            && texts.iter().all(|t| t.len() <= 80 && !t.chars().any(char::is_control))
    }

    /// The page on GitHub with everything filled in. You still have to send it.
    pub fn page(&self) -> String {
        let title = format!("Result: {:+.0} % in {} on {}", self.percent(), self.game, self.pc);
        let json = serde_json::to_string(self).unwrap_or_default();
        let body = format!(
            "{} on {}\n\n{:.0} fps before, {:.0} fps with Throttle in {}.\n\nPlease leave this line as it is, Throttle reads it:\n\n{MARK}{json}\n",
            self.gpu, self.pc, self.before, self.after, self.game
        );
        format!("{NEW}?title={}&body={}", encode(&title), encode(&body))
    }
}

fn encode(s: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._~-".contains(&b);
    s.bytes()
        .map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Everything in the answer of GitHub that is a result.
fn read(json: &[u8]) -> Result<Vec<Shared>, String> {
    #[derive(Deserialize)]
    struct Issue {
        body: Option<String>,
    }
    let all: Vec<Issue> =
        serde_json::from_slice(json).map_err(|_| "GitHub sent something strange")?;
    let line = |i: Issue| {
        let body = i.body?;
        let part = body.lines().find_map(|l| l.trim().strip_prefix(MARK))?.to_owned();
        serde_json::from_str::<Shared>(&part).ok().filter(Shared::is_believable)
    };
    Ok(all.into_iter().filter_map(line).collect())
}

/// Results that fit this PC. The same laptop first, then at least the same GPU.
pub fn for_me<'a>(all: &'a [Shared], pc: &str, gpu: &str) -> (bool, Vec<&'a Shared>) {
    let pick = |f: &dyn Fn(&&Shared) -> bool| all.iter().filter(f).collect::<Vec<_>>();
    let same = pick(&|s| s.gpu == gpu && s.pc.eq_ignore_ascii_case(pc));
    if same.is_empty() { (false, pick(&|s| s.gpu == gpu)) } else { (true, same) }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum State {
    #[default]
    Nothing,
    Looking,
    Found(Vec<Shared>),
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Community(Arc<Mutex<State>>);

impl Community {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> State {
        self.lock().clone()
    }

    /// Asks GitHub, only after you clicked the button. `wake` paints the window again.
    pub fn look(&self, wake: impl Fn() + Send + 'static) {
        if *self.lock() == State::Looking {
            return;
        }
        *self.lock() = State::Looking;
        let me = self.clone();
        std::thread::spawn(move || {
            let all = net::get(LIST, BIGGEST, |_| {}).and_then(|b| read(&b));
            *me.lock() = match all {
                Ok(list) => State::Found(list),
                Err(e) => State::Failed(e),
            };
            wake();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mine() -> Shared {
        Shared {
            pc: "Victus by HP 16".into(),
            gpu: "NVIDIA GeForce RTX 4050 Laptop GPU".into(),
            driver: "621.47".into(),
            core_mhz: 180,
            mem_mhz: 600,
            volt: Volt::At { mv: 825, mhz: 2400 },
            game: "a & b.exe".into(),
            before: 60.0,
            after: 69.0,
        }
    }

    /// What GitHub would answer.
    fn answer(list: &[Shared]) -> Vec<u8> {
        let body = |s: &Shared| {
            format!("Hello!\r\n\r\n{MARK}{}\r\nBye", serde_json::to_string(s).unwrap())
        };
        let all: Vec<_> = list.iter().map(|s| serde_json::json!({ "body": body(s) })).collect();
        serde_json::to_vec(&all).unwrap()
    }

    #[test]
    fn a_shared_result_comes_back() {
        assert_eq!(read(&answer(&[mine()])).unwrap(), [mine()]);
        let page = mine().page();
        assert!(page.starts_with(NEW) && page.len() < 2000, "{}", page.len());
        assert!(page.contains("a%20%26%20b.exe") && !page.contains([' ', '"', '\n']), "{page}");
    }

    #[test]
    fn nonsense_is_never_shown() {
        let bad = [
            Shared { after: 600.0, ..mine() },
            Shared { before: 0.0, ..mine() },
            Shared { core_mhz: 9000, ..mine() },
            Shared { volt: Volt::At { mv: 1500, mhz: 2400 }, ..mine() },
            Shared { game: "x".repeat(500), ..mine() },
            Shared { pc: "two\nlines".into(), ..mine() },
        ];
        assert_eq!(read(&answer(&bad)).unwrap(), []);
        let other = br#"[{"body":null},{"body":"It crashed"},{"body":"throttle-result: {oops"}]"#;
        assert_eq!(read(other).unwrap(), []);
        assert!(read(b"<html>").is_err());
    }

    #[test]
    fn the_same_laptop_comes_first() {
        let other = Shared { pc: "ASUS TUF".into(), ..mine() };
        let card = Shared { gpu: "RTX 3060".into(), ..mine() };
        let all = [other.clone(), mine(), card];
        assert_eq!(for_me(&all, "victus by hp 16", &mine().gpu), (true, vec![&all[1]]));
        assert_eq!(for_me(&all, "Lenovo", &mine().gpu).1.len(), 2);
        assert!(for_me(&all, "Lenovo", "RTX 5090").1.is_empty());
    }
}
