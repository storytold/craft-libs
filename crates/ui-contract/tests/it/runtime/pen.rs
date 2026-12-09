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

/// The target reading owns availability, while pressure and numeric rotation keep their interpolation.
#[trial]
fn paired_moves_keep_target_rotation_availability_and_existing_numeric_axes() {
    for available in [Some(false), None, Some(true)] {
        let pen = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(pen.clone())).expect("the runtime installs once");
        frames.idle(2, |_| {});
        let measured = PointerSample::new(0.2).with_rotation(Some(1.0));
        pen.set(Some(measured));
        frames.frame(vec![moved(Pos2::new(10.0, 10.0))], |_| {});
        let mut next = PointerSample::new(0.6);
        next.rotation_available = available;
        pen.set(Some(next));
        let moves = [20.0, 30.0, 40.0, 50.0].map(|x| moved(Pos2::new(x, 10.0))).to_vec();
        frames.frame(moves, |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                let samples: Vec<_> = pass
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        PointerEvent::Moved { sample, .. } => *sample,
                        _ => None,
                    })
                    .collect();
                assert_eq!(samples.len(), 4, "each public move carries a paired reading");
                let quarter = samples.first().expect("first move");
                assert_eq!(quarter.rotation_available, available);
                assert!((quarter.rotation - 0.75).abs() < 1e-6, "numeric interpolation stays unchanged");
                assert!((quarter.pressure - 0.3).abs() < 1e-6);
                assert_eq!(samples.last().expect("last move").rotation_available, available);
            });
        });
        pen.set(Some(PointerSample::new(0.6).with_rotation(Some(0.0))));
        frames.frame(vec![moved(Pos2::new(60.0, 10.0))], |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                let sample = pass
                    .events
                    .iter()
                    .find_map(|event| match event {
                        PointerEvent::Moved { sample, .. } => *sample,
                        _ => None,
                    })
                    .expect("zero reading reaches the public move");
                assert_eq!((sample.rotation, sample.rotation_available), (0.0, Some(true)));
            });
        });
    }
}

/// A touch event at `x` of contact `id`, with `force`.
fn touch(id: u64, phase: egui::TouchPhase, x: f32, force: Option<f32>) -> Event {
    Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: Pos2::new(x, 10.0), force }
}

#[trial]
fn a_pen_contact_without_a_force_keeps_its_last_one_and_a_finger_without_force_sensing_stays_at_none_also_after_a_pen() {
    use egui::TouchPhase::{End, Move, Start};
    let mut frames = Frames::new();
    frames.idle(2, |_| {});
    let seen = RefCell::new(Vec::new());
    let moves = |frames: &mut Frames, events: Vec<Event>| {
        frames.frame(events, |ui| seen.borrow_mut().push(move_pressures(ui.ctx())));
        seen.take().concat()
    };
    let at = |x: f32| Pos2::new(x, 10.0);

    // A finger on a screen that senses no force: its moves carry none, so they paint as a mouse does.
    assert_eq!(moves(&mut frames, vec![touch(1, Start, 10.0, None), moved(at(10.0)), pointer::press(at(10.0))]), [None]);
    assert_eq!(moves(&mut frames, vec![touch(1, Move, 20.0, None), moved(at(20.0))]), [None]);
    frames.frame(vec![touch(1, End, 20.0, None), pointer::release(at(20.0))], |_| {});

    // A pen stroke whose last moves read pressure 0, which Windows reports as no force: they keep the pressure the pen
    // left with, never full pressure, and so does the release.
    assert_eq!(moves(&mut frames, vec![touch(2, Start, 10.0, Some(0.6)), moved(at(10.0)), pointer::press(at(10.0))]), [Some(0.6)]);
    assert_eq!(moves(&mut frames, vec![touch(2, Move, 20.0, Some(0.3)), moved(at(20.0))]), [Some(0.3)]);
    assert_eq!(moves(&mut frames, vec![touch(2, Move, 30.0, None), moved(at(30.0))]), [Some(0.3)], "a lifting move keeps the last force");
    let released = RefCell::new(Vec::new());
    frames.frame(vec![touch(2, End, 30.0, None), pointer::release(at(30.0))], |ui| released.borrow_mut().push(pass_pressure(ui.ctx()).0));
    assert_eq!(released.take(), [Some(0.3)], "the release keeps it too");

    // A pen tap lighter than the pen's first pressure level reports no force at all: pressure 0, not a mouse click's.
    // So does that of a pen known only by its hover, which a finger never makes.
    assert_eq!(moves(&mut frames, vec![touch(2, Start, 40.0, None), moved(at(40.0)), pointer::press(at(40.0))]), [Some(0.0)]);
    frames.frame(vec![touch(2, End, 40.0, None), pointer::release(at(40.0))], |_| {});
    frames.frame(vec![touch(3, Move, 50.0, None)], |_| {});
    assert_eq!(moves(&mut frames, vec![touch(3, Start, 50.0, None), moved(at(50.0)), pointer::press(at(50.0))]), [Some(0.0)]);
    frames.frame(vec![touch(3, End, 50.0, None), pointer::release(at(50.0))], |_| {});

    // A finger after the pens still paints as a mouse does: the pens' history is theirs.
    assert_eq!(moves(&mut frames, vec![touch(4, Start, 60.0, None), moved(at(60.0)), pointer::press(at(60.0))]), [None]);
    assert_eq!(moves(&mut frames, vec![touch(4, Move, 70.0, None), moved(at(70.0))]), [None]);
    frames.frame(vec![touch(4, End, 70.0, None), pointer::release(at(70.0))], |_| {});
}

#[trial]
<<<<<<< HEAD
fn a_touchs_force_reaches_the_tool_and_an_unforced_end_keeps_it() {
    use egui::TouchPhase::{End, Move, Start};
    let mut frames = Frames::new();
    frames.idle(2, |_| {});
    let at = |x: f32| Pos2::new(x, 10.0);
    // The pressure of the frame's first pass, the one its events go to: of the pointer as a whole and of each move.
    // No sample is a mouse's, which a tool paints at full pressure.
    let read = |frames: &mut Frames, events: Vec<Event>| {
        let seen = RefCell::new(Vec::new());
        frames.frame(events, |ui| seen.borrow_mut().push((pass_pressure(ui.ctx()).0, move_pressures(ui.ctx()))));
        seen.take().into_iter().next().expect("the frame ran a pass")
    };

    // A light tap whose contact starts and ends within one frame, the end reporting no force: the press keeps the
    // contact's force.
    let tap = read(
        &mut frames,
        vec![touch(1, Start, 10.0, Some(0.2)), moved(at(10.0)), pointer::press(at(10.0)), touch(1, End, 10.0, None), pointer::release(at(10.0))],
    );
    assert_eq!(tap, (Some(0.2), vec![Some(0.2)]), "the tap keeps its contact's force");

    // A second button's press mid-stroke keeps the force, here of a contact whose press frame already held an unforced
    // move.
    let press = read(&mut frames, vec![touch(2, Start, 20.0, Some(0.2)), touch(2, Move, 20.0, None), moved(at(20.0)), pointer::press(at(20.0))]);
    assert_eq!(press, (Some(0.2), vec![Some(0.2)]), "the press frame's unforced move keeps the force");
    let second = read(&mut frames, vec![touch(2, Move, 30.0, None), moved(at(30.0)), pointer::secondary(at(30.0), true)]);
    assert_eq!(second, (Some(0.2), vec![Some(0.2)]), "a second button mid-stroke keeps the force");
    frames.frame(vec![pointer::secondary(at(30.0), false)], |_| {});
    frames.frame(vec![touch(2, End, 30.0, None), pointer::release(at(30.0))], |_| {});

    // A move of a contact that already ended lends it no force.
    let ended = read(&mut frames, vec![touch(3, End, 40.0, Some(0.2)), touch(3, Move, 40.0, None), moved(at(40.0)), pointer::press(at(40.0))]);
    assert_eq!(ended, (None, vec![None]), "an ended contact's force does not reach a later move");
    frames.frame(vec![pointer::release(at(40.0))], |_| {});

    // The mouse after the pens carries no sample.
    let mouse = read(&mut frames, vec![moved(at(60.0)), pointer::press(at(60.0))]);
    assert_eq!(mouse, (None, vec![None]), "a mouse after a pen reads full pressure");
    let drag = read(&mut frames, vec![moved(at(70.0))]);
    assert_eq!(drag.1, vec![None], "the mouse's drag reads full pressure");
    frames.frame(vec![pointer::release(at(70.0))], |_| {});
=======
fn a_finger_on_another_device_with_a_pens_touch_id_stays_at_no_force() {
    use egui::TouchPhase::{End, Start};
    let mut frames = Frames::new();
    frames.idle(2, |_| {});
    let seen = RefCell::new(Vec::new());
    let at = |x: f32| Pos2::new(x, 10.0);
    let finger = |phase, x| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(2), phase, pos: at(x), force: None };

    // The pen on device 1 uses touch id 2.
    frames.frame(vec![touch(2, Start, 10.0, Some(0.6)), moved(at(10.0)), pointer::press(at(10.0))], |_| {});
    frames.frame(vec![touch(2, End, 10.0, None), pointer::release(at(10.0))], |_| {});

    // A finger on device 0 that the platform also gives touch id 2 senses no force.
    frames.frame(vec![finger(Start, 20.0), moved(at(20.0)), pointer::press(at(20.0))], |ui| seen.borrow_mut().push(move_pressures(ui.ctx())));
    assert_eq!(seen.take().concat(), [None], "the finger is not the pen of another device");
    frames.frame(vec![finger(End, 20.0), pointer::release(at(20.0))], |_| {});
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
}
