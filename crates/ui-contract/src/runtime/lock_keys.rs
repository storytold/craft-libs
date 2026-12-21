//! The state of the lock keys, read from the platform once per pass.
//!
//! The key events carry presses, not whether a lock is on. `craft_window::caps_lock` is the platform query; this
//! service asks it once in a pass, so everything in the pass reads the same answer. Injected input can hold the lock
//! on or off in place of the platform (`WindowHost::set_caps_lock`).

use crate::runtime::inputs::Input;
use crate::runtime::memory::{global, with_session};
use crate::runtime::windows::WindowHost;
use egui::Context;

#[derive(Clone, Default)]
struct Reading {
    pass: Option<u64>,
    caps: bool,
}

/// Whether Caps Lock is on in this pass: the state injected input holds, else the platform's.
#[doc(hidden)]
pub fn caps_lock(ctx: &Context) -> bool {
    let on = caps_on(ctx);
    crate::runtime::replay::note_input(ctx, if on { Input::CapsOn } else { Input::CapsOff });
    on
}

/// `caps_lock` without noting the read.
pub(crate) fn caps_on(ctx: &Context) -> bool {
    if let Some(on) = crate::runtime::egui::injected::caps_lock(ctx) {
        return on;
    }
    let pass = ctx.cumulative_pass_nr();
    with_session(ctx, global("craft-ui lock keys", ()), |reading: &mut Reading| {
        if reading.pass != Some(pass) {
            *reading = Reading { pass: Some(pass), caps: craft_window::caps_lock(WindowHost::of(ctx).shell().backend) };
        }
        reading.caps
    })
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod tests {
    use super::{Reading, WindowHost, caps_lock, global};
    use crate::contract::MemoView;
    use crate::runtime::memory::MemoryStage;
    use crate::testing::{Frames, MemoRun, last_pass_memo_runs, trial};

    #[trial]
    fn memoized_key_readers_leave_caps_lock_unqueried() {
        let mut frames = Frames::new();
        for _ in 0..3 {
            frames.frame(vec![], |ui| {
                MemoView::new("key reader", (), |_, ui| crate::runtime::keys::keyed(ui.ctx())).show(ui);
            });
        }
        assert!(last_pass_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed));
        let reading = MemoryStage::peek_session::<Reading>(&frames.ctx, global("craft-ui lock keys", ()));
        assert!(reading.pass.is_none(), "neither recording nor replaying needs the platform lock state");
    }

    #[trial]
    fn nested_lock_readers_replay_until_the_lock_changes() {
        let mut frames = Frames::new();
        let host = WindowHost::of(&frames.ctx);
        for on in [false, true, false] {
            host.set_caps_lock(Some(on));
            for _ in 0..3 {
                frames.frame(vec![], |ui| {
                    let lock = MemoView::new("outer", (), |_, ui| MemoView::new("inner", (), |_, ui| caps_lock(ui.ctx())).show(ui)).show(ui);
                    assert_eq!(lock.flatten(), Some(on));
                });
            }
            assert!(last_pass_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed));
        }
    }
}
