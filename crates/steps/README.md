# Craft Steps

`craft-steps` holds the rhythm logic of a step sequencer row, for SoundCraft and LoopCraft. It has no UI, no audio, no I/O and no dependencies.

- **Rows** (`Row`, `Step`): a row has its own length and `Direction` (forward, reverse, ping-pong, random, shuffle). Each step has a velocity, a chance in percent and 1 to 4 hits (`MAX_RATCHET`).
- **Fills** (`euclid`): a number of hits spread as evenly as possible over a number of steps, with rotation.
- **Swing** (`Swing`): the app says how many ticks 100 % delays every second step.
- **Placing notes**: `Row::step_hits` gives the hits of one step without allocating, for playback. `bake` gives the same hits for a range of steps, for writing notes into a clip.

Chance, random and shuffle take a seed: the same seed gives the same result, in any call order.

Ticks have no fixed resolution: the app passes the length of a step in its own ticks. The swing delay is a whole number of them, so an app that delays by fractions of a tick asks in finer ones: LoopCraft, with 24 ticks a step, can pass 24,000 a step with a `max_delay` of 8,000 and divide by 1,000.

```rust
use craft_steps::{Direction, Row, Swing, bake};

// Three hits spread over eight steps of 240 ticks.
let mut row = Row::new(0, 8, Direction::Forward);
row.apply_euclid(3, 8, 0);

let starts: Vec<u64> = bake(&row, 8, 240, 0, Swing::default()).map(|(tick, _)| tick).collect();
assert_eq!(starts, [0, 720, 1440]);
```

The app limits the row length it reads from a file: a row allocates one cell per step.
