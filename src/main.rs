//! Starts the window, or the watchdog when called with `--watchdog`.

// No console window in the finished app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use throttle::engine::{Engine, Setup};
use throttle::gpu::nvml;
use throttle::os::{autostart, launch, tray, window};
use throttle::store::Store;
use throttle::ui::{self, Tab};
use throttle::update::RESTARTED;
use throttle::watchdog::{dog, rig::Source};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, pipe, pid] = args.as_slice()
        && flag == "--watchdog"
    {
        let code = pid.parse().map_or(1, |pid| dog::run(pipe, pid));
        std::process::exit(code);
    }
    if let [flag, rest @ ..] = args.as_slice()
        && flag == "--frames"
    {
        std::process::exit(throttle::frames::main(rest == ["pretend"]));
    }
    if let [flag, rest @ ..] = args.as_slice()
        && flag == "--stress"
    {
        std::process::exit(throttle::tune::runner::main(rest));
    }
    // After an update the old window needs a moment to put everything back and go away.
    let tries = if args.iter().any(|a| a == RESTARTED) { 150 } else { 1 };
    let free = (0..tries).any(|i| {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        launch::first_copy()
    });
    if !free {
        if !tray::open_other() {
            window::show(throttle::TITLE);
        }
        return;
    }

    let (setup, tab) = setup(&args);
    let store = setup.store.clone();
    let start =
        move |ctx: eframe::egui::Context| Engine::start(setup, move || ctx.request_repaint());
    if let Err(e) = ui::run(start, store, tab, args.iter().any(|a| a == "--minimized")) {
        window::error_box(&format!("The window could not open: {e}"));
        std::process::exit(1);
    }
}

fn setup(args: &[String]) -> (Setup, Tab) {
    let _ = args;
    #[cfg(debug_assertions)]
    if let Some(demo) = demo(args) {
        return demo;
    }
    // The file may have a new name or place since the last version.
    if autostart::is_on()
        && let Ok(exe) = std::env::current_exe()
    {
        let _ = autostart::set(true, &exe);
    }
    let store = Store::default_place();
    let wanted = store.config().gpu;
    let (gpus, problem) = match nvml::list() {
        Ok(g) if g.is_empty() => (g, Some("no NVIDIA GPU was found".into())),
        Ok(g) => (g, None),
        Err(e) => (vec![], Some(e.to_string())),
    };
    let gpu = gpus.iter().find(|g| Some(&g.uuid) == wanted.as_ref()).or(gpus.first());
    let setup = Setup {
        source: gpu.map_or(Source::PlanOnly, |g| Source::Nvidia(g.uuid.clone())),
        gpus,
        gpu_problem: problem,
        store,
        exe: std::env::current_exe().unwrap_or_default(),
    };
    (setup, Tab::Fix)
}

/// `--demo` shows the app with a pretend GPU. Add `tune` or `details` to start on that page.
/// Debug builds only.
#[cfg(debug_assertions)]
fn demo(args: &[String]) -> Option<(Setup, Tab)> {
    use throttle::gpu::sim::SimState;
    if args.first()? != "--demo" {
        return None;
    }
    let dir = std::env::temp_dir().join("throttle_demo");
    std::fs::create_dir_all(&dir).ok()?;
    let gpu = dir.join("gpu.json");
    if !gpu.exists() {
        SimState::default().save(&gpu);
    }
    let tab = match args.get(1).map(String::as_str) {
        Some("tune") => Tab::Tune,
        Some("speed") => Tab::Speed,
        Some("games") => Tab::Games,
        Some("lab") => Tab::Lab,
        Some("fans") => Tab::Fans,
        Some("switches") => Tab::Switches,
        Some("programs") => Tab::Programs,
        Some("details") => Tab::Details,
        Some("settings") => Tab::Settings,
        Some("drive") => Tab::Home,
        _ => Tab::Fix,
    };
    let setup = Setup {
        source: Source::Sim(gpu),
        gpus: vec![],
        gpu_problem: None,
        store: Store::new(dir),
        exe: std::env::current_exe().ok()?,
    };
    Some((setup, tab))
}
