# Tab content entry

`tabs::ContentEntry` shares the directional content transition from
[WordCraft #3781](https://github.com/storytold/wordcraft/pull/3781). It tracks one region's selected
tab, stable identity, order and entry clock without retaining or rendering application content.

```rust
use craft_behavior::{MotionKind, Playback};

// The motion table (13.2) decides what each kind does at this level: Reduced snaps
// travel and keeps fades; Off snaps both. Durations and distance come from the tokens.
let policy = cx.env.motion();
let fades = policy.mode.playback(MotionKind::Fade) == Playback::Run;
let slides = policy.mode.playback(MotionKind::Travel) == Playback::Run;
let seconds = policy.tokens.r#move.millis as f32 / 1000.0;
let frame = entry.update(selected_id, tab_index, now, seconds, fades);
let travel = if slides { policy.tokens.slide as f32 } else { 0.0 };
let offset = egui::vec2(f32::from(frame.direction) * (1.0 - frame.progress) * travel, 0.0);
let opacity = if fades { 0.2 + 0.8 * frame.progress } else { 1.0 };
// Apply offset and opacity to the caller's clipped child UI containing the new page.
if frame.moving { craft_ui::runtime::frame::request_repaint(ui.ctx()); }
```

Initial appearance, same-index page replacement, motion-off (`fades` false), invalid parameters and backwards
clocks settle immediately. Rapid selection changes restart the new page's entry. Reordering the
same page does not start another animation. Host-owned layout decides direction for RTL strips.
The host keeps focus and command policy, disabled state, clipping and page contents, and decides
whether input should be suppressed during entry. A fading page is not automatically disabled.
