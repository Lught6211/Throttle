//! The text behind "Copy report". No serial numbers and no program names in it.

use crate::engine::{Phase, View};
use crate::os;
use crate::{drivers, os::process::own_memory};

pub fn build(v: &View) -> String {
    let mut lines = vec![
        format!("Throttle {}", env!("CARGO_PKG_VERSION")),
        os::system_name(),
        format!("PC: {}", os::pc_model()),
        format!("App runs as administrator: {}", yes_no(os::is_admin())),
        format!("Watchdog running: {}", yes_no(v.watchdog_pid.is_some())),
    ];
    let m = own_memory();
    if let Some(t) = m.task_manager {
        lines.push(format!("App memory, same as Task Manager: {} MB", t >> 20));
    }
    lines.push(format!("App memory with shared parts: {} MB", m.in_ram >> 20));
    lines.push(String::new());

    match &v.info {
        Some(i) => {
            lines.push(format!("GPU: {}", i.name));
            lines.push(format!("Driver: {}", i.driver));
            for d in drivers::problems_with(&i.driver) {
                lines.push(format!("Known problem ({}): {} {}", d.level, d.problem, d.source));
            }
        }
        None => lines.push("GPU: none found".into()),
    }
    lines.push(format!("Processor: {}", v.cpu.name));
    if let Some(g) = &v.cpu.graphics {
        lines.push(format!("Built in graphics: {g}"));
    }
    if let Some(p) = &v.gpu_problem {
        lines.push(format!("GPU problem: {p}"));
    }
    lines.push(String::new());
    lines.push("Controls".into());
    lines.extend(v.controls.lines());
    lines.push(String::new());
    lines.push(format!("Current values: {}", v.now.describe()));
    lines.push(format!("Our change is on: {}", yes_no(v.on)));
    if let Phase::Waiting { .. } = v.phase {
        lines.push("A change is waiting for a confirm".into());
    }
    if let Some(l) = &v.leftover {
        lines.push(format!("Old values not put back yet: {}", l.old.describe()));
    }
    let plan = v.now.plan.as_deref().map_or("unknown", |id| v.plan_name(id));
    lines.push(format!("Windows power plan: {plan}"));

    let s = &v.stats;
    let show = |name: &str, value: Option<u64>, unit: &str| match value {
        Some(n) => format!("{name}: {n} {unit}"),
        None => format!("{name}: not available"),
    };
    lines.push(String::new());
    lines.push(show("Temperature", s.temp_c.map(u64::from), "C"));
    lines.push(show("Power draw", s.power_mw.map(|p| p as u64 / 1000), "W"));
    lines.push(show("Power limit now", s.limit_mw.map(|l| l.0 as u64 / 1000), "W"));
    lines.push(show("Normal power limit", s.limit_mw.map(|l| l.1 as u64 / 1000), "W"));
    lines.push(show("Core clock", s.core_mhz.map(u64::from), "MHz"));
    lines.push(show("Memory clock", s.mem_mhz.map(u64::from), "MHz"));
    lines.push(show("Load", s.load_pct.map(u64::from), "percent"));
    lines.push(show("Fan", s.fan_pct.map(u64::from), "percent"));
    lines.push(match &v.fans {
        None => "Fan control: not looked at yet, open the Fans page first".into(),
        Some(f) => format!(
            "Fan control: {:?}, turns {:?}, asked for {:?} percent or {:?} turns, follows: {:?}, order took {:?} ms, arrived after {:?} s, hottest chip {:?} C",
            f.can, f.rpm, f.percent, f.goal, f.answers, f.took_ms, f.arrived, f.temp
        ),
    });
    lines.push(show("VRAM used", s.vram_used.map(|b| b >> 20), "MB"));
    lines.push(show("VRAM total", s.vram_total.map(|b| b >> 20), "MB"));
    lines.push(String::new());
    lines.join("\r\n")
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}
