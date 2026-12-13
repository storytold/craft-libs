//! Filling the line of a row that takes its height from its content: a levelled unit stands on the row's line and its
//! children take no slots on it, a container that fills its height there runs its body in the line's height from the
//! first frame and measures its content while the row measures, and a centred row in a unit of a row that scrolls
//! centres across its own column, not in the view.

use craft_ui::contract::{ContainerProps, HeaderRegion, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout::{BodyLayout, RowAlign, levelled_unit};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Panel, Probe, Seen};
use egui::{Id, Rect, Vec2};
use std::cell::RefCell;

const SNAP: f32 = 1.0;

/// The height of the tall member that sets each row's line.
const TALL: f32 = 100.0;

/// The rect of the row and of the probe that fills, after the first frame and once settled, for a row of a tall probe
/// beside `filler`, which shows the filling probe into `seen`.
fn line_and_fill(filler: impl Fn(&mut egui::Ui, &RefCell<Seen>)) -> [(Rect, Rect); 2] {
    let (tall, fill, row) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut frames = Frames::new();
    let mut show = |ui: &mut egui::Ui| {
        Panel::new().layout(BodyLayout::row()).seen(&row).id_salt("row").show(ui, |ui, _| {
            Probe::new(&tall).size(Vec2::new(40.0, TALL)).id_salt("tall").show(ui);
            filler(ui, &fill);
        });
    };
    frames.frame(Vec::new(), &mut show);
    let first = (row.borrow().rect, fill.borrow().rect);
    frames.idle(4, &mut show);
    let settled = (row.borrow().rect, fill.borrow().rect);
    [first, settled]
}

#[trial]
fn a_levelled_unit_stands_on_its_rows_line() {
    let seen = line_and_fill(|ui, fill| {
        levelled_unit(ui, Id::unique("unit"), 2, |ui, _| {
            Probe::new(fill).sizing(Sizing::Fill).id_salt("fill").show(ui);
        });
    });
    for ((row, fill), when) in seen.into_iter().zip(["in the first frame", "once settled"]) {
        assert!((row.height() - TALL).abs() <= SNAP, "{when}: the row {row:?} is as tall as its tall member");
        assert!(
            (fill.top() - row.top()).abs() <= SNAP && (fill.bottom() - row.bottom()).abs() <= SNAP,
            "{when}: the unit's filling child {fill:?} spans the row's line {row:?}"
        );
    }
}

/// A levelled unit of two controls stays one line high: its children sit in the unit's own column, not each on a slot
/// as tall as the row's line.
#[trial]
fn a_levelled_unit_of_two_controls_stays_one_line_high() {
    let second = RefCell::new(Seen::default());
    let seen = line_and_fill(|ui, top| {
        levelled_unit(ui, Id::unique("unit"), 1, |ui, _| {
            Probe::new(top).id_salt("first").show(ui);
            Probe::new(&second).id_salt("second").show(ui);
        });
    });
    let second = second.borrow().rect;
    for ((row, top), when) in seen.into_iter().zip(["in the first frame", "once settled"]) {
        assert!((row.height() - TALL).abs() <= SNAP, "{when}: the row {row:?} stays as tall as its tall member");
        assert!(
            top.top() >= row.top() - SNAP && top.bottom() <= row.bottom() + SNAP,
            "{when}: the unit's first control {top:?} lies in the row {row:?}"
        );
    }
    let row = seen[1].0;
    assert!(second.bottom() <= row.bottom() + SNAP, "the unit's second control {second:?} lies in the row {row:?}");
}

/// A container that fills its height, on a row that shares its line with an inline header, measures its content while
/// the row measures: the shared line, shorter than the content, never caps it, and both its lines show in the row.
#[trial]
fn a_fill_height_container_on_a_shared_line_shows_all_its_content() {
    let (column, first, second) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let props = ContainerProps::new().layout(BodyLayout::row()).header(HeaderRegion::new().inline(true));
    let mut frames = Frames::new();
    let mut show = |ui: &mut egui::Ui| {
        Slab::new(props.clone()).id_salt("bar").show(ui, |ui, _| {
            Panel::new().layout(BodyLayout::stack()).sizing(Sizing::FillHeight).seen(&column).id_salt("column").show(ui, |ui, _| {
                Probe::new(&first).id_salt("first").show(ui);
                Probe::new(&second).id_salt("second").show(ui);
            });
        });
    };
    for (frames_run, when) in [(1, "in the first frame"), (4, "once settled")] {
        frames.idle(frames_run, &mut show);
        let (column, first, second) = (column.borrow().rect, first.borrow().rect, second.borrow().rect);
        assert!(second.top() >= first.bottom() - SNAP, "{when}: the second line {second:?} sits under the first {first:?}");
        assert!(
            first.top() >= column.top() - SNAP && second.bottom() <= column.bottom() + SNAP,
            "{when}: the column {column:?} holds both its lines, {first:?} and {second:?}"
        );
    }
}

#[trial]
fn a_fill_height_container_on_a_content_height_row_runs_its_body_in_the_line() {
    let seen = line_and_fill(|ui, fill| {
        let top = RefCell::new(Seen::default());
        Panel::new().layout(BodyLayout::stack()).sizing(Sizing::FillHeight).id_salt("column").show(ui, |ui, _| {
            Probe::new(&top).id_salt("top").show(ui);
            Probe::new(fill).sizing(Sizing::Fill).id_salt("fill").show(ui);
        });
    });
    for ((row, fill), when) in seen.into_iter().zip(["in the first frame", "once settled"]) {
        assert!((row.height() - TALL).abs() <= SNAP, "{when}: the row {row:?} is as tall as its tall member");
        assert!(
            (fill.bottom() - row.bottom()).abs() <= SNAP && fill.height() > TALL / 2.0,
            "{when}: the column's filling child {fill:?} takes what its column leaves of the row's line {row:?}"
        );
    }
}

#[trial]
fn a_centred_row_in_a_unit_of_a_scrolling_row_centres_across_its_column() {
    let (wide, small) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let mut frames = Frames::new();
    frames.idle(5, |ui| {
        let row = ContainerProps::new().layout(BodyLayout::row()).scroll(Scroll::horizontal()).sizing(Sizing::FillWidth);
        Slab::new(row).id_salt("row").show(ui, |ui, _| {
            levelled_unit(ui, Id::unique("unit"), 1, |ui, _| {
                Panel::new().layout(BodyLayout::stack()).id_salt("column").show(ui, |ui, _| {
                    Probe::new(&wide).size(Vec2::new(200.0, 20.0)).id_salt("wide").show(ui);
                    let centred = ContainerProps::new().layout(BodyLayout::row().align(RowAlign::Center)).sizing(Sizing::FillWidth);
                    Slab::new(centred).id_salt("centred").show(ui, |ui, _| {
                        Probe::new(&small).id_salt("small").show(ui);
                    });
                });
            });
        });
    });
    let (wide, small) = (wide.borrow().rect, small.borrow().rect);
    assert!(
        (small.center().x - wide.center().x).abs() <= SNAP,
        "the centred probe {small:?} sits in the middle of its column, under the wide probe {wide:?}"
    );
}

#[trial]
fn levelled_unit_cache_reuses_measurements_across_width_changes_when_host_version_holds() {
    use std::cell::Cell;
    let level0_count = std::rc::Rc::new(Cell::new(0usize));
    let counted = std::rc::Rc::clone(&level0_count);
    let mut width = 500.0_f32;
    let mut frames = Frames::new();
    let show = |ui: &mut egui::Ui, width: f32, version: u64| {
        ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 60.0))), |ui| {
            craft_ui::runtime::env::Env::run_with_host_version(ui, version, |ui| {
                Slab::new(ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth)).id_salt("row").show(ui, |ui, _| {
                    levelled_unit(ui, Id::unique("cached_unit"), 3, |ui, level| {
                        if level == 0 {
                            counted.set(counted.get() + 1);
                        }
                        let w = match level {
                            0 => 300.0,
                            1 => 150.0,
                            _ => 50.0,
                        };
                        let _ = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::hover());
                    });
                });
            });
        });
    };
    frames.idle(2, |ui| show(ui, width, 1));
    for next_w in [420.0, 260.0, 180.0, 420.0] {
        width = next_w;
        level0_count.set(0);
        frames.idle(1, |ui| show(ui, width, 1));
        assert!(level0_count.get() <= 1, "width {width}: level 0 must come from LevelledCache without re-measuring (runs={})", level0_count.get());
    }
}

#[trial]
fn levelled_unit_cache_invalidates_when_ambient_size_changes() {
    use craft_theme::ControlSize;
    use craft_ui::runtime::env::{Env, with_env};
    use std::cell::Cell;

    let seen_size = std::rc::Rc::new(Cell::new(None::<ControlSize>));
    let seen_clone = std::rc::Rc::clone(&seen_size);
    let mut frames = Frames::new();
    let show = |ui: &mut egui::Ui, size: ControlSize| {
        ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(500.0, 60.0))), |ui| {
            Env::run_with_host_version(ui, 1, |ui| {
                with_env(
                    ui,
                    |o| o.size = Some(size),
                    |ui| {
                        Slab::new(ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth)).id_salt("row").show(ui, |ui, _| {
                            levelled_unit(ui, Id::unique("env_unit"), 2, |ui, level| {
                                let ambient = Env::of(ui).size;
                                if level == 0 {
                                    seen_clone.set(Some(ambient));
                                }
                                let w = match (ambient, level) {
                                    (ControlSize::Sm, 0) => 120.0,
                                    (ControlSize::Sm, _) => 40.0,
                                    (_, 0) => 240.0,
                                    (_, _) => 80.0,
                                };
                                let _ = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::hover());
                            });
                        });
                    },
                );
            });
        });
    };
    frames.idle(2, |ui| show(ui, ControlSize::Sm));
    assert_eq!(seen_size.get(), Some(ControlSize::Sm));
    seen_size.set(None);
    frames.idle(2, |ui| show(ui, ControlSize::Md));
    assert_eq!(seen_size.get(), Some(ControlSize::Md), "cache must miss and re-measure when ambient ControlSize changes");
}

#[trial]
fn sizing_pass_contracts_levelled_row_width_when_heights_match() {
    let mut frames = Frames::new();
    let measured_width = std::rc::Rc::new(std::cell::Cell::new(0.0_f32));
    let out = std::rc::Rc::clone(&measured_width);
    frames.frame(vec![], |ui| {
        let sizing_rect = ui.scope_builder(
            egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(180.0, 60.0))).sizing_pass().invisible(),
            |ui| {
                Slab::new(ContainerProps::new().layout(BodyLayout::row())).id_salt("row").show(ui, |ui, _| {
                    levelled_unit(ui, Id::unique("contract_unit"), 3, |ui, level| {
                        let w = match level {
                            0 => 300.0,
                            1 => 150.0,
                            _ => 50.0,
                        };
                        let _ = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::hover());
                    });
                });
            },
        );
        out.set(sizing_rect.response.rect.width());
    });
    assert!(measured_width.get() <= 151.0, "sizing pass must contract to selected level width (150), got {}", measured_width.get());
}

#[trial]
fn labelled_row_with_levelled_unit_measures_all_levels_even_when_fitting() {
    use craft_ui::contract::SideLabel;
    use std::cell::Cell;

    let level2_measured = std::rc::Rc::new(Cell::new(false));
    let flag = std::rc::Rc::clone(&level2_measured);
    let mut frames = Frames::new();
    frames.idle(2, |ui| {
        let props = ContainerProps::new().label(SideLabel::new()).layout(BodyLayout::row()).sizing(Sizing::FillWidth);
        Slab::new(props).label("Unit").id_salt("labelled_row").show(ui, |ui, _| {
            levelled_unit(ui, Id::unique("labelled_unit"), 3, |ui, level| {
                if level == 2 {
                    flag.set(true);
                }
                let w = match level {
                    0 => 120.0,
                    1 => 80.0,
                    _ => 40.0,
                };
                let _ = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::hover());
            });
        });
    });
    assert!(level2_measured.get(), "labelled row fitting its room must still measure remaining levels for its minimum");
}

struct VersionSlotState {
    narrow: bool,
    shown_level: Option<usize>,
    button_rect: Rect,
    level0_probes: usize,
}

impl Default for VersionSlotState {
    fn default() -> Self {
        Self { narrow: false, shown_level: None, button_rect: Rect::NOTHING, level0_probes: 0 }
    }
}

thread_local! {
    static VERSION_SLOT: RefCell<VersionSlotState> = RefCell::new(VersionSlotState::default());
}

#[derive(craft_ui::contract::MemoProps)]
struct VersionSlotProps {
    version: u64,
    width: f32,
}

fn show_version_slot(props: &mut VersionSlotProps, ui: &mut egui::Ui) {
    craft_ui::runtime::env::Env::run_with_host_version(ui, props.version, |ui| {
        Slab::new(ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth)).id_salt("slot_row").show(ui, |ui, _| {
            levelled_unit(ui, Id::unique("slot_unit"), 2, |ui, level| {
                let narrow = VERSION_SLOT.with(|s| s.borrow().narrow);
                if ui.is_sizing_pass() && level == 0 && !craft_ui::testing::in_audit_run(ui.ctx()) {
                    VERSION_SLOT.with(|s| s.borrow_mut().level0_probes += 1);
                }
                let w = match (narrow, level) {
                    (false, 0) => 240.0,
                    (false, _) => 80.0,
                    (true, 0) => 120.0,
                    (true, _) => 40.0,
                };
                let (_rect, response) = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::click());
                if !ui.is_sizing_pass() {
                    VERSION_SLOT.with(|s| {
                        let mut state = s.borrow_mut();
                        state.shown_level = Some(level);
                        state.button_rect = response.rect;
                        if response.clicked() {
                            state.narrow = true;
                            craft_ui::runtime::frame::request_repaint(ui.ctx());
                        }
                    });
                }
            });
        });
    });
}

#[trial]
fn levelled_unit_cache_invalidates_when_host_version_bumps() {
    use craft_ui::contract::MemoView;

    VERSION_SLOT.with(|s| *s.borrow_mut() = VersionSlotState::default());
    let mut frames = Frames::new();
    let mut width = 180.0_f32;
    let mut version = 1_u64;
    let run = |frames: &mut Frames, width: f32, version: u64| {
        frames.idle(1, |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 60.0))), |ui| {
                let _ = MemoView::new("version_slot", VersionSlotProps { version, width }, show_version_slot).show(ui);
            });
        });
    };

    run(&mut frames, width, version);
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().shown_level), Some(1), "wide level 0 (240) exceeds 180 so level 1 is chosen");

    VERSION_SLOT.with(|s| s.borrow_mut().level0_probes = 0);
    width = 170.0;
    run(&mut frames, width, version);
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().level0_probes), 0, "resize at the same version without input hits cache");
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().shown_level), Some(1));

    VERSION_SLOT.with(|s| {
        let mut state = s.borrow_mut();
        state.narrow = true;
        state.level0_probes = 0;
    });
    version = 2;
    run(&mut frames, width, version);
    assert!(VERSION_SLOT.with(|s| s.borrow().level0_probes) > 0, "bumping host_version must invalidate cache and re-measure");
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().shown_level), Some(0), "narrow level 0 (120) fits 170 after version bump");
}

#[trial]
fn levelled_unit_cache_remeasures_when_input_changes_content_at_same_version() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::pointer;

    VERSION_SLOT.with(|s| *s.borrow_mut() = VersionSlotState::default());
    let mut frames = Frames::new();
    let width = std::cell::Cell::new(180.0_f32);
    let mut show = |ui: &mut egui::Ui| {
        let w = width.get();
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, 60.0))), |ui| {
            let _ = MemoView::new("version_slot_input", VersionSlotProps { version: 1, width: w }, show_version_slot).show(ui);
        });
    };

    frames.idle(2, &mut show);
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().shown_level), Some(1), "wide level 0 (240) exceeds 180 so level 1 is chosen");
    let button = VERSION_SLOT.with(|s| s.borrow().button_rect.center());

    // Click inside the slot changes content to narrow (level 0 = 120) without bumping version.
    pointer::click(&mut frames, button, &mut show);
    assert!(VERSION_SLOT.with(|s| s.borrow().narrow), "click inside slot mutated content at the same version");

    // Moving the pointer out triggers a slot rerun (hover leaves) that must re-measure instead of serving stale 240.
    VERSION_SLOT.with(|s| s.borrow_mut().level0_probes = 0);
    frames.frame(vec![pointer::moved(egui::Pos2::new(400.0, 400.0))], &mut show);
    assert!(VERSION_SLOT.with(|s| s.borrow().level0_probes) > 0, "must re-measure after input-changed content at same version");
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().shown_level), Some(0), "updated narrow level 0 (120) fits 180 at the same version");

    // First input-free resize refreshes the cache entry, and the next pure resize reuses it without re-measuring.
    width.set(170.0);
    frames.idle(1, &mut show);
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().shown_level), Some(0));

    VERSION_SLOT.with(|s| s.borrow_mut().level0_probes = 0);
    width.set(160.0);
    frames.idle(1, &mut show);
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().level0_probes), 0, "subsequent resize reuses refreshed cache entry");
    assert_eq!(VERSION_SLOT.with(|s| s.borrow().shown_level), Some(0));
}

#[trial]
fn levelled_unit_probes_remaining_levels_on_any_positive_shortfall() {
    use std::cell::Cell;

    let level1_probed = std::rc::Rc::new(Cell::new(false));
    let shown_level = std::rc::Rc::new(Cell::new(None::<usize>));
    let room = std::rc::Rc::new(Cell::new(260.0_f32));

    let (probed, shown, room_cell) = (std::rc::Rc::clone(&level1_probed), std::rc::Rc::clone(&shown_level), std::rc::Rc::clone(&room));
    let mut frames = Frames::new();
    let run = |frames: &mut Frames, w: f32| {
        room_cell.set(w);
        probed.set(false);
        shown.set(None);
        frames.idle(1, |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, 60.0))), |ui| {
                Slab::new(ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth)).id_salt("subpixel_row").show(ui, |ui, _| {
                    levelled_unit(ui, Id::unique("subpixel_unit"), 2, |ui, level| {
                        if ui.is_sizing_pass() && level == 1 {
                            probed.set(true);
                        }
                        let width = if level == 0 { 260.0 } else { 90.0 };
                        let _ = ui.allocate_exact_size(Vec2::new(width, 20.0), egui::Sense::hover());
                        if !ui.is_sizing_pass() {
                            shown.set(Some(level));
                        }
                    });
                });
            });
        });
    };

    run(&mut frames, 260.0);
    assert!(!level1_probed.get(), "when room fits level 0 (260.0), remaining levels must not be probed");
    assert_eq!(shown_level.get(), Some(0));

    run(&mut frames, 259.75);
    assert!(level1_probed.get(), "a positive 0.25 shortfall must still probe remaining levels");
    assert_eq!(shown_level.get(), Some(1), "plan_levels must select level 1 when room (259.75) is below level 0 (260.0)");
}

#[trial]
fn levelled_unit_cache_invalidates_when_embedded_shell_region_changes() {
    use craft_ui::runtime::env::{BodyMode, ShellCx, ShellEntry, WindowKey, with_env};
    use std::cell::Cell;

    let level0_probes = std::rc::Rc::new(Cell::new(0usize));
    let shown_level = std::rc::Rc::new(Cell::new(None::<usize>));
    let mut frames = Frames::new();
    let run = |frames: &mut Frames, region: Rect, slot_w: f32| {
        let probes = std::rc::Rc::clone(&level0_probes);
        let shown = std::rc::Rc::clone(&shown_level);
        probes.set(0);
        frames.idle(1, |ui| {
            let shell = ShellCx::detached(WindowKey::main(), BodyMode::Normal, Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(slot_w, 60.0)))
                .with_region(region);
            with_env(
                ui,
                |overrides| shell.put(&mut overrides.values),
                |ui| {
                    craft_ui::runtime::env::Env::run_with_host_version(ui, 1, |ui| {
                        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(slot_w, 60.0))), |ui| {
                            Slab::new(ContainerProps::new().layout(BodyLayout::row()).sizing(Sizing::FillWidth)).id_salt("embed_row").show(
                                ui,
                                |ui, _| {
                                    levelled_unit(ui, Id::unique("embed_unit"), 2, |ui, level| {
                                        if ui.is_sizing_pass() && level == 0 {
                                            probes.set(probes.get() + 1);
                                        }
                                        let region_w = craft_ui::runtime::env::Env::of(ui)
                                            .get::<ShellEntry>()
                                            .0
                                            .and_then(|s| s.region())
                                            .map_or(260.0, |r| r.width());
                                        let w = match level {
                                            0 if region_w >= 250.0 => 260.0,
                                            0 => 120.0,
                                            _ => 60.0,
                                        };
                                        let _ = ui.allocate_exact_size(Vec2::new(w, 20.0), egui::Sense::hover());
                                        if !ui.is_sizing_pass() {
                                            shown.set(Some(level));
                                        }
                                    });
                                },
                            );
                        });
                    });
                },
            );
        });
    };

    run(&mut frames, Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(300.0, 200.0)), 200.0);
    assert_eq!(shown_level.get(), Some(1), "wide embedded region (300) makes level 0 = 260 > 200 so level 1 is chosen");

    // Changing only the slot width at the same embedded shell region must reuse the cached measurements.
    run(&mut frames, Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(300.0, 200.0)), 195.0);
    assert_eq!(level0_probes.get(), 0, "same embedded shell region at new slot width must hit cache");
    assert_eq!(shown_level.get(), Some(1));

    // Changing the embedded shell region invalidates `ShellEntry::levelled_key` and forces re-measurement.
    run(&mut frames, Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(200.0, 200.0)), 190.0);
    assert!(level0_probes.get() > 0, "changing embedded shell region must miss cache and re-measure");
    assert_eq!(shown_level.get(), Some(0), "narrower embedded region (200) makes level 0 = 120 <= 190 so level 0 fits");
}
