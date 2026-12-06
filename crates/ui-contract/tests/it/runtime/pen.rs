//! The pen feed: the tablet's readings pair with the pointer moves of the pass that carries them.

use craft_behavior::{PointerEvent, PointerKind, PointerSample};
use craft_ui::runtime::frame;
use craft_ui::runtime::pen::PenSource;
use craft_ui::runtime::pointer::with_pass_pointer;
use craft_ui::testing::pointer::{self, moved};
use craft_ui::testing::{Frames, install_spec, trial};
use egui::{Event, Pos2, ViewportId};
use std::cell::RefCell;

/// The pressure each pointer move of the running pass carries.
fn move_pressures(ctx: &egui::Context) -> Vec<Option<f32>> {
    with_pass_pointer(ctx, |pass| {
        pass.events
            .iter()
            .filter_map(|event| match event {
                PointerEvent::Moved { sample, .. } => Some(sample.map(|sample| sample.pressure)),
                _ => None,
            })
            .collect()
    })
}

/// Queues one tablet reading per pressure, in order.
fn queue(pen: &PenSource, pressures: &[f32]) {
    for &pressure in pressures {
        pen.set(Some(PointerSample::new(pressure)));
    }
}

fn two_moves() -> Vec<Event> {
    vec![moved(Pos2::new(10.0, 10.0)), moved(Pos2::new(20.0, 10.0))]
}

#[trial]
fn pen_readings_wait_for_the_pass_that_carries_the_moves() {
    let pen = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(pen.clone())).expect("the runtime installs once");
    frames.idle(2, |_| {});
    let seen = RefCell::new(Vec::new());
    let mut record = |ui: &mut egui::Ui| seen.borrow_mut().push(move_pressures(ui.ctx()));

    // A pass with no pointer event, of this window or of another, leaves the readings for the moves.
    queue(&pen, &[0.25, 0.5, 0.75, 1.0]);
    frames.idle(1, |_| {});
    frames.frame_in_viewport(ViewportId::from_hash_of("pen child window"), Vec::new(), |_| {});
    frames.frame(two_moves(), &mut record);
    assert_eq!(seen.take(), [vec![Some(0.5), Some(1.0)]], "the readings spread over the moves, the last move taking the latest");

    // A pass the frame reruns gets no events of its own: readings that arrive during the frame wait for the next moves.
    let mut reran = false;
    let passes = frames.frame(two_moves(), |ui| {
        if !reran && frame::discardable(ui.ctx()) {
            reran = true;
            queue(&pen, &[0.25, 0.5]);
            frame::discard_pass(ui.ctx(), "pen trial: a rerun pass");
        }
    });
    assert_eq!(passes, 2, "the frame reran its pass");
    frames.frame(two_moves(), &mut record);
    assert_eq!(seen.take(), [vec![Some(0.25), Some(0.5)]], "the readings that arrived during the rerun frame pair with the next moves");
}

/// The pressure of the running pass's pointer as a whole, and whether it reads as a pen.
fn pass_pressure(ctx: &egui::Context) -> (Option<f32>, bool) {
    with_pass_pointer(ctx, |pass| {
        pass.frame.as_ref().map_or((None, false), |frame| (frame.sample.map(|sample| sample.pressure), frame.kind == PointerKind::Pen))
    })
}

#[trial]
fn as_many_moves_as_readings_take_one_each_and_a_lifted_tap_keeps_its_contact_pressure() {
    let pen = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(pen.clone())).expect("the runtime installs once");
    frames.idle(2, |_| {});
    let at = Pos2::new(10.0, 10.0);
    let seen = RefCell::new(Vec::new());

    queue(&pen, &[0.2]);
    frames.frame(vec![moved(at)], |_| {});
    queue(&pen, &[0.4, 0.6, 0.8]);
    let three = [20.0, 30.0, 40.0].map(|x| moved(Pos2::new(x, 10.0))).to_vec();
    frames.frame(three, |ui| seen.borrow_mut().push(move_pressures(ui.ctx())));
    assert_eq!(seen.take(), [vec![Some(0.4), Some(0.6), Some(0.8)]], "each move takes its own reading");

    // A tap shorter than a pass: the pen touched, reported pressure 0 as it lifted and left before the pass ran.
    let taps = RefCell::new(Vec::new());
    queue(&pen, &[0.0, 0.6, 0.0]);
    pen.set(None);
    frames.frame(vec![pointer::press(at), pointer::release(at)], |ui| taps.borrow_mut().push(pass_pressure(ui.ctx())));
    assert_eq!(taps.take(), [(Some(0.6), true)], "the tap is the pen's, at its contact pressure");
}

#[trial]
fn verified_pointer_kind_does_not_infer_a_mouse_from_absent_pen_data() {
    let pen = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(pen.clone())).expect("the runtime installs once");
    frames.idle(2, |_| {});
    let seen = RefCell::new(Vec::new());
    let mut record = |ui: &mut egui::Ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            let frame = pass.frame.as_ref().expect("pointer frame");
            seen.borrow_mut().push((frame.kind, frame.verified_kind));
        });
    };
    frames.frame(two_moves(), &mut record);
    pen.set_with_verified_kind(None, Some(PointerKind::Mouse));
    frames.frame(two_moves(), &mut record);
    frames.frame(two_moves(), &mut record);
    // A proximity exit, unavailable hook or old producer says nothing about the next device.
    pen.set(None);
    frames.frame(two_moves(), &mut record);
    assert_eq!(
        seen.take(),
        [(PointerKind::Mouse, None), (PointerKind::Mouse, Some(PointerKind::Mouse)), (PointerKind::Mouse, None), (PointerKind::Mouse, None)]
    );
}

#[trial]
fn a_known_pen_with_no_barrel_rotation_keeps_zero_and_a_lift_retains_the_legacy_sample() {
    let pen = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(pen.clone())).expect("the runtime installs once");
    frames.idle(2, |_| {});
    pen.set(Some(PointerSample::new(1.0)));
    let at = Pos2::new(10.0, 10.0);
    let seen = RefCell::new(Vec::new());
    frames.frame(vec![pointer::press(at), pointer::release(at)], |ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            let frame = pass.frame.as_ref().expect("pointer frame");
            seen.borrow_mut().push((frame.verified_kind, frame.sample.map(|sample| sample.rotation)));
        });
    });
    assert_eq!(seen.take(), [(Some(PointerKind::Pen), Some(0.0))]);
    pen.set(Some(PointerSample::new(1.0)));
    pen.set(None);
    frames.frame(vec![pointer::press(at), pointer::release(at)], |ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            let frame = pass.frame.as_ref().unwrap();
            assert_eq!(frame.kind, PointerKind::Pen, "the legacy lifted-tap routing is unchanged");
            assert_eq!(frame.verified_kind, None, "a clear is not a positively identified device event");
            assert_eq!(frame.sample.unwrap().rotation, 0.0);
        });
    });
}

#[trial]
fn mixed_or_unknown_pointer_origins_never_reclassify_a_batch_as_mouse() {
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    for pair in [
        [None, Some(PointerKind::Mouse)],
        [Some(PointerKind::Mouse), None],
        [Some(PointerKind::Pen), Some(PointerKind::Mouse)],
        [Some(PointerKind::Mouse), Some(PointerKind::Pen)],
    ] {
        for kind in pair {
            source.set_with_verified_kind(None, kind);
        }
        frames.frame(two_moves(), |ui| {
            with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, None));
        });
    }
    for _ in 0..2 {
        source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    }
    frames.frame(two_moves(), |ui| {
        with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Mouse)));
    });
}

#[trial]
fn injected_legacy_pointer_input_does_not_borrow_a_physical_mouse_origin() {
    use craft_behavior::PointerButton;
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    let host = WindowHost::of(&frames.ctx);
    host.inject_pointer(ViewportId::ROOT, InjectedPointer::down(PointerButton::Primary, Pos2::new(10.0, 10.0), Mods::NONE, None));
    let seen = RefCell::new(Vec::new());
    frames.idle(4, |ui| {
        if WindowHost::of(ui.ctx()).injected_pass() {
            with_pass_pointer(ui.ctx(), |pass| seen.borrow_mut().push(pass.frame.as_ref().unwrap().verified_kind));
        }
    });
    assert!(!seen.borrow().is_empty(), "the real injected lane ran");
    assert!(seen.borrow().iter().all(Option::is_none));
}
