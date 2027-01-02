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
}

#[trial]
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
    for unknown in [false, true] {
        pen.set(Some(PointerSample::new(1.0)));
        if unknown {
            pen.set_with_verified_kind(None, None);
        }
        pen.set(None);
        frames.frame(vec![pointer::press(at), pointer::release(at)], |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                let frame = pass.frame.as_ref().unwrap();
                assert_eq!(frame.kind, PointerKind::Pen, "the legacy lifted-tap routing is unchanged");
                assert_eq!(frame.verified_kind, (!unknown).then_some(PointerKind::Pen), "only an explicit unknown origin obscures the tap");
                assert_eq!(frame.sample.unwrap().rotation, 0.0);
            });
        });
    }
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

#[trial]
fn touch_channel_contacts_preserve_explicit_origins_and_keep_unknown_contacts_unknown() {
    for origin in [None, Some(PointerKind::Pen), Some(PointerKind::Touch), Some(PointerKind::Mouse)] {
        let source = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
        frames.idle(2, |_| {});
        source.set_with_verified_kind(None, origin);
        let seen = RefCell::new(Vec::new());
        frames.frame(vec![touch(1, egui::TouchPhase::Start, 10.0, Some(0.4)), moved(Pos2::new(10.0, 10.0))], |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                if pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })) {
                    let frame = pass.frame.as_ref().unwrap();
                    seen.borrow_mut().push((frame.verified_kind, frame.kind, frame.sample.map(|sample| sample.pressure)));
                }
            });
        });
        assert_eq!(&*seen.borrow(), &[(origin, PointerKind::Touch, Some(0.4))], "verified origin {origin:?}; legacy kind/pressure stay unchanged");
    }
}

std::thread_local! {
    static MEMO_ORIGINS: RefCell<Vec<Option<PointerKind>>> = const { RefCell::new(Vec::new()) };
}

#[derive(craft_ui::contract::MemoProps)]
struct OriginReader;

fn record_memo_origin(_: &mut OriginReader, ui: &mut egui::Ui) {
    use craft_ui::contract::{Props as _, Show as _};
    use craft_ui_test_kit::contract::{Probe, Seen};
    // The audit may execute a replay to compare its output. Count only actual runs, as the framework does.
    let origin = craft_ui::runtime::pointer::frame(ui.ctx()).verified_kind;
    if !craft_ui::testing::in_audit_run(ui.ctx()) {
        MEMO_ORIGINS.with(|seen| seen.borrow_mut().push(origin));
    }
    let seen = RefCell::new(Seen::default());
    Probe::new(&seen).id_salt("origin-content").show(ui);
}

fn origin_memo_runs(frames: &Frames) -> Vec<craft_ui::testing::MemoRun> {
    craft_ui::testing::last_frame_memo_runs(&frames.ctx)
        .into_iter()
        .filter(|(name, _, _)| name.ends_with("::OriginReader"))
        .map(|(_, _, run)| run)
        .collect()
}

#[trial]
fn clearing_a_verified_origin_invalidates_its_memoized_reader_once() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::MemoRun;
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    MEMO_ORIGINS.with(|seen| seen.borrow_mut().clear());
    let room = egui::Rect::from_min_size(Pos2::new(100.0, 100.0), egui::vec2(200.0, 40.0));
    let at = Pos2::new(10.0, 10.0);
    assert!(!room.contains(at), "pointer input stays outside the memoized content");
    let show = |ui: &mut egui::Ui| {
        craft_ui::testing::layout::in_region(ui, room, |ui| {
            MemoView::new("origin-reader", OriginReader, record_memo_origin).show(ui);
        });
    };
    frames.idle(3, show);
    frames.frame(vec![moved(at)], show);
    frames.idle(2, show);
    let runs = origin_memo_runs(&frames);
    assert!(!runs.is_empty() && runs.iter().all(|run| *run == MemoRun::Replayed), "the fixture replays before origin changes: {runs:?}");

    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    frames.frame(vec![moved(at)], show);
    assert!(origin_memo_runs(&frames).contains(&MemoRun::Ran), "a verified origin runs the reader at the same pointer position");
    MEMO_ORIGINS.with(|seen| assert_eq!(seen.borrow().last(), Some(&Some(PointerKind::Mouse)), "the memoized reader saw the verified frame"));
    frames.frame(vec![], show);
    assert!(origin_memo_runs(&frames).contains(&MemoRun::Ran), "clearing origin invalidates the reader instead of auditing a stale replay");
    MEMO_ORIGINS.with(|seen| assert_eq!(seen.borrow().last(), Some(&None), "clearing origin must not replay the verified frame"));
    frames.idle(2, show);
    let settled = MEMO_ORIGINS.with(|seen| seen.borrow().len());
    for _ in 0..3 {
        frames.frame(vec![], show);
        let runs = origin_memo_runs(&frames);
        assert!(!runs.is_empty() && runs.iter().all(|run| *run == MemoRun::Replayed), "unchanged unknown origin replays: {runs:?}");
    }
    MEMO_ORIGINS.with(|seen| assert_eq!(seen.borrow().len(), settled, "unchanged unknown origin keeps replaying"));
}

#[trial]
fn a_producer_update_after_a_pointer_pass_keeps_its_origin_for_the_next_pass() {
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    source.set(Some(PointerSample::new(0.6)));
    let updated = std::cell::Cell::new(false);
    frames.frame(vec![moved(Pos2::new(10.0, 10.0))], |ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            if !updated.get() && pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })) {
                let frame = pass.frame.as_ref().unwrap();
                assert_eq!(frame.verified_kind, Some(PointerKind::Pen));
                assert_eq!(frame.sample.map(|sample| sample.pressure), Some(0.6));
                source.set_with_verified_kind(None, Some(PointerKind::Mouse));
                updated.set(true);
            }
        });
    });
    assert!(updated.get(), "the producer wrote after the pen's actual pointer pass");
    let seen = RefCell::new(Vec::new());
    frames.frame(vec![moved(Pos2::new(20.0, 10.0))], |ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            if pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })) {
                let frame = pass.frame.as_ref().unwrap();
                seen.borrow_mut().push((frame.verified_kind, frame.sample));
            }
        });
    });
    assert_eq!(&*seen.borrow(), &[(Some(PointerKind::Mouse), None)]);
}

#[trial]
fn injected_legacy_moves_leave_the_physical_origin_for_its_pointer_pass() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    for origin in [None, Some(PointerKind::Mouse), Some(PointerKind::Pen), Some(PointerKind::Touch)] {
        let source = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
        frames.idle(2, |_| {});
        source.set_with_verified_kind(None, origin);
        let host = WindowHost::of(&frames.ctx);
        host.inject_pointer(ViewportId::ROOT, InjectedPointer::move_to(Pos2::new(10.0, 10.0), Mods::NONE, None));
        let injected = RefCell::new(Vec::new());
        frames.idle(4, |ui| {
            if WindowHost::of(ui.ctx()).injected_pass() {
                with_pass_pointer(ui.ctx(), |pass| injected.borrow_mut().push(pass.frame.as_ref().unwrap().verified_kind));
            }
        });
        assert!(!injected.borrow().is_empty(), "the actual injected lane ran");
        assert!(injected.borrow().iter().all(Option::is_none), "injected legacy input remains unverified");
        let physical = RefCell::new(Vec::new());
        frames.frame(two_moves(), |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                if pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })) {
                    physical.borrow_mut().push(pass.frame.as_ref().unwrap().verified_kind);
                }
            });
        });
        assert_eq!(&*physical.borrow(), &[origin], "the physical batch retains its {origin:?} origin");
        frames.frame(two_moves(), |ui| {
            with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, None, "the origin is consumed once"));
        });
    }
}

#[trial]
fn injected_legacy_moves_keep_lifted_pen_numbers_without_consuming_the_physical_batch() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    source.set(Some(PointerSample::new(0.7)));
    source.set(None);
    WindowHost::of(&frames.ctx).inject_pointer(ViewportId::ROOT, InjectedPointer::move_to(Pos2::new(10.0, 10.0), Mods::NONE, None));
    let injected = RefCell::new(Vec::new());
    frames.idle(4, |ui| {
        if WindowHost::of(ui.ctx()).injected_pass() {
            with_pass_pointer(ui.ctx(), |pass| {
                let frame = pass.frame.as_ref().unwrap();
                injected.borrow_mut().push((frame.kind, frame.verified_kind, frame.sample.map(|sample| sample.pressure)));
            });
        }
    });
    assert!(!injected.borrow().is_empty(), "the actual injected lane ran");
    assert!(injected.borrow().iter().all(|sample| *sample == (PointerKind::Pen, None, Some(0.7))), "legacy numeric routing remains intact");
    let physical = RefCell::new(Vec::new());
    frames.frame(two_moves(), |ui| physical.borrow_mut().extend(move_pressures(ui.ctx())));
    assert_eq!(&*physical.borrow(), &[Some(0.7), Some(0.7)], "the lifted contact is still paired with physical moves");
}

#[trial]
fn mixed_legacy_injected_and_physical_moves_consume_the_delivered_pen_batch() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    for deferred in [0, 1, 2] {
        let source = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
        frames.idle(2, |_| {});
        let physical = Pos2::new(10.0, 10.0);
        WindowHost::of(&frames.ctx).inject_pointer(ViewportId::ROOT, InjectedPointer::move_to(Pos2::new(20.0, 10.0), Mods::NONE, None));
        if deferred > 0 {
            let events = if deferred == 1 { vec![pointer::press(physical), moved(physical)] } else { vec![pointer::press(physical)] };
            frames.frame(events, |_| {});
        }
        source.set(Some(PointerSample::new(0.7)));
        source.set(None);
        let delivered = RefCell::new(Vec::new());
        let events = match deferred {
            0 => vec![moved(physical), pointer::release(physical)],
            1 => vec![],
            _ => vec![moved(Pos2::new(20.0, 10.0))],
        };
        frames.frame(events, |ui| {
            if WindowHost::of(ui.ctx()).injected_pass() {
                with_pass_pointer(ui.ctx(), |pass| {
                    if pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })) {
                        let frame = pass.frame.as_ref().unwrap();
                        delivered.borrow_mut().push((frame.kind, frame.verified_kind, frame.sample.map(|sample| sample.pressure)));
                    }
                });
            }
        });
        assert_eq!(&*delivered.borrow(), &[(PointerKind::Pen, None, Some(0.7))], "the mixed pass delivered the physical batch (deferred={deferred})");
        frames.idle(4, |_| {});
        let mouse = RefCell::new(Vec::new());
        frames.frame(vec![moved(Pos2::new(30.0, 10.0)), pointer::release(physical)], |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                let frame = pass.frame.as_ref().unwrap();
                mouse.borrow_mut().push((frame.kind, frame.verified_kind, frame.sample));
            });
        });
        assert_eq!(
            &*mouse.borrow(),
            &[(PointerKind::Mouse, None, None)],
            "the following mouse must not reuse the delivered contact (deferred={deferred})"
        );
    }
}

#[trial]
fn a_held_legacy_move_keeps_its_origin_and_tablet_batch_while_resting() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;
    for pen_reading in [false, true] {
        let source = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
        frames.idle(2, |_| {});
        frames.still_clock();
        let host = WindowHost::of(&frames.ctx);
        host.inject_move(ViewportId::ROOT, Pos2::new(20.0, 10.0), Mods::NONE, 1.0);
        host.inject_move(ViewportId::ROOT, Pos2::new(30.0, 10.0), Mods::NONE, 0.0);
        let physical = Pos2::new(10.0, 10.0);
        frames.frame(vec![pointer::press(physical)], |_| {});
        if pen_reading {
            source.set(Some(PointerSample::new(0.2)));
            source.set(Some(PointerSample::new(0.8)));
        } else {
            source.set_with_verified_kind(None, Some(PointerKind::Mouse));
        }
        let seen = RefCell::new(Vec::new());
        let record = |ui: &mut egui::Ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                let pressures: Vec<_> = pass
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        PointerEvent::Moved { sample, .. } => Some(sample.map(|sample| sample.pressure)),
                        _ => None,
                    })
                    .collect();
                if !pressures.is_empty() {
                    seen.borrow_mut().push((WindowHost::of(ui.ctx()).injected_pass(), pass.frame.as_ref().unwrap().verified_kind, pressures));
                }
            });
        };
        // The held move arrives with time unchanged, strictly before the rest deadline.
        frames.frame(vec![], record);
        let delivered = seen.take();
        assert_eq!(delivered.len(), 1, "the held move actually arrived");
        assert!(delivered[0].0, "the delivery is still the injected step's pass");
        assert_eq!(delivered[0].1, None, "legacy injection cannot borrow the physical origin");
        assert_eq!(delivered[0].2, vec![pen_reading.then_some(0.8)], "legacy numeric pressure remains available");
        frames.frame(vec![], record);
        frames.advance(0.25);
        frames.frame(vec![], record);
        assert!(seen.take().is_empty(), "rest still holds the next queued step");
        frames.frame(two_moves(), record);
        let physical_read = seen.take();
        assert_eq!(physical_read.len(), 1);
        assert!(!physical_read[0].0);
        assert_eq!(physical_read[0].1, Some(if pen_reading { PointerKind::Pen } else { PointerKind::Mouse }));
        assert_eq!(
            physical_read[0].2,
            if pen_reading { vec![Some(0.2), Some(0.8)] } else { vec![None, None] },
            "the physical pass gets the unconsumed readings"
        );
        frames.advance(1.0);
        frames.frame(vec![pointer::release(physical)], record);
        frames.idle(3, record);
        assert!(seen.take().iter().any(|(injected, origin, _)| *injected && origin.is_none()), "the next step runs after the deadline");
    }
}

#[trial]
fn a_resting_injected_move_waits_through_two_physical_presses_without_taking_their_origin() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    frames.still_clock();
    let at = Pos2::new(10.0, 10.0);
    WindowHost::of(&frames.ctx).inject_move(ViewportId::ROOT, Pos2::new(20.0, 10.0), Mods::NONE, 1.0);
    frames.frame(vec![pointer::press(at), pointer::release(at), pointer::press(at)], |_| {});
    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    let seen = RefCell::new(Vec::new());
    let record = |ui: &mut egui::Ui| {
        with_pass_pointer(ui.ctx(), |pass| {
            if pass
                .events
                .iter()
                .any(|event| matches!(event, PointerEvent::Moved { .. } | PointerEvent::Pressed { .. } | PointerEvent::Released { .. }))
            {
                seen.borrow_mut().push((WindowHost::of(ui.ctx()).injected_pass(), pass.frame.as_ref().unwrap().verified_kind));
            }
        });
    };
    frames.frame(vec![], record);
    assert_eq!(seen.take(), [(false, Some(PointerKind::Mouse))], "H0 delivered the second physical press, not the pending injected move");
    source.set(Some(PointerSample::new(0.2)));
    source.set(Some(PointerSample::new(0.8)));
    frames.frame(vec![], record);
    assert_eq!(seen.take(), [(true, None)], "the next pass actually delivers the injected move during rest");
    let pressures = RefCell::new(Vec::new());
    frames.frame(two_moves(), |ui| {
        assert!(!WindowHost::of(ui.ctx()).injected_pass());
        pressures.borrow_mut().extend(move_pressures(ui.ctx()));
        with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Pen)));
    });
    assert_eq!(pressures.take(), [Some(0.2), Some(0.8)], "the injected pass did not drain the physical readings");
}

#[trial]
fn a_held_physical_move_equal_to_the_injected_move_keeps_its_origin() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    frames.still_clock();
    let at = Pos2::new(20.0, 10.0);
    WindowHost::of(&frames.ctx).inject_move(ViewportId::ROOT, at, Mods::NONE, 1.0);
    frames.frame(vec![], |ui| assert!(WindowHost::of(ui.ctx()).injected_pass()));
    // The physical press holds a byte-for-byte equal physical move behind it.
    frames.frame(vec![pointer::press(at), moved(at)], |_| {});
    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    frames.frame(vec![], |ui| {
        assert!(!WindowHost::of(ui.ctx()).injected_pass());
        with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Mouse)));
    });
}

#[trial]
fn pending_pointer_flights_survive_discard_reruns_and_pass_end_idle_polls() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;
    use std::cell::Cell;
    for (discard, poll) in [(true, false), (false, true), (true, true)] {
        let source = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
        frames.idle(2, |_| {});
        let physical = Pos2::new(10.0, 10.0);
        WindowHost::of(&frames.ctx).inject_move(ViewportId::ROOT, Pos2::new(20.0, 10.0), Mods::NONE, 0.0);
        let passes = Cell::new(0);
        frames.frame(vec![pointer::press(physical)], |ui| {
            passes.set(passes.get() + 1);
            let host = WindowHost::of(ui.ctx());
            assert!(!host.injected_pass(), "neither the physical press nor an empty rerun delivers the injected move");
            if poll {
                assert!(!host.injected_idle_at_pass_end(), "H0's pending move still owns its flight");
            }
            if discard && passes.get() == 1 {
                ui.ctx().request_discard("the physical press frame reruns before the held move arrives");
            }
        });
        if discard {
            assert!(passes.get() >= 2, "the discard rerun actually happened");
        }
        source.set_with_verified_kind(None, Some(PointerKind::Mouse));
        let injected = RefCell::new(Vec::new());
        frames.frame(vec![], |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                if pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })) {
                    injected.borrow_mut().push((WindowHost::of(ui.ctx()).injected_pass(), pass.frame.as_ref().unwrap().verified_kind));
                }
            });
            assert!(WindowHost::of(ui.ctx()).injected_idle_at_pass_end(), "a delivered zero-rest step can settle normally");
        });
        assert_eq!(injected.take(), [(true, None)], "delivery keeps the surviving flight, discard={discard}, poll={poll}");
        frames.frame(vec![moved(Pos2::new(30.0, 10.0)), pointer::release(physical)], |ui| {
            assert!(!WindowHost::of(ui.ctx()).injected_pass());
            with_pass_pointer(ui.ctx(), |pass| {
                assert_eq!(
                    pass.frame.as_ref().unwrap().verified_kind,
                    Some(PointerKind::Mouse),
                    "injection left the producer's origin for physical input"
                )
            });
        });
    }
}

#[trial]
fn pointer_input_held_when_injection_ends_cannot_take_a_physical_origin() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;
    for end_session in [false, true] {
        for mixed in [false, true] {
            let source = PenSource::default();
            let mut frames = Frames::uninstalled();
            craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
            frames.idle(2, |_| {});
            let physical = Pos2::new(10.0, 10.0);
            let injected = Pos2::new(20.0, 10.0);
            let host = WindowHost::of(&frames.ctx);
            host.inject_move(ViewportId::ROOT, injected, Mods::NONE, 0.0);
            // H0 leaves the injected move buffered behind this physical press.
            frames.frame(vec![pointer::press(physical)], |_| {});
            if end_session {
                host.end_injection();
            } else {
                assert!(host.cancel_injected(), "the move was still pending");
            }

            source.set_with_verified_kind(None, Some(PointerKind::Mouse));
            let events = if mixed { vec![moved(physical)] } else { vec![] };
            frames.frame(events, |ui| {
                with_pass_pointer(ui.ctx(), |pass| {
                    assert!(
                        pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { at, .. } if *at == injected)),
                        "the viewport still delivers the buffered move"
                    );
                    assert_eq!(pass.frame.as_ref().unwrap().verified_kind, None, "a cancelled flight cannot turn its move into a mouse event");
                });
            });
            frames.frame(vec![moved(Pos2::new(30.0, 10.0)), pointer::release(physical)], |ui| {
                with_pass_pointer(ui.ctx(), |pass| {
                    assert_eq!(
                        pass.frame.as_ref().unwrap().verified_kind,
                        if mixed { None } else { Some(PointerKind::Mouse) },
                        "only a pass that delivers physical input consumes the origin"
                    );
                });
            });
        }
    }
}

#[trial]
fn a_cancelled_held_move_does_not_deliver_the_replacement_pen_sample() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    for end_session in [false, true] {
        let source = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
        frames.idle(2, |_| {});
        let physical = Pos2::new(10.0, 10.0);
        let legacy = Pos2::new(20.0, 10.0);
        let replacement = Pos2::new(30.0, 10.0);
        let host = WindowHost::of(&frames.ctx);
        host.inject_move(ViewportId::ROOT, legacy, Mods::NONE, 0.0);
        frames.frame(vec![pointer::press(physical)], |_| {});
        if end_session {
            host.end_injection();
        } else {
            assert!(host.cancel_injected());
        }
        host.inject_pointer(ViewportId::ROOT, InjectedPointer::move_to(replacement, Mods::NONE, Some(PointerSample::new(0.9))));
        source.set_with_verified_kind(None, Some(PointerKind::Mouse));
        // H0 delivers the old move, but a second physical press would hold a newly dequeued move.
        frames.frame(
            vec![
                pointer::release(physical),
                Event::PointerButton { pos: physical, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE },
            ],
            |ui| {
                with_pass_pointer(ui.ctx(), |pass| {
                    assert!(pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { at, .. } if *at == legacy)));
                    assert!(!pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { at, .. } if *at == replacement)));
                    assert_eq!(pass.frame.as_ref().unwrap().verified_kind, None, "the old legacy move cannot deliver a newer pen flight");
                });
            },
        );
        let delivered = RefCell::new(Vec::new());
        frames.idle(4, |ui| {
            with_pass_pointer(ui.ctx(), |pass| {
                if pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { at, .. } if *at == replacement)) {
                    let frame = pass.frame.as_ref().unwrap();
                    delivered.borrow_mut().push((frame.verified_kind, frame.sample.map(|sample| sample.pressure)));
                }
            });
        });
        assert_eq!(&*delivered.borrow(), &[(Some(PointerKind::Pen), Some(0.9))], "the replacement sample arrives with its own move");
    }
}

#[trial]
fn silent_key_hold_keeps_a_physical_mouse_origin() {
    use craft_keymap::Key;
    use craft_ui::runtime::windows::WindowHost;

    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    WindowHost::of(&frames.ctx).inject_hold(ViewportId::ROOT, Key::A);
    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    frames.frame(vec![moved(Pos2::new(30.0, 10.0))], |ui| {
        assert!(WindowHost::of(ui.ctx()).injected_pass());
        with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Mouse)));
    });
}

#[trial]
fn withdrawing_an_undelivered_pointer_move_removes_it_from_the_next_frame() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;

    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec()).unwrap();
    frames.idle(2, |_| {});
    WindowHost::of(&frames.ctx).inject_move(ViewportId::ROOT, Pos2::new(20.0, 10.0), Mods::NONE, 0.0);
    frames.frame(vec![pointer::press(Pos2::new(10.0, 10.0))], |ui| {
        assert!(!WindowHost::of(ui.ctx()).injected_idle_at_pass_end());
    });

    WindowHost::of(&frames.ctx).withdraw_injected(ViewportId::ROOT);
    frames.frame(vec![], |ui| {
        let host = WindowHost::of(ui.ctx());
        assert!(host.take_injected_withdrawn());
        assert!(!host.injected_pass());
        with_pass_pointer(ui.ctx(), |pass| {
            assert!(!pass.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. })));
        });
    });
}

#[trial]
fn withdrawing_a_buffered_move_keeps_an_identical_physical_move() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;

    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    let at = Pos2::new(20.0, 10.0);
    WindowHost::of(&frames.ctx).inject_move(ViewportId::ROOT, at, Mods::NONE, 0.0);
    frames.frame(vec![pointer::press(Pos2::new(10.0, 10.0))], |ui| {
        assert!(!WindowHost::of(ui.ctx()).injected_idle_at_pass_end());
    });

    WindowHost::of(&frames.ctx).withdraw_injected(ViewportId::ROOT);
    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    frames.frame(vec![moved(at)], |ui| {
        let host = WindowHost::of(ui.ctx());
        assert!(host.take_injected_withdrawn());
        assert!(!host.injected_pass());
        with_pass_pointer(ui.ctx(), |pass| {
            assert_eq!(pass.events.iter().filter(|event| matches!(event, PointerEvent::Moved { .. })).count(), 1);
            assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Mouse));
        });
    });
}

#[trial]
fn withdrawing_a_held_shift_move_removes_its_announcement_but_keeps_identical_physical_input() {
    use craft_keymap::Mods;
    use craft_ui::runtime::windows::WindowHost;
    for physical in [false, true] {
        let source = PenSource::default();
        let mut frames = Frames::uninstalled();
        craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
        frames.idle(2, |_| {});
        let at = Pos2::new(20.0, 10.0);
        WindowHost::of(&frames.ctx).inject_move(ViewportId::ROOT, at, Mods::SHIFT, 0.0);
        frames.frame(vec![pointer::press(Pos2::new(10.0, 10.0))], |ui| {
            assert!(!craft_ui::runtime::pointer::mods(ui.ctx()).shift, "the injected announcement waits behind the real press");
        });
        WindowHost::of(&frames.ctx).withdraw_injected(ViewportId::ROOT);
        let events = if physical {
            source.set_with_verified_kind(None, Some(PointerKind::Mouse));
            vec![Event::ModifiersChanged(egui::Modifiers::SHIFT), moved(at)]
        } else {
            Vec::new()
        };
        frames.frame(events, |ui| {
            assert!(WindowHost::of(ui.ctx()).take_injected_withdrawn());
            with_pass_pointer(ui.ctx(), |pass| {
                let frame = pass.frame.as_ref().unwrap();
                assert_eq!(frame.mods.shift, physical, "only the independent physical Shift may remain");
                assert_eq!(frame.verified_kind, physical.then_some(PointerKind::Mouse));
                assert_eq!(pass.events.iter().filter(|event| matches!(event, PointerEvent::Moved { .. })).count(), usize::from(physical));
            });
        });
    }
}

#[trial]
fn withdrawing_a_pointer_step_keeps_an_independent_injected_modifier_request() {
    use craft_keymap::{Key, Mods};
    use craft_ui::runtime::windows::WindowHost;
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).unwrap();
    frames.idle(2, |_| {});
    let host = WindowHost::of(&frames.ctx);
    host.inject_move(ViewportId::ROOT, Pos2::new(20.0, 10.0), Mods::SHIFT, 0.0);
    frames.frame(vec![pointer::press(Pos2::new(10.0, 10.0))], |_| {});
    host.inject_key(ViewportId::ROOT, Key::A, Mods::CMD, false);
    host.withdraw_injected(ViewportId::ROOT);
    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    let mut command_seen = false;
    for _ in 0..5 {
        frames.frame(vec![], |ui| {
            let mods = craft_ui::runtime::pointer::mods(ui.ctx());
            assert!(!mods.shift, "the withdrawn step's Shift does not leak into the key request");
            command_seen |= mods.cmd;
            with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, None));
        });
    }
    assert!(command_seen, "the independent native command announcement still reaches its key step");
    frames.frame(vec![moved(Pos2::new(30.0, 10.0))], |ui| {
        with_pass_pointer(ui.ctx(), |pass| assert_eq!(pass.frame.as_ref().unwrap().verified_kind, Some(PointerKind::Mouse)));
    });
}

#[trial]
fn a_later_step_of_one_request_keeps_its_identity_after_control_click_remapping() {
    use craft_host::target::{Os, ShellInfo};
    use craft_keymap::Mods;
    use craft_ui::runtime::InstallSpec;
    use craft_ui::runtime::windows::WindowHost;
    use craft_ui::testing::windows::NoWindows;
    use std::sync::Arc;
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, InstallSpec::new(ShellInfo::default().os(Os::Mac), Arc::new(NoWindows)).pen(source.clone())).unwrap();
    craft_ui::testing::windows::set_os(&frames.ctx, Os::Mac);
    frames.idle(2, |_| {});
    let at = Pos2::new(20.0, 10.0);
    let host = WindowHost::of(&frames.ctx);
    // One request schedules distinct Move and Press steps. The first step's Ctrl is delivered;
    // the later primary press is remapped to Secondary before H0 holds it.
    host.inject_click(ViewportId::ROOT, at, craft_behavior::PointerButton::Primary, 1, Mods::CTRL, true);
    frames.frame(vec![], |ui| assert!(craft_ui::runtime::pointer::mods(ui.ctx()).ctrl));
    frames.frame(vec![pointer::press(Pos2::new(10.0, 10.0))], |ui| {
        assert!(!WindowHost::of(ui.ctx()).injected_idle_at_pass_end());
    });
    host.withdraw_injected(ViewportId::ROOT);
    source.set_with_verified_kind(None, Some(PointerKind::Mouse));
    let identical = Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::CTRL };
    frames.frame(vec![identical], |ui| {
        assert!(WindowHost::of(ui.ctx()).take_injected_withdrawn());
        let presses = ui.ctx().input(|input| {
            input
                .raw
                .events
                .iter()
                .filter(|event| matches!(event, Event::PointerButton { button: egui::PointerButton::Secondary, pressed: true, .. }))
                .count()
        });
        assert_eq!(presses, 1, "only the actual physical copy of the remapped press survives");
        with_pass_pointer(ui.ctx(), |pass| {
            let frame = pass.frame.as_ref().unwrap();
            assert_eq!(frame.verified_kind, Some(PointerKind::Mouse));
            assert!(frame.mods.ctrl, "withdrawing the later step does not erase the first delivered step's modifiers");
        });
    });
}

#[trial]
fn a_pen_reporting_as_touch_pairs_each_coalesced_move_with_its_own_tablet_reading() {
    use egui::TouchPhase::{End, Move, Start};
    let pen = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(pen.clone())).expect("the runtime installs once");
    frames.idle(2, |_| {});
    let seen = RefCell::new(Vec::new());
    let moves = |frames: &mut Frames, events: Vec<Event>| {
        frames.frame(events, |ui| seen.borrow_mut().push(move_pressures(ui.ctx())));
        seen.take().concat()
    };
    let at = |x: f32| Pos2::new(x, 10.0);

    // The pen goes down, then one pass carries three coalesced frames: each touch event reports the pass's newest
    // force, while the tablet queued one reading per frame, rising as the stroke presses harder.
    queue(&pen, &[0.2]);
    moves(&mut frames, vec![touch(5, Start, 10.0, Some(0.2)), moved(at(10.0)), pointer::press(at(10.0))]);
    queue(&pen, &[0.4, 0.6, 0.8]);
    let coalesced = [20.0, 30.0, 40.0].into_iter().flat_map(|x| [touch(5, Move, x, Some(0.8)), moved(at(x))]).collect();
    let pressures = moves(&mut frames, coalesced);
    assert_eq!(pressures.len(), 3);
    assert!(pressures.windows(2).all(|pair| pair[0] < pair[1]), "each move takes its own frame's pressure, not the pass's newest one: {pressures:?}");
    queue(&pen, &[0.0]);
    frames.frame(vec![touch(5, End, 40.0, None), pointer::release(at(40.0))], |_| {});

    // A finger while the pen only hovers keeps its own (absent) force: hover readings are no pen contact.
    queue(&pen, &[0.0, 0.0]);
    assert_eq!(moves(&mut frames, vec![touch(6, Start, 60.0, None), moved(at(60.0)), pointer::press(at(60.0))]), [None]);
    frames.frame(vec![touch(6, End, 60.0, None), pointer::release(at(60.0))], |_| {});
}
