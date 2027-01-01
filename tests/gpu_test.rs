//! Runs the real GPU test for a moment. Needs any Vulkan driver, also a software one is fine.
//! Without Vulkan these tests pass without doing anything and say so.

use std::time::Duration;
use throttle::tune::logic::Load;
use throttle::tune::stress::{Card, Failure, Report, run};

fn quick(load: Load, sabotage: bool) -> Option<Report> {
    match run(Card::Any, load, Duration::from_millis(1500), sabotage) {
        Ok(r) => Some(r),
        Err(Failure::CanNotRun(why)) => {
            println!("skipped: {why}");
            None
        }
        Err(Failure::Lost) => panic!("the driver gave up"),
    }
}

#[test]
fn a_healthy_gpu_makes_no_mistakes() {
    let Some(r) = quick(Load::Both, false) else { return };
    println!("{r:?}");
    assert_eq!(r.errors, 0);
    assert!(r.core > 0.0 && r.mem > 0.0);
}

#[test]
fn one_wrong_bit_is_noticed() {
    for load in [Load::Core, Load::Mem] {
        let Some(r) = quick(load, true) else { return };
        assert!(r.errors > 0, "{load:?}");
    }
}

#[test]
fn a_card_that_is_not_there_is_reported() {
    let card = Card::Pci { vendor: 0xFFFF, device: 0xFFFF };
    let r = run(card, Load::Core, Duration::from_millis(10), false);
    assert!(matches!(r, Err(Failure::CanNotRun(_))), "{r:?}");
}
