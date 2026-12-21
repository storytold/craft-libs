//! Where commands were shown (`commands::holds`, `commands::shown`).

use craft_ui::contract::{CommandSet, MemoProps, MemoView, Props as _, Show as _};
use craft_ui::runtime::commands::{self, CommandRef};
use craft_ui::runtime::env::Label;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, Frames, MemoRun, last_frame_memo_runs, trial};
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::sync::Arc;

/// A container that holds a hundred commands, as a menu title holds its menu's, registers once per pass: a replay of
/// the menu bar then makes one registration per title, not one per command (photocraft#15493). Each command is still
/// found, at the container's rect, as held.
#[trial]
fn a_container_registers_its_commands_once() {
    let held: Vec<CommandRef> = (0..100).map(|i| CommandRef::new(format!("test.held{i}"))).collect();
    let shown: Arc<[CommandRef]> = held.clone().into();
    let mut fixture = Fixture::new(move |ui| {
        let rect = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(40.0, 20.0));
        commands::holds(ui.ctx(), ui.layer_id(), rect, &shown, Label::from("Image"));
    });
    fixture.settle();
    assert_eq!(commands::shown_registrations(fixture.ctx()), 1, "one registration for the container");
    for command in [&held[0], &held[57], &held[99]] {
        let found = commands::shown(fixture.ctx(), command).expect("a held command is shown");
        assert!(found.holder, "{command} is shown as held");
        assert_eq!(found.rect.size(), egui::vec2(40.0, 20.0), "{command} is shown at the container's rect");
    }
    assert!(commands::shown(fixture.ctx(), &CommandRef::new("test.other")).is_none(), "a command nothing holds is not shown");
}

/// The command every probe of the leaves view is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "shownTrial")]
#[non_exhaustive]
enum Bound {
    #[command(label = "Apply")]
    Apply,
}

/// A memoized view of `count` probes bound to `Bound::Apply`.
#[derive(MemoProps)]
struct Leaves {
    count: usize,
}

fn leaves(props: &mut Leaves, ui: &mut Ui) {
    for _ in 0..props.count {
        let seen = RefCell::new(Seen::default());
        Probe::new(&seen).command(Bound::Apply).show(ui);
    }
}

/// A settled view's replay registers where its bound components show their commands with the very commands the run
/// registered, so a settled pass copies no command, however many it shows.
#[trial]
fn a_settled_pass_shows_its_commands_without_copying_them() {
    for count in [10, 40] {
        let mut frames = Frames::new();
        frames.screen(Vec2::new(400.0, 1400.0));
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 1300.0)), |ui| {
                MemoView::new("leaves", Leaves { count }, leaves).show(ui);
            });
        };
        frames.idle(30, &mut show);
        frames.frame(vec![], &mut show);
        let before = commands::shown_commands(&frames.ctx);
        frames.frame(vec![], &mut show);
        let after = commands::shown_commands(&frames.ctx);
        assert!(last_frame_memo_runs(&frames.ctx).iter().all(|(_, _, run)| *run != MemoRun::Ran), "the view of {count} probes is settled");
        assert_eq!(before.len(), count, "each of the {count} probes is shown");
        assert_eq!(after.len(), count, "the settled pass registers each of the {count} probes again");
        assert!(
            before.iter().zip(&after).all(|(before, after)| Arc::ptr_eq(before, after)),
            "a settled pass of {count} probes shows the commands the pass before it showed, not copies"
        );
    }
}

/// A settled view containing another settled view.
#[derive(MemoProps)]
struct NestedLeaves {
    inner_clip: bool,
}

fn nested_leaves(props: &mut NestedLeaves, ui: &mut Ui) {
    let outer = ui.clip_rect();

    if props.inner_clip {
        let inner = Rect::from_min_size(ui.max_rect().min, Vec2::new(250.0, 80.0));
        let clip = outer.intersect(inner);
        assert_ne!(clip, outer, "the nested clip is distinct");
        ui.set_clip_rect(clip);
    }

    MemoView::new("inner", Leaves { count: 1 }, leaves).show(ui);

    if props.inner_clip {
        ui.set_clip_rect(outer);
    }
}

/// Checks that command registration follows the clip when a settled
/// view moves, including a replay inside an enclosing memoized view.
/// Both ordinary passes and audit runs must agree with a fresh render.
fn check_replayed_command_visibility(nested: bool, audit_mode: u8, inner_clip: bool) {
    use craft_ui::testing::audit_replays;

    let command = CommandRef::from(Bound::Apply);
    let mut frames = Frames::new();

    frames.ctx.disable_accesskit();
    frames.screen(Vec2::new(400.0, 300.0));
    audit_replays(&frames.ctx, audit_mode == 1);

    let draw = |frames: &mut Frames, y: f32, bottom: Option<f32>| {
        let room = Rect::from_min_size(Pos2::new(30.0, y), Vec2::new(250.0, 80.0));

        frames.frame(vec![], |ui| {
            let outer = ui.clip_rect();
            let mut clip = outer;

            if let Some(bottom) = bottom {
                clip.max.y = clip.max.y.min(bottom);
            }

            ui.set_clip_rect(clip);

            in_region(ui, room, |ui| {
                if nested {
                    MemoView::new("outer", NestedLeaves { inner_clip }, nested_leaves).show(ui);
                } else {
                    MemoView::new("leaves", Leaves { count: 1 }, leaves).show(ui);
                }
            });

            ui.set_clip_rect(outer);
        });
    };

    let state = |frames: &Frames| {
        let count = commands::shown_commands(&frames.ctx).iter().filter(|shown| shown.as_ref() == &command).count();

        let rect = commands::shown(&frames.ctx, &command).map(|shown| shown.rect);

        (count, rect)
    };

    for _ in 0..4 {
        draw(&mut frames, 40.0, None);
    }

    let (count, original) = state(&frames);
    assert_eq!(count, 1);

    let original = original.expect("the visible command is shown");
    assert!(original.is_positive());

    // A settled, unchanged view retains its command registration.
    draw(&mut frames, 40.0, None);
    assert_eq!(state(&frames), (1, Some(original)));

    if audit_mode == 2 {
        audit_replays(&frames.ctx, true);
    }

    let shift = Vec2::new(0.0, 32.0);
    let bottom = original.center().y + shift.y;

    // Move the settled view across the clipping boundary.
    draw(&mut frames, 72.0, Some(bottom));

    let runs = last_frame_memo_runs(&frames.ctx);

    let view = if nested { "NestedLeaves" } else { "Leaves" };

    assert!(runs.iter().any(|(name, _, run)| { name.ends_with(view) && *run == MemoRun::Replayed }), "the view must actually replay: {runs:?}",);

    let mut fresh = Frames::new();
    fresh.ctx.disable_accesskit();
    fresh.screen(Vec2::new(400.0, 300.0));

    audit_replays(&fresh.ctx, audit_mode != 0);

    draw(&mut fresh, 72.0, Some(bottom));

    println!(
        "CLIPPED_COMMAND | nested={nested} inner_clip={inner_clip} audit={audit_mode} \
         replayed={:?} fresh={:?}",
        state(&frames),
        state(&fresh),
    );

    assert_eq!(state(&fresh), (0, None), "a fresh render excludes a partially clipped command",);

    assert_eq!(state(&frames), state(&fresh), "COMMAND_VISIBILITY_REPLAY: a clipped command remains shown",);

    // A second pass at the clipped place must not restore a stale fact.
    draw(&mut frames, 72.0, Some(bottom));
    assert_eq!(state(&frames), (0, None));

    // Returning the control to view registers it again.
    draw(&mut frames, 40.0, None);

    assert_eq!(state(&frames), (1, Some(original)), "COMMAND_VISIBILITY_RESTORED: a visible command is missing",);
}

/// A command must cease to be shown when replay moves its control
/// across a clipping boundary, and return when the control is visible.
#[trial]
fn clipped_commands_follow_replayed_views() {
    check_replayed_command_visibility(false, 0, false);
}

/// An enclosing memoized view must retain the visibility condition
/// of the commands registered by its nested view.
#[trial]
fn clipped_commands_follow_nested_replayed_views() {
    check_replayed_command_visibility(true, 0, false);
}

/// The replay audit compares the same conditional registration whether
/// enabled before the view first runs or after it has settled.
#[trial]
fn clipped_command_replays_agree_with_the_audit() {
    for audit_mode in [1, 2] {
        for nested in [false, true] {
            check_replayed_command_visibility(nested, audit_mode, false);
        }
    }
}

/// A nested view's own clip must follow replay without losing
/// the clipping boundary imposed by its enclosing view.
#[trial]
fn clipped_commands_follow_replayed_inner_clips() {
    for audit_mode in [0, 1, 2] {
        check_replayed_command_visibility(true, audit_mode, true);
    }
}

/// Expanding a surrounding clip that initially fits a command
/// exactly must not change its registration or break replay auditing.
#[trial]
fn an_exact_fit_command_clip_can_expand_during_replay() {
    use craft_ui::testing::audit_replays;

    let command = CommandRef::from(Bound::Apply);
    let room = Rect::from_min_size(Pos2::new(30.0, 40.0), Vec2::new(250.0, 80.0));

    let new_frames = |audit: bool| {
        let mut frames = Frames::new();
        frames.ctx.disable_accesskit();
        frames.screen(Vec2::new(400.0, 300.0));
        audit_replays(&frames.ctx, audit);
        frames
    };

    let draw = |frames: &mut Frames, clip: Rect| {
        frames.frame(vec![], |ui| {
            in_region(ui, room, |ui| {
                let outer = ui.clip_rect();
                ui.set_clip_rect(clip);

                assert_eq!(ui.clip_rect(), clip, "the requested clip must reach the memoized view",);

                MemoView::new("exact-fit-command", Leaves { count: 1 }, leaves).show(ui);

                ui.set_clip_rect(outer);
            });
        });
    };

    let state = |frames: &Frames| {
        let count = commands::shown_commands(&frames.ctx).iter().filter(|shown| shown.as_ref() == &command).count();

        let rect = commands::shown(&frames.ctx, &command).map(|shown| shown.rect);

        (count, rect)
    };

    // Obtain the actual component rectangle independently.
    let mut calibration = new_frames(false);

    for _ in 0..4 {
        draw(&mut calibration, room);
    }

    let (count, rect) = state(&calibration);
    assert_eq!(count, 1);

    let exact = rect.expect("the visible command has a rectangle");

    assert!(exact.is_positive());

    let expanded = exact.expand(8.0);

    println!("EXACT_FIT_GEOMETRY | exact={exact:?} expanded={expanded:?}",);

    // First establish the unaudited behaviour and replay eligibility,
    // independently of the audited scenario.
    for audit in [false, true] {
        let mut frames = new_frames(audit);

        for _ in 0..5 {
            draw(&mut frames, exact);
        }

        assert_eq!(state(&frames), (1, Some(exact)), "the command must be wholly visible in its exact-fit clip",);

        let settled = last_frame_memo_runs(&frames.ctx);

        assert!(
            settled.iter().any(|(name, _, run)| { name.ends_with("Leaves") && *run == MemoRun::Replayed }),
            "the initial exact-fit view must settle: {settled:?}",
        );

        println!(
            "EXACT_FIT_EXPANSION | audit={audit} \
             initial={:?} settled={settled:?}",
            state(&frames),
        );

        // Expand only the surrounding clip; the room and command
        // geometry remain unchanged.
        draw(&mut frames, expanded);

        let runs = last_frame_memo_runs(&frames.ctx);

        println!(
            "EXACT_FIT_RESULT | audit={audit} \
             state={:?} runs={runs:?}",
            state(&frames),
        );

        assert!(
            runs.iter().any(|(name, _, run)| { name.ends_with("Leaves") && *run == MemoRun::Replayed }),
            "the expanded clip must actually replay: {runs:?}",
        );

        assert_eq!(state(&frames), (1, Some(exact)));

        let mut fresh = new_frames(audit);
        draw(&mut fresh, expanded);

        assert_eq!(state(&frames), state(&fresh), "replayed and fresh command registrations must agree",);
    }
}
