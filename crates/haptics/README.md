craft-haptics
=============

Short pulses on a haptic mouse: a sharp tap when something snaps to a guide, a soft one at a
limit, a rising pattern when an action succeeds and a falling one when it fails.

On Windows 11 a haptic mouse appears as a standard HID Simple Haptic Controller (Haptics page
`0x0E`). The crate opens that collection with hidapi's pure-Rust backend and writes the Manual
Trigger report itself, with no vendor SDK or service, and honors the user's Windows "Haptic signals"
switch and intensity. A mouse behind a Logitech receiver is woken with a HID++ ping first. Elsewhere
every call is a no-op.

- `Waveform`: the ten standard waveforms a mouse can list (Click, Press, Release, Hover, Success,
  Error, Collide, Align, Step, Grow), plus `Other(usage)` for a vendor's own.
- `Pulse`: a waveform with a strength (a share of the user's Windows intensity) and repeats. A
  mouse that repeats by itself gets one trigger; on any other the crate triggers each repeat.
- `Haptics::stop` ends what is playing, repeats included.
- `Haptics::capabilities` lists the waveforms the mouse supports with their lengths, its repeat
  limits and its intensity steps, so an app can pick another waveform.

`Haptics::play` never blocks and never fails: the HID writes run on a thread of their own, and a
missing or sleeping device, or a waveform it doesn't list, just means no pulse. `set_enabled` is the
app's own on/off switch; `start_enabled(false)` starts with it off and leaves the mouse alone.

```no_run
use craft_haptics::{Haptics, Pulse, Waveform};
use std::time::Duration;

// Once, kept for the life of the app.
let haptics = Haptics::start();

// When something snaps to a guide:
fn on_snap(haptics: &Haptics) {
    haptics.play(Waveform::Align);
}

// When the pointer steps across marks, softer and repeated:
fn on_steps(haptics: &Haptics) {
    haptics.play(Pulse::new(Waveform::Step).strength(0.5).repeat(2, Duration::from_millis(150)));
}
```

Pulses sent faster than the mouse plays them don't queue up: only the newest still waiting is
played.

`cargo run -p craft-haptics --example probe` lists what the connected mouse can do and plays each
waveform in turn.

Continuous waveforms (buzz, rumble and the pen inking textures) are not offered: Microsoft's input
haptics guide rules them out on mice, and Windows keeps pen devices to itself.
