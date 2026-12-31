//! `Env`: the root, scopes and the interface scale.

use craft_behavior::MotionMode;
use craft_theme::ControlSize;
use craft_ui::runtime::env::{Env, EnvValue, with_env};
use craft_ui::testing::memory::scoped;
use craft_ui::testing::{Frames, trial};

#[derive(Clone, Debug, PartialEq, EnvValue, craft_ui::contract::MemoProps)]
#[env(root = Units("pt"))]
struct Units(&'static str);

#[trial]
fn replacing_a_scoped_value_keys_only_the_effective_style_and_layout() {
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::runtime::env::with_values;
    use craft_ui::style::{ScrollBarRest, ScrollBarSize};

    let keys = |ui: &mut egui::Ui| {
        let env = Env::of(ui);
        (env.key, env.inherited_key(ui.ctx()).expect("the scope follows its inputs"))
    };
    Frames::new().frame(vec![], |ui| {
        let direct = with_values(
            ui,
            |values| {
                values.set(ScrollBarSize::Slim).set(ScrollBarRest::Solid).set(Units("mm"));
            },
            keys,
        );
        with_values(
            ui,
            |values| {
                values.set(Units("mm")).set(ScrollBarRest::Thin).set(ScrollBarSize::Slim);
            },
            |ui| {
                let original = keys(ui);
                assert_ne!(original.0, direct.0, "the two scroll bar styles must not share a cache entry");
                let replaced = with_values(
                    ui,
                    |values| {
                        values.set(ScrollBarRest::Thin).set(ScrollBarRest::Solid);
                    },
                    keys,
                );
                assert_eq!(replaced, direct, "the old style must drop out when the inner scope replaces it");

                let moved = with_values(
                    ui,
                    |values| {
                        values.set(PopupRegion::new(Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(32.0, 32.0)))));
                    },
                    keys,
                );
                assert_eq!(moved.0, original.0, "changing available room does not change the style");
                assert_ne!(moved.1, original.1, "a cached size must follow available room");
                assert_eq!(keys(ui), original, "temporary overrides must leave the parent intact");
            },
        );
    });
}

#[trial]
fn length_conversions_require_representable_scales() {
    use craft_ui::runtime::env::{LengthUnits, UnitKind};

    Frames::new().frame(vec![], |ui| {
        let units = Env::of(ui).units();
        let tiny = f64::from_bits(1);
        let overflow = LengthUnits::new(UnitKind::Pixels, UnitKind::Points, tiny);
        let underflow = LengthUnits::new(UnitKind::Points, UnitKind::Pixels, tiny);
        for lengths in [overflow, underflow] {
            assert!(units.length_scale(lengths).is_none(), "{lengths:?}");
            let reader = units.length_reader(lengths.bare_in(lengths.stored));
            assert_eq!(reader.read("2", None), Ok(2.0), "bare input falls back to the shown unit");
            let alias = units.symbol(lengths.stored);
            assert!(reader.read(&format!("2{alias}"), None).is_err(), "the unusable conversion is omitted");
        }

        let normal = LengthUnits::new(UnitKind::Pixels, UnitKind::Points, 2.0 * units.points_per_inch());
        assert_eq!(units.length_scale(normal), Some(0.5));
        assert_eq!(units.length_reader(normal.bare_in(UnitKind::Pixels)).read("2", None), Ok(1.0));
    });
}

/// 2.3 merge table: enabled ANDs and disables the child `Ui`, read-only ORs, motion takes the lowest mode, the
/// innermost value wins, and `Env::of` follows the `Ui` tree.
#[trial]
fn scopes_merge_by_the_table_and_follow_the_ui_tree() {
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let root = Env::of(ui);
        assert!(root.enabled && !root.read_only && ui.is_enabled());
        assert_eq!(root.size, ControlSize::Md);
        assert_eq!(root.get::<Units>(), Units("pt"));
        with_env(
            ui,
            |o| {
                o.size = Some(ControlSize::Sm);
                o.enabled = Some(false);
                o.read_only = Some(true);
                o.motion = Some(MotionMode::Reduced);
                o.values.set(Units("mm"));
            },
            |ui| {
                with_env(
                    ui,
                    |o| {
                        o.enabled = Some(true);
                        o.read_only = Some(false);
                        o.motion = Some(MotionMode::Full);
                        o.values.set(Units("in"));
                    },
                    |ui| {
                        let inner = Env::of(ui);
                        assert!(!inner.enabled, "nothing below can enable again");
                        assert!(!ui.is_enabled(), "a disabling scope disables its child Ui, and an inner scope cannot enable it");
                        assert!(inner.read_only, "nothing below can make it writable");
                        assert_eq!(inner.motion.mode, MotionMode::Reduced, "the lowest mode wins");
                        assert_eq!(inner.size, ControlSize::Sm, "the outer scope's size is inherited");
                        assert_eq!(inner.get::<Units>(), Units("in"), "the innermost app value wins");
                        scoped(ui, |child| assert_eq!(Env::of(child).get::<Units>(), Units("in"), "a child Ui sees its parent's entry"));
                    },
                );
                assert_eq!(Env::of(ui).get::<Units>(), Units("mm"), "leaving a scope restores the outer entry");
                assert!(!ui.is_enabled(), "the scope's own Ui stays disabled after an inner scope");
            },
        );
        assert_eq!(Env::of(ui).get::<Units>(), Units("pt"));
        assert!(ui.is_enabled(), "the parent Ui is untouched by the scope");
    });
}

/// The pointer reach is the theme's hit target, read the same from a scope and from the context outside any `Ui`.
/// A scope with a salt has other ids under another parent; one with a scope id has that id under every parent, with or
/// without a salt beside it.
#[trial]
fn a_scope_id_holds_under_every_parent_and_wins_over_the_salt() {
    let (salt, own) = (egui::Id::unique("salt"), egui::Id::unique("own"));
    let shown = |ui: &mut egui::Ui, id_salt: Option<egui::Id>, scope_id: Option<egui::Id>| {
        with_env(ui, |o| (o.id_salt, o.scope_id) = (id_salt, scope_id), |ui| ui.scope_id())
    };
    Frames::new().frame(vec![], |ui| {
        let outer = shown(ui, Some(salt), None);
        scoped(ui, |child| assert_ne!(shown(child, Some(salt), None), outer, "a salted id derives from the parent's"));
        assert_eq!(shown(ui, None, Some(own)), own);
        scoped(ui, |child| assert_eq!(shown(child, Some(salt), Some(own)), own, "the scope id wins over the salt"));
    });
}

#[trial]
fn the_hit_reach_is_one_read_in_a_scope_and_from_the_context() {
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let reach = Env::of(ui).hit_reach();
        assert!(reach > 0.0);
        assert_eq!(Env::root_hit_reach(ui.ctx()), reach);
    });
}

#[trial]
fn resize_invalidates_window_bounds_but_keeps_independent_focus_and_frame_readers() {
    use craft_host::target::{Os, WindowChrome};
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::layer_room;
    use craft_ui::runtime::windows::WindowHost;
    use craft_ui::testing::layout::in_region;
    use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs};
    use craft_window::policy::Frame;
    use egui::{Event, Rect, pos2, vec2};

    let mut fixture = Fixture::new(|ui| {
        let host = WindowHost::of(ui.ctx());
        let focused = host.focused(host.current());
        let native = host.frame() == Frame::Native;
        let width = layer_room(ui.ctx()).width();
        in_region(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(160.0, 100.0)), |ui| {
            let window = MemoView::new("window", (), |_, ui| {
                let _ = ui.allocate_space(vec2(50.0, 24.0));
                let host = WindowHost::of(ui.ctx());
                (host.focused(host.current()), host.frame() == Frame::Native)
            })
            .show(ui);
            let room = MemoView::new("room", (), |_, ui| {
                let _ = ui.allocate_space(vec2(50.0, 24.0));
                layer_room(ui.ctx()).width()
            })
            .show(ui);
            assert_eq!(window, Some((focused, native)), "a focus or frame change reaches its reader");
            assert_eq!(room, Some(width), "a popup always sees its current placement bounds");
        });
    });
    fixture.os(Os::Windows).chrome(WindowChrome::Native).window(vec2(640.0, 400.0)).settle();
    fixture.window(vec2(520.0, 400.0)).frame(vec![]);
    let runs: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().map(|(_, _, run)| run).collect();
    assert_eq!(runs, [MemoRun::Replayed, MemoRun::Ran], "only the reader of the available width runs");

    fixture.frame(vec![Event::WindowFocused(false)]).frame(vec![Event::WindowFocused(true)]);
    fixture.chrome(WindowChrome::Integrated).frame(vec![]);
}

#[trial]
fn resize_geometry_runs_only_memo_views_that_read_it() {
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::contract::{MemoProps, MemoView};
    use craft_ui::runtime::env::{BodyMode, ShellCx, ShellEntry, ShellRegions, WindowKey};
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    use egui::{Pos2, Rect, Ui, Vec2};

    #[derive(MemoProps)]
    struct UnrelatedResizeSlot;

    #[derive(MemoProps)]
    struct ResizeReader;

    fn read_region(_: &mut ResizeReader, ui: &mut Ui) -> Option<f32> {
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
        Env::of(ui).get::<PopupRegion>().0.map(|rect| rect.width())
    }

    fn nested_reader(_: &mut bool, ui: &mut Ui) -> Option<f32> {
        MemoView::new("nested-reader", ResizeReader, read_region).show(ui).flatten()
    }

    #[derive(MemoProps)]
    struct ShellResizeReader;

    fn read_shell(_: &mut ShellResizeReader, ui: &mut Ui) -> Option<f32> {
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
        Env::of(ui).view().get::<ShellEntry>().0.map(|shell| shell.regions().body.width())
    }

    let mut frames = Frames::new();
    let frame = |frames: &mut Frames, width, shell_width, change_outer| {
        frames.frame(vec![], |ui| {
            with_env(
                ui,
                |scope| {
                    let shell_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(shell_width, 100.0));
                    let shell = ShellCx::new(WindowKey::main(), BodyMode::Normal, ShellRegions::new(shell_rect));
                    scope.values.set(ShellEntry(Some(shell)));
                    if let Some(width) = width {
                        scope.values.set(PopupRegion::new(Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 100.0)))));
                    }
                },
                |ui| {
                    for index in 0..12 {
                        MemoView::new(index, UnrelatedResizeSlot, |_, ui| {
                            let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
                        })
                        .show(ui);
                    }
                    let observed = MemoView::new("outer-reader", change_outer, nested_reader).show(ui).flatten();
                    assert_eq!(observed, width, "the nested reader sees the current region");
                    let observed_shell = MemoView::new("shell-reader", ShellResizeReader, read_shell).show(ui).flatten();
                    assert_eq!(observed_shell, Some(shell_width), "the shell reader sees the current body width");
                },
            );
        });
    };
    for _ in 0..4 {
        frame(&mut frames, Some(140.0), 200.0, false);
    }
    // Changing only the outer props first makes it run while its inner reader can replay. The outer
    // record must still take the inner reader's dependency on the region into the next frame.
    frame(&mut frames, Some(140.0), 200.0, true);
    for width in [Some(145.0), Some(150.0), None, Some(160.0)] {
        frame(&mut frames, width, 200.0, true);
        let runs = last_frame_memo_runs(&frames.ctx);
        let calls: Vec<_> = runs.iter().filter(|(name, ..)| name.ends_with("::UnrelatedResizeSlot")).collect();
        assert_eq!(calls.len(), 12, "every mounted slot was visible");
        assert!(calls.iter().all(|(_, _, run)| *run == MemoRun::Replayed), "geometry-only resize reran an unrelated slot: {calls:?}");
        assert!(runs.iter().any(|(name, _, run)| name.ends_with("::ShellResizeReader") && *run == MemoRun::Replayed));
    }
    frame(&mut frames, Some(160.0), 220.0, true);
    let runs = last_frame_memo_runs(&frames.ctx);
    assert!(runs.iter().any(|(name, _, run)| *name == "bool" && *run == MemoRun::Replayed), "the outer reader replayed: {runs:?}");
}

#[trial]
fn newly_read_geometry_cannot_replay_an_unkeyed_run() {
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::runtime::env::{BodyMode, ShellCx, ShellEntry, ShellRegions, WindowKey};
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    use egui::{Pos2, Rect, Ui, Vec2};

    fn reader(shell: &mut bool, ui: &mut Ui) -> Option<f32> {
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
        if *shell {
            Env::of(ui).get::<ShellEntry>().0.map(|shell| shell.regions().body.width())
        } else {
            Env::of(ui).get::<PopupRegion>().0.map(|rect| rect.width())
        }
    }

    fn outer(shell: &mut bool, ui: &mut Ui) -> Option<f32> {
        MemoView::new("inner", *shell, reader).show(ui).flatten()
    }

    for shell in [false, true] {
        for nested in [false, true] {
            for initial in [Some(32.0), None] {
                let mut frames = Frames::new();
                let changed = if initial.is_some() { None } else { Some(56.0) };
                for (step, width) in [initial, changed, changed, changed, Some(80.0)].into_iter().enumerate() {
                    frames.frame(vec![], |ui| {
                        with_env(
                            ui,
                            |scope| {
                                if let Some(width) = width {
                                    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 100.0));
                                    if shell {
                                        scope.values.set(ShellEntry(Some(ShellCx::new(
                                            WindowKey::main(),
                                            BodyMode::Normal,
                                            ShellRegions::new(rect),
                                        ))));
                                    } else {
                                        scope.values.set(PopupRegion::new(Some(rect)));
                                    }
                                }
                            },
                            |ui| {
                                MemoView::new("unrelated", (), |_, ui| {
                                    let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
                                })
                                .show(ui);
                                let observed = MemoView::new("reader", shell, if nested { outer } else { reader }).show(ui).flatten();
                                assert_eq!(observed, width, "step {step}, shell {shell}, nested {nested}");
                            },
                        );
                    });
                    if step == 1 {
                        let runs = last_frame_memo_runs(&frames.ctx);
                        assert!(
                            runs.iter().any(|(name, _, run)| *name == "()" && *run == MemoRun::Replayed),
                            "unread geometry replays immediately: {runs:?}"
                        );
                    }
                    if step == 3 {
                        let runs = last_frame_memo_runs(&frames.ctx);
                        let readers: Vec<_> = runs.iter().filter(|(name, ..)| *name == "bool").collect();
                        assert!(!readers.is_empty(), "geometry readers were visible: {runs:?}");
                        assert!(readers.iter().all(|(_, _, run)| *run == MemoRun::Replayed), "settled geometry readers replay: {readers:?}");
                    }
                }
            }
        }
    }
}

/// A scope that lays words over the inherited ones may open in a measuring run, which reads the words the real run
/// reads.
#[trial]
fn a_measuring_run_reads_the_words_a_scope_overlays() {
    use craft_ui::runtime::env::{Word, WordRows, WordsOverride};
    use craft_ui::testing::measuring_run;

    const SAVE: Word = Word::plain("Save");
    fn shown(ui: &mut egui::Ui) -> Option<String> {
        with_env(
            ui,
            |scope| scope.words = Some(WordsOverride::Overlay(WordRows::new().row(SAVE, "Sichern"))),
            |ui| Env::of(ui).words.translated_label(SAVE).map(|label| label.to_string()),
        )
    }
    Frames::new().frame(vec![], |ui| {
        let ctx = ui.ctx().clone();
        assert_eq!(measuring_run(&ctx, || shown(ui)).as_deref(), Some("Sichern"));
        assert_eq!(shown(ui).as_deref(), Some("Sichern"));
    });
}

/// A measuring replay must pass absent reads to its new outer record too.
#[trial]
fn measuring_replay_retains_absent_geometry_reads() {
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::runtime::{env::ShellEntry, measure};
    use egui::{Pos2, Rect, Ui, Vec2};

    fn reader(shell: &mut bool, ui: &mut Ui) -> Option<f32> {
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
        if *shell {
            Env::of(ui).get::<ShellEntry>().0.map(|shell| shell.regions().body.width())
        } else {
            Env::of(ui).get::<PopupRegion>().0.map(|rect| rect.width())
        }
    }

    fn outer(props: &mut (bool, bool), ui: &mut Ui) -> Option<f32> {
        let ctx = ui.ctx().clone();
        if props.1 {
            measure::run(&ctx, || MemoView::new("inner", props.0, reader).show(ui).flatten())
        } else {
            MemoView::new("inner", props.0, reader).show(ui).flatten()
        }
    }

    for shell in [false, true] {
        let mut frames = Frames::new();
        for (measuring, width) in [(false, None), (false, None), (true, None), (true, Some(56.0)), (true, None)] {
            frames.frame(vec![], |ui| {
                with_env(
                    ui,
                    |scope| {
                        if let Some(width) = width {
                            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 100.0));
                            if shell {
                                use craft_ui::runtime::env::{BodyMode, ShellCx, ShellRegions, WindowKey};
                                scope.values.set(ShellEntry(Some(ShellCx::new(WindowKey::main(), BodyMode::Normal, ShellRegions::new(rect)))));
                            } else {
                                scope.values.set(PopupRegion::new(Some(rect)));
                            }
                        }
                    },
                    |ui| {
                        assert_eq!(MemoView::new("outer", (shell, measuring), outer).show(ui).flatten(), width);
                    },
                );
            });
        }
    }
}

/// A newly discovered geometry dependency completes both the output and measurement keys immediately.
#[trial]
fn discovered_geometry_reads_replay_on_the_next_frame() {
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::runtime::env::{BodyMode, ShellCx, ShellEntry, ShellRegions, WindowKey};
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    use egui::{Ui, UiBuilder};

    fn reader(shell: &mut bool, ui: &mut Ui) -> bool {
        let _ = ui.allocate_space(egui::vec2(12.0, 10.0));
        if *shell { Env::of(ui).get::<ShellEntry>().0.is_none() } else { Env::of(ui).get::<PopupRegion>().0.is_none() }
    }

    for shell in [false, true] {
        for other_installed in [false, true] {
            for (installed, sizing) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut frames = Frames::new();
                for step in 0..2 {
                    frames.frame(vec![], |ui| {
                        with_env(
                            ui,
                            |scope| {
                                if installed {
                                    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(56.0, 100.0));
                                    if shell {
                                        scope.values.set(ShellEntry(Some(ShellCx::new(
                                            WindowKey::main(),
                                            BodyMode::Normal,
                                            ShellRegions::new(rect),
                                        ))));
                                    } else {
                                        scope.values.set(PopupRegion::new(Some(rect)));
                                    }
                                }
                                if other_installed {
                                    if shell {
                                        scope.values.set(PopupRegion::new(None));
                                    } else {
                                        scope.values.set(ShellEntry(None));
                                    }
                                }
                            },
                            |ui| {
                                let cell = UiBuilder::new().scope_id(ui.scope_id().with("cell"));
                                if sizing {
                                    let mut child = ui.new_child(cell.clone().sizing_pass().invisible());
                                    assert_eq!(MemoView::new("reader", shell, reader).show(&mut child), Some(!installed));
                                }
                                assert_eq!(MemoView::new("reader", shell, reader).show(&mut ui.new_child(cell)), Some(!installed));
                            },
                        );
                    });
                    if step == 1 {
                        let runs = last_frame_memo_runs(&frames.ctx);
                        assert!(!runs.is_empty());
                        assert!(runs.iter().all(|(_, _, run)| *run == MemoRun::Replayed), "discovered reads replay immediately: {runs:?}");
                    }
                }
            }
        }
    }
}

/// A sizing run need not repeat because only the real run read shell geometry.
#[trial]
fn real_only_geometry_reads_leave_the_sizing_measure_reusable() {
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    use egui::{Pos2, Rect, Ui, UiBuilder, Vec2};

    fn reader(_: &mut (), ui: &mut Ui) {
        if !ui.is_sizing_pass() {
            let _ = Env::of(ui).get::<PopupRegion>();
        }
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
    }

    let mut frames = Frames::new();
    for (step, width) in [32.0, 32.0, 56.0, 56.0].into_iter().enumerate() {
        frames.frame(vec![], |ui| {
            with_env(
                ui,
                |scope| {
                    scope.values.set(PopupRegion::new(Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 100.0)))));
                },
                |ui| {
                    let cell = UiBuilder::new().scope_id(ui.scope_id().with("cell"));
                    MemoView::new("reader", (), reader).show(&mut ui.new_child(cell.clone().sizing_pass().invisible()));
                    MemoView::new("reader", (), reader).show(&mut ui.new_child(cell));
                },
            );
        });
        if step > 0 {
            let runs = last_frame_memo_runs(&frames.ctx);
            assert_eq!(runs.len(), 2, "the sizing and real calls were visible: {runs:?}");
            assert_eq!(runs[0].2, MemoRun::Replayed, "the sizing run did not read geometry: {runs:?}");
            assert_eq!(runs[1].2, if step == 2 { MemoRun::Ran } else { MemoRun::Replayed }, "only a geometry change runs the real view: {runs:?}");
        }
    }
}

#[trial]
fn geometry_tracking_preserves_the_pre_run_props_key() {
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::PopupRegion;
    use egui::{Pos2, Rect, Ui, Vec2};

    fn reader(props: &mut u8, ui: &mut Ui) -> f32 {
        let before = *props;
        *props += 1;
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
        Env::of(ui).get::<PopupRegion>().0.expect("the fixture set a region").width() + f32::from(before)
    }

    let mut frames = Frames::new();
    for props in [0, 0, 1, 1] {
        frames.frame(vec![], |ui| {
            let shown = with_env(
                ui,
                |scope| {
                    scope.values.set(PopupRegion::new(Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(32.0, 100.0)))));
                },
                |ui| MemoView::new("reader", props, reader).show(ui),
            );
            assert_eq!(shown, Some(32.0 + f32::from(props)));
        });
    }
}

/// A view that stops reading a scoped value takes the read out of the record of the view around it in the same run, so
/// the outer view's next replay adds what its real run would.
#[trial]
fn a_nested_view_that_stops_reading_geometry_leaves_the_outer_record() {
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::testing::{MemoRun, audit_replays, last_frame_memo_runs};
    use egui::{Ui, Vec2};

    fn inner(reads: &mut bool, ui: &mut Ui) {
        let _ = ui.allocate_space(Vec2::new(12.0, 10.0));
        if *reads {
            let _ = Env::of(ui).get::<PopupRegion>();
        }
    }

    fn outer(reads: &mut (bool, ()), ui: &mut Ui) {
        let _ = MemoView::new("inner", reads.0, inner).show(ui);
    }

    let mut frames = Frames::new();
    audit_replays(&frames.ctx, true);
    for reads in [true, false, true] {
        for _ in 0..3 {
            frames.frame(vec![], |ui| {
                let _ = MemoView::new("outer", (reads, ()), outer).show(ui);
            });
        }
        let runs = last_frame_memo_runs(&frames.ctx);
        assert!(runs.iter().any(|(_, _, run)| *run == MemoRun::Replayed), "the views settled, so the audit compared them: {runs:?}");
    }
}

#[trial]
fn kept_measure_follows_changed_popup_bounds() {
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::contract::{Common, Component, Cx, MeasureCx, MemoView, Props as _, Role, Show as _};
    use craft_ui::style::StyleCx;
    use craft_ui_test_kit::contract::PlainStyle;
    use egui::{Pos2, Rect, Response, Ui, Vec2};

    #[derive(Component)]
    struct RegionSized {
        #[common]
        common: Common,
    }

    impl Component for RegionSized {
        const ROLE: Role = Role::GROUP;
        type Style = PlainStyle;
        type Output = Response;

        fn style(_: &StyleCx<'_>, _: RegionSizedStyleKey) -> PlainStyle {
            PlainStyle::default()
        }

        fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
            cx.kept((), || {
                let region = cx.env.get::<PopupRegion>().0.expect("the fixture set a popup region");
                Vec2::new(region.width(), 10.0)
            })
        }

        fn finish(self, cx: Cx<'_, Self>) -> Response {
            cx.response.clone()
        }
    }

    fn measure(_: &mut bool, ui: &mut Ui) -> f32 {
        RegionSized { common: Common::new() }.id_salt("region-sized").show(ui).rect.width()
    }

    let mut frames = Frames::new();
    for (width, change_props) in [(32.0, false), (32.0, false), (32.0, true), (56.0, true), (32.0, true)] {
        frames.frame(vec![], |ui| {
            let shown = with_env(
                ui,
                |scope| {
                    scope.values.set(PopupRegion::new(Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 100.0)))));
                },
                |ui| MemoView::new("kept-measure", change_props, measure).show(ui),
            );
            assert_eq!(shown, Some(width));
        });
    }
}

#[trial]
fn popup_read_only_while_sizing_survives_a_discarded_draft() {
    use craft_ui::contract::MemoView;
    use craft_ui::contract::overlay::PopupRegion;
    use craft_ui::runtime::layout_memory;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    use egui::{Id, Pos2, Rect, Ui, UiBuilder, Vec2};

    fn view(_: &mut u8, ui: &mut Ui) {
        if ui.is_sizing_pass() {
            let region = Env::of(ui).get::<PopupRegion>().0.expect("the fixture set a popup region");
            layout_memory::emit_width(ui.ctx(), Id::NULL.with("popup width"), region.width());
        }
        let _ = ui.allocate_space(Vec2::new(20.0, 10.0));
    }

    for drafted in [false, true] {
        let mut frames = Frames::new();
        for (step, width) in [32.0, 32.0, 32.0, 32.0, 56.0].into_iter().enumerate() {
            frames.frame(vec![], |ui| {
                with_env(
                    ui,
                    |scope| {
                        scope.values.set(PopupRegion::new(Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 100.0)))));
                    },
                    |ui| {
                        let room = Rect::from_min_size(ui.cursor().min, Vec2::new(160.0, 200.0));
                        let cell = UiBuilder::new().max_rect(room).scope_id(ui.scope_id().with("sizing cell"));
                        let ctx = ui.ctx().clone();
                        let mut sizing = || {
                            MemoView::new("popup", 0_u8, view).show(&mut ui.new_child(cell.clone().sizing_pass().invisible()));
                            assert_eq!(layout_memory::width(&ctx, Id::NULL.with("popup width")), Some(width));
                        };
                        if drafted {
                            layout_memory::taken_back_draft(&ctx, sizing);
                        } else {
                            sizing();
                        }
                        MemoView::new("popup", 0_u8, view).show(&mut ui.new_child(cell));
                    },
                );
            });
            if step == 3 {
                let runs = last_frame_memo_runs(&frames.ctx);
                assert!(runs.len() >= 2 && runs.iter().all(|(_, _, run)| *run == MemoRun::Replayed), "{runs:?}");
            }
        }
    }
}

#[craft_ui::testing::trial]
fn a_media_unit_reads_only_its_own_spelling() {
    use craft_behavior::quantity::is_unit_spelling;
    use craft_i18n::{WordSet as _, Words};
    use craft_ui::runtime::env::{PointSize, UnitKind, UnitWords, Units};
    use std::sync::Arc;

    let format = craft_i18n::Format::new(&craft_i18n::Region::default(), craft_i18n::Digits::default());
    let units = Units::new(Arc::new(format), Arc::new(UnitWords::english()), Arc::new(Words::english()), PointSize::default());
    let kinds = [(UnitKind::Seconds, "s"), (UnitKind::Frames, "fr"), (UnitKind::FramesPerSecond, "fps"), (UnitKind::Decibels, "dB")];
    for (kind, spelling) in kinds {
        let reader = units.reader(Some(kind));
        assert!(is_unit_spelling(spelling));
        assert_eq!(reader.read(&format!("12 {spelling}"), None), Ok(12.0));
        assert_eq!(reader.read("12", None), Ok(12.0));
        for other in ["s", "fr", "fps", "dB", "px", "in"] {
            if other != spelling {
                assert!(reader.read(&format!("12 {other}"), None).is_err());
            }
        }
        assert!(kind.to_pixels(12.0, 100.0, 72.0, 72.0).is_none());
    }
}

/// A read-only zoom text follows the env's zoom precision: whole under `Whole`, with its fraction by default.
#[trial]
fn zoom_percent_follows_the_zoom_precision() {
    use craft_ui::runtime::env::ZoomPrecision;
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let fractional = Env::of(ui).units().zoom_percent(94.15);
        let whole = with_env(
            ui,
            |o| {
                o.values.set(ZoomPrecision::Whole);
            },
            |ui| Env::of(ui).units().zoom_percent(94.15),
        );
        assert!(fractional.contains('.') || fractional.contains(','), "the default keeps a fraction: {fractional}");
        assert!(!whole.contains('.') && !whole.contains(','), "whole has no decimal mark: {whole}");
    });
}

#[trial]
fn fractional_zoom_percent_agrees_with_the_codec_below_two_decimals() {
    use craft_behavior::Codec;
    use craft_ui::runtime::env::ZoomPrecision;
    Frames::new().frame(vec![], |ui| {
        let units = Env::of(ui).units();
        let shown = units.zoom_percent(0.0004);
        let codec = units.zoom_codec();
        let number = codec.format(&Some(0.0004));
        assert!(number == "0.0004" || number == "0,0004", "{number}");
        assert!(shown.contains(&number), "{shown}");
        let boundary = 0.00095;
        let number = codec.format(&Some(boundary));
        assert!(number == "0.0009" || number == "0,0009", "{number}");
        assert!(units.zoom_percent(boundary).contains(&number), "{}", units.zoom_percent(boundary));
        let whole = with_env(
            ui,
            |o| {
                o.values.set(ZoomPrecision::Whole);
            },
            |ui| Env::of(ui).units().zoom_percent(0.0004),
        );
        assert!(!whole.contains('.') && !whole.contains(','), "{whole}");
    });
}

/// The units of a scope are built once: every read of them shares the readers built so far, and a scope that sets its
/// point size reads units of its own.
#[trial]
fn a_scopes_units_build_each_reader_once() {
    use craft_ui::runtime::env::{PointSize, UnitKind};
    use craft_ui::testing::unit_reader_builds;
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let before = unit_reader_builds();
        for _ in 0..8 {
            let _ = Env::of(ui).units().reader(Some(UnitKind::Points));
        }
        assert_eq!(unit_reader_builds() - before, 1, "eight reads of the scope's units built one points reader");
        let root = Env::of(ui).units().points_per_inch();
        let traditional = with_env(
            ui,
            |o| {
                o.values.set(PointSize::Traditional);
            },
            |ui| Env::of(ui).units().points_per_inch(),
        );
        assert_ne!(root, traditional, "a scope that sets the point size reads its own units, not its parent's");
        assert_eq!(Env::of(ui).units().points_per_inch(), root);
    });
}

/// A sign unit follows the env's sign spacing: against its number by default, after a space under `Spaced`, where a
/// worded unit stands after its space either way.
#[trial]
fn a_sign_unit_follows_the_sign_spacing() {
    use craft_ui::runtime::env::{SignSpacing, UnitKind};
    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let shown = |ui: &mut egui::Ui, spacing: SignSpacing| {
            with_env(
                ui,
                |o| {
                    o.values.set(spacing);
                },
                |ui| {
                    let units = Env::of(ui).units();
                    (units.percent(20.0), units.degrees(45.0), units.pixels(12.0), units.affixes(UnitKind::Percent).1)
                },
            )
        };
        let (attached, spaced) = (shown(ui, SignSpacing::Attached), shown(ui, SignSpacing::Spaced));
        assert!(!attached.0.contains(' ') && !attached.1.contains(' '), "attached signs stand against the number: {attached:?}");
        assert!(spaced.0.contains(' ') && spaced.1.contains(' '), "spaced signs stand after a space: {spaced:?}");
        assert_eq!(attached.2, spaced.2, "a worded unit is the same either way");
        assert!(spaced.3.starts_with(' ') && spaced.3.trim() == attached.3, "a field's suffix takes the space too: {spaced:?}");
        assert_eq!(SignSpacing::Spaced.suffix("×"), SignSpacing::Attached.suffix("×"), "a factor's sign stands against its number either way");
    });
}
