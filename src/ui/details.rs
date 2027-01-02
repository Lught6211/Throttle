//! The Details page: what works on this GPU, and the report.
//! The Help page: keys and how it all works.

use super::App;
use super::theme::{bold, dim, dot, line, look, small, title};
use crate::engine::View;
use crate::gpu::{OffsetRange, Support, all_cores};
use crate::{drivers, os, report};
use eframe::egui::{Grid, RichText, Ui};

impl App {
    pub(super) fn details_page(&mut self, ui: &mut Ui, view: &View) {
        let c = &view.controls;
        let offset = |r: &OffsetRange| format!("{} to {} MHz", r.min, r.max);
        title(ui, "What your GPU and driver allow");
        Grid::new("controls").num_columns(3).spacing([18.0, 10.0]).show(ui, |ui| {
            support(ui, "Power limit", &c.power, |r| {
                format!(
                    "{} to {} W, factory value {} W",
                    r.min_mw / 1000,
                    r.max_mw / 1000,
                    r.default_mw / 1000
                )
            });
            support(ui, "Core clock", &c.core, offset);
            support(ui, "Memory clock", &c.mem, offset);
            support(ui, "Fan speed", &c.fan, |r| {
                format!("{} to {} percent, fans: {}", r.min, r.max, r.count)
            });
            support(ui, "Clock limit", &c.cap, |r| format!("{} to {} MHz", r.min, r.max));
            support(ui, "Processor turbo", &c.turbo, |_| "on or off, for the whole PC".into());
            support(ui, "GPU voltage", &c.volt, |r| format!("{} to {} mV", r.min, r.max));
            support(ui, "Laptop GPU power", &c.boost, |b| match b {
                [true, true] => "already full".into(),
                _ => "can go up".into(),
            });
            support(ui, "Processor voltage", &c.cpu_volt, |_| "less than factory only".into());
        });
        ui.label(small(
            "Every change is read back. If it did not stick, it is undone and the control is switched off.",
        ));
        line(ui);

        title(ui, "Inside this PC");
        if let Some(i) = &view.info
            && let Some(on) = i.cores
        {
            match all_cores(&i.name) {
                Some(all) if all > on => {
                    ui.label(format!("{on} of {all} cores of this GPU are on"));
                    ui.label(small("NVIDIA sells the same chip in different models and turns a part of it off for the smaller ones. Throttle does not change that. It gets the most out of the cores you have."));
                }
                _ => {
                    ui.label(format!("This GPU has {on} cores"));
                }
            }
        }
        let cpu = &view.cpu;
        ui.label(super::home::chip_name(&cpu.name));
        if let Some(name) = &cpu.graphics {
            ui.label(format!(
                "{}, the small graphics chip in the processor",
                super::home::chip_name(name)
            ));
            ui.label(small("It shows the desktop and saves power on battery. There is no safe and official way to tune it, so Throttle leaves it alone."));
        }
        line(ui);

        title(ui, "Driver");
        ui.label(match view.resets {
            Some(0) => "The display driver did not have to restart this week. That is how it should be.".into(),
            Some(1) => "The display driver had to restart once this week.".into(),
            Some(n) => format!("The display driver had to restart {n} times this week. If that goes on, try another driver or turn the overclock off."),
            None => "This system does not tell how often the driver restarted.".to_owned(),
        });
        ui.label(small("Everything on this page is asked from the driver itself. After a driver update Throttle checks all of it again."));
        line(ui);

        title(ui, "Report");
        ui.label(dim(
            "Plain text for a forum post or a bug report. No serial numbers and no program names.",
        ));
        ui.horizontal(|ui| {
            if ui.button("Copy report").clicked() {
                ui.ctx().copy_text(report::build(view));
                self.copied = Some(std::time::Instant::now());
            }
            if self.copied.is_some_and(|t| t.elapsed().as_secs() < 3) {
                ui.label(RichText::new("Copied").color(look().good));
            }
        });
        line(ui);

        if self.memory.0.elapsed().as_secs() >= 2 {
            self.memory = (std::time::Instant::now(), super::memory_now());
        }
        ui.label(small(format!(
            "This window uses {} MB of RAM, like in Task Manager.",
            self.memory.1 >> 20
        )));
        ui.label(small(format!(
            "Throttle {} on {}. The built in driver list has {} entries.",
            env!("CARGO_PKG_VERSION"),
            self.windows.get_or_insert_with(os::system_name),
            drivers::all().len()
        )));
    }

    pub(super) fn help_page(&mut self, ui: &mut Ui) {
        title(ui, "How it works");
        for text in [
            "Speed up is the place to start. One button finds the best clocks and the lowest voltage for your own GPU and measures the difference. Below the result you always see the one thing that is worth doing next.",
            "Click a mode on Drive to turn it on. The first time you get a countdown. Press Keep if everything looks fine. If you do nothing, the old settings come back.",
            "Off on Drive means no mode. NVIDIA decides the clocks then, like without Throttle.",
            "Auto optimize runs a test on your GPU and goes up in small steps until it finds the limit. Then it takes a step back and puts the result into Gaming and Quiet.",
            "If heat holds the GPU back, Auto optimize also looks for the top speed that is fastest on a hot GPU. That can be a lower one.",
            "Boost, behind More, lists everything that holds your PC back, the worst first, and how to fix it step by step.",
            "Games can tell you why your GPU is not full. Press Watch my games, play for a minute and look there again. If the GPU waits for the processor, overclocking does nothing, and the page shows what helps instead.",
            "Games tries different setups while you play and keeps what is really faster. On a laptop that includes a slower processor, because both chips share the same heat and watts. It also has the NVIDIA driver settings for that game.",
            "Fans gives you your own fan curve, a fixed speed or full speed. A hot chip always gets fast fans, no matter what you set.",
            "RAM, on the Boost page, shows who fills it up. Free RAM helps when it is almost full. With enough free RAM it changes nothing.",
            "Battery and power, on the Boost page, picks how much power the PC may use with the charger and on battery.",
            "Throttle counts frames once it has administrator rights. Just start a game and play. If it does not see your game, add it on the Games page. Look at Boost on a second screen, or after you played. Nothing shows up inside the game.",
            "While frames are counted, Boost also tells you after each game what held it back, and warns you if the same game gets slower over the weeks.",
            "Lab, in the Advanced view, has the stronger tools: undervolt, and more watts on HP laptops. Read the note there first.",
            "Tell it how a mode feels and it adjusts itself. Tune, in the Advanced view, lets you set every value by hand.",
            "The X only hides the window. Modes and fans go on, and the icon next to the clock brings the window back. Right click it for modes, fans, power and Exit.",
            "The watchdog is a second small process. It also puts the old settings back if this window crashes or freezes, or if the driver restarts.",
            "The dashed marks in the graph show when settings changed, so you can see what they did.",
        ] {
            ui.label(text);
        }
        line(ui);
        title(ui, "Keys");
        Grid::new("keys").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
            for (key, what) in [
                ("1 to 4", "Pick a mode"),
                ("Ctrl+Enter", "Apply, on the Tune page"),
                ("Ctrl+K", "Keep the new settings"),
                ("Esc", "Go back to the old settings during the countdown"),
                ("Ctrl+S", "Save the values, on the Tune page"),
                ("Left and Right", "Fine steps on a slider"),
                ("F1", "This page"),
            ] {
                ui.label(RichText::new(key).font(bold(13.5)).color(look().strong));
                ui.label(what);
                ui.end_row();
            }
        });
    }
}

fn support<T>(ui: &mut Ui, name: &str, s: &Support<T>, show: impl Fn(&T) -> String) {
    ui.horizontal(|ui| {
        dot(ui, if s.yes().is_some() { look().good } else { look().bad });
        ui.label(name);
    });
    match s {
        Support::Yes(t) => {
            ui.label(RichText::new("Works").color(look().good));
            ui.label(dim(show(t)));
        }
        Support::No(why) => {
            ui.label(RichText::new("Not available").color(look().bad));
            ui.label(dim(why));
        }
    }
    ui.end_row();
}
