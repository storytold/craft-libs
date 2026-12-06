//! Lists what the first haptic mouse can do, then plays each waveform it lists, a softer pulse,
//! a repeated one and a stopped one, naming each as it plays.
//!
//! `cargo run -p craft-haptics --example probe` on Windows with a haptic mouse.

use craft_haptics::{Haptics, Pulse, Waveform, setting};
use std::thread::sleep;
use std::time::{Duration, Instant};

const GAP: Duration = Duration::from_millis(1500);

fn main() {
    let windows = setting::read();
    println!("Windows haptic signals: {}, intensity {:.0}%", if windows.enabled { "on" } else { "off" }, windows.strength * 100.0);
    let haptics = Haptics::start();
    let asked = Instant::now();
    let capabilities = loop {
        if let Some(capabilities) = haptics.capabilities() {
            break capabilities;
        }
        if asked.elapsed() > Duration::from_secs(5) {
            println!("No haptic mouse found (this works on Windows only).");
            return;
        }
        sleep(Duration::from_millis(100));
    };
    println!(
        "{} waveforms; repeats by itself: {}; longest period: {:?}; intensity levels: {}",
        capabilities.waveforms.len(),
        capabilities.max_repeats,
        capabilities.max_period,
        capabilities.intensity_levels
    );

    for (waveform, length) in &capabilities.waveforms {
        println!("{:>10} ({:#06x}), length {:?}", waveform.name(), waveform.usage(), length);
        haptics.play(*waveform);
        sleep(GAP);
    }

    // Step when the mouse lists it, as the guide asks of every mouse; else the first it lists.
    let Some(demo) = Some(Waveform::Step).filter(|w| capabilities.supports(*w)).or_else(|| capabilities.waveforms.first().map(|(w, _)| *w)) else {
        println!("The mouse lists no waveform to demonstrate strength, repeats or stop with.");
        return;
    };
    let name = demo.name();

    println!("{name} at half strength");
    haptics.play(Pulse::new(demo).strength(0.5));
    sleep(GAP);

    println!("{name}, then 3 repeats 250 ms apart");
    haptics.play(Pulse::new(demo).repeat(3, Duration::from_millis(250)));
    sleep(GAP * 2);

    println!("{name} repeating every 300 ms, stopped after 1 s");
    haptics.play(Pulse::new(demo).repeat(20, Duration::from_millis(300)));
    sleep(Duration::from_secs(1));
    haptics.stop();
    sleep(GAP);
}
