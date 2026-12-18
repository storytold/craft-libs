//! Trials of mixer strip layout and culling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::mixer::{ChannelStrip, StripKind, StripRow};
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, is_measuring, pointer, trial};
use egui::{Pos2, Rect, Vec2};

/// The strips' rects in the last pass, shared with the fixture.
type StripRects = Rc<RefCell<Vec<Rect>>>;

/// How often strips ran: in real runs, and in the measuring runs that lay the row out.
#[derive(Default)]
struct Runs {
    real: Cell<usize>,
    measuring: Cell<usize>,
}

/// A shared row of `count` strips in a room `width` wide, before its first frame.
fn cold_row(count: usize, width: f32) -> (Fixture, StripRects, Rc<Runs>) {
    let rects = Rc::new(RefCell::new(vec![Rect::NOTHING; count]));
    let runs = Rc::new(Runs::default());
    let (shown, called) = (Rc::clone(&rects), Rc::clone(&runs));
    let ids: Vec<u64> = (0..count as u64).collect();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, _| {
            StripRow::new("Mixer").share(true).show(ui, &ids, |ui, index| {
                let counter = if is_measuring(ui.ctx()) { &called.measuring } else { &called.real };
                counter.set(counter.get() + 1);
                let response = ChannelStrip::new("A", "Audio channel for dialogue and narration")
                    .kind(StripKind::Clip)
                    .switches(|ui, _| {
                        // A clip strip is at most a strip wide (`Sizing::RoleWidthAtMost`): two switches, as a clip's
                        // Mute and Solo, leave its content's least under that width.
                        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                            for label in ["M", "S"] {
                                Button::new(label).show(ui);
                            }
                        });
                    })
                    .show(ui);
                shown.borrow_mut()[index] = response.rect;
            });
        });
    });
    fixture.room(Vec2::new(width, 240.0));
    (fixture, rects, runs)
}

/// The row of `cold_row`, settled.
fn row_fixture(count: usize, width: f32) -> (Fixture, StripRects, Rc<Runs>) {
    let (mut fixture, rects, runs) = cold_row(count, width);
    fixture.settle();
    (fixture, rects, runs)
}

#[trial]
fn a_shared_strip_row_narrows_strips_to_their_least_width_then_scrolls() {
    let (mut row, rects, _) = row_fixture(8, 5000.0);
    let (_least, least_rects, _) = row_fixture(1, 1.0);
    let wide = rects.borrow().clone();
    let ideal = wide[0].width();
    let least = least_rects.borrow()[0].width();
    assert!(least > 0.0 && least < ideal, "the strip's least content must be narrower than its full content: {least} vs {ideal}");
    let gap = wide[1].left() - wide[0].right();
    let room = 8.0 * (ideal + least) / 2.0 + 7.0 * gap;
    row.room(Vec2::new(room, 240.0)).settle();
    let narrow = rects.borrow();
    assert!(narrow[0].width() < wide[0].width(), "strips narrow as their room shrinks");
    assert!(narrow.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "strips do not overlap: {narrow:?}");
    assert!(narrow[7].right() <= room, "eight strips fit before scrolling: {narrow:?}");
    drop(narrow);
    let switches: Vec<_> = ["M", "S"].into_iter().map(|label| row.by_label(label).expect("a switch is accessible").rect).collect();
    assert!(
        switches.windows(2).all(|pair| pair[0].right() <= pair[1].left() && pair[0].y_range().intersects(pair[1].y_range())),
        "the switches remain side by side: {switches:?}"
    );
    let (_cold, cold_rects, _) = row_fixture(8, room);
    let cold = cold_rects.borrow();
    assert!(cold.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "fresh strips do not overlap: {cold:?}");
    assert!(cold[7].right() <= room, "fresh strips also fit before scrolling: {cold:?}");
    drop(cold);
    let before = rects.borrow()[0];
    row.frame(vec![
        pointer::moved(Pos2::new(room / 2.0, 120.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(-10000.0, 0.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        },
    ])
    .settle();
    assert!((rects.borrow()[0].left() - before.left()).abs() < 1.0, "the fitting row has no horizontal scroll range");

    assert!(30.0 * least + 29.0 * gap > room, "thirty least-width strips exceed the room");
    let (mut many, rects, _) = row_fixture(30, room);
    assert_eq!(rects.borrow()[29], Rect::NOTHING, "the last strip starts out of view");
    many.frame(vec![
        pointer::moved(Pos2::new(300.0, 120.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(-10000.0, 0.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        },
    ])
    .settle();
    assert_ne!(rects.borrow()[29], Rect::NOTHING, "scrolling reaches the last strip");
}

/// Strips that start past the view at their full width come into it as the row narrows: they narrow with the others,
/// so a fresh row lays its strips side by side at every width, and whole in any that holds them at their least.
#[trial]
fn strips_that_narrowing_brings_into_view_narrow_too() {
    let (_wide, wide, _) = row_fixture(8, 5000.0);
    let (_least, least, _) = row_fixture(1, 1.0);
    let gap = wide.borrow()[1].left() - wide.borrow()[0].right();
    let holds = 8.0 * least.borrow()[0].width() + 7.0 * gap;
    for width in (300..=840).step_by(30) {
        let width = width as f32;
        let (_row, rects, _) = row_fixture(8, width);
        let rects = rects.borrow();
        let shown: Vec<Rect> = rects.iter().copied().filter(|rect| *rect != Rect::NOTHING).collect();
        assert!(shown.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "strips do not overlap in {width}: {shown:?}");
        if width > holds + 1.0 {
            assert!(shown.len() == 8 && shown[7].right() <= width, "eight strips fit in {width}: {shown:?}");
        }
    }
}

#[trial]
fn a_strip_row_runs_only_the_strips_in_view() {
    let (mut sixty, _, runs60) = row_fixture(60, 400.0);
    let (mut many, _, runs120) = row_fixture(120, 400.0);
    runs60.real.set(0);
    runs120.real.set(0);
    sixty.frame(vec![]);
    many.frame(vec![]);
    assert!(runs60.real.get() < 60 && runs120.real.get() < 120, "out-of-view strips do not run");
    assert!(runs120.real.get() <= runs60.real.get() + 1, "doubling the offscreen strips does not double work");
}

/// Laying the row out sweeps its strips again for each group that narrowing brings into view. Those sweeps measure the
/// strips the view can show and no others, on a row's first frame and when its width changes.
#[trial]
fn measuring_a_strip_row_does_not_grow_with_the_strips_out_of_view() {
    const WIDTH: f32 = 1600.0;
    let measured = |count: usize| {
        let (mut row, rects, runs) = cold_row(count, WIDTH);
        row.frame(vec![]);
        let cold = runs.measuring.take();
        row.settle();
        assert_eq!(rects.borrow()[count - 1], Rect::NOTHING, "the last of {count} strips is out of view");
        runs.measuring.set(0);
        row.room(Vec2::new(WIDTH * 0.8, 240.0)).frame(vec![]);
        (cold, runs.measuring.take())
    };
    let (sixty, many) = (measured(60), measured(120));
    assert!(sixty.0 > 0 && sixty.1 > 0, "a cold row and a resized one measure their strips: {sixty:?}");
    assert!(many.0 <= sixty.0 && many.1 <= sixty.1, "doubling the offscreen strips measures more: {many:?} against {sixty:?}");
}

/// The strip's rect and the rects of the surround panner's keyed nodes, with the strips at their least width.
fn least_strip(surround: bool) -> (Rect, Vec<Rect>) {
    use craft_audio::ui::panner::SurroundPanner;
    use craft_behavior::Mixed;
    use craft_ui::contract::Bind;
    let seen = Rc::new(Cell::new(Rect::NOTHING));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, _| {
            StripRow::new("Mixer").share(true).show(ui, &[0], |ui, _| {
                let mut strip = ChannelStrip::new("A1", "Audio");
                if surround {
                    strip = strip.pan(|ui, _| {
                        SurroundPanner::new("Surround", Bind::given(Mixed::each([0.0, 100.0])))
                            .center(Bind::given(100.0))
                            .lfe(Bind::given(-96.0))
                            .automation_key("surround")
                            .show(ui);
                    });
                }
                shown.set(strip.show(ui).rect);
            });
        });
    });
    fixture.room(Vec2::new(1.0, 400.0)).settle();
    let parts = ["surround", "surround.center", "surround.lfe"]
        .into_iter()
        .filter_map(|key| fixture.tree().find_key(key).first().and_then(|node| fixture.target(*node)))
        .map(|target| target.rect)
        .collect();
    (seen.get(), parts)
}

/// A 5.1 strip stays a strip wide, as production's: the puck square takes the width the strip leaves beside the Center
/// and LFE fields, so the panner neither widens the strip nor runs out of it.
#[trial]
fn a_surround_strip_is_no_wider_than_a_stereo_strip() {
    let (stereo, _) = least_strip(false);
    let (surround, parts) = least_strip(true);
    assert_eq!(parts.len(), 3, "the puck and both fields are shown: {parts:?}");
    assert!(surround.width() <= stereo.width() + 0.5, "the panner widens the strip: {surround:?} against {stereo:?}");
    for part in &parts {
        assert!(surround.expand(0.5).contains_rect(*part), "{part:?} runs out of the strip {surround:?}");
    }
    assert!(parts[1..].iter().all(|field| !parts[0].intersect(*field).is_positive()), "the puck overlaps a field: {parts:?}");
}

/// The 5.1 pad is a square beside the Center and LFE fields, so the panner fits a narrow mixer strip; measured at a
/// wider width than the strip leaves it, the pad stood tall and narrow.
#[trial]
fn a_surround_pad_in_a_strip_is_square() {
    let (_, parts) = least_strip(true);
    let pad = parts.first().expect("the pad is shown");
    assert!(pad.height() <= pad.width() + 1.0, "the pad is no taller than it is wide: {pad:?}");
}

/// Production's mixer held a strip's fader at its least length in a view too short for the strips; a fader region that
/// took only the room left shrank the fader, or dropped it, in a short mixer.
#[trial]
fn a_short_view_keeps_each_fader_its_least_length() {
    // The first strip's fader region and the least length the theme gives it.
    let shown = Rc::new(Cell::new((Rect::NOTHING, 0.0)));
    let seen = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, _| {
            StripRow::new("Mixer").show(ui, &[0, 1], |ui, index| {
                let fader = Rc::clone(&seen);
                ChannelStrip::new(["A1", "A2"][index], format!("Audio {index}"))
                    .pan(|ui, _| {
                        Text::new("Pan").show(ui);
                    })
                    .fader_meter(move |ui, _| {
                        let response = Stack::new().fill().show(ui, |ui, _| Text::new("Fader").show(ui));
                        if index == 0 && !is_measuring(ui.ctx()) {
                            fader.set((response.output.rect, Env::of(ui).tokens.size.fader.least));
                        }
                    })
                    .show(ui);
            });
        });
    });
    fixture.room(Vec2::new(400.0, 40.0)).settle();
    let (region, least) = shown.get();
    assert!(region.height() + 0.5 >= least, "the fader region keeps its least length: {region:?} against {least}");
    let name = fixture.by_label("Audio 0").expect("the name shows").rect;
    assert!(name.min.y >= region.max.y, "the strip's name stands under its fader, not over it: {name:?} against {region:?}");
}

/// Production's Audio Track Mixer, shorter than its strips, kept them whole and scrolled them down; the port's mixer
/// (a scrolling stack beside a gutter in a row, over a footer bar) cut them at the bar with nothing to scroll.
#[trial]
fn a_mixer_over_a_footer_bar_scrolls_its_strips_down_to_their_names() {
    let mut fixture = Fixture::new(move |ui| {
        Stack::new()
            .fill()
            .footer(|ui, _| {
                Text::new("Transport").show(ui);
            })
            .show(ui, |ui, _| {
                Row::new().fill().show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        Text::new("Gutter").show(ui);
                    });
                    Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, _| {
                        StripRow::new("Mixer").show(ui, &[0, 1], |ui, index| {
                            ChannelStrip::new(["A1", "A2"][index], format!("Audio {index}"))
                                .routing(|ui, _| {
                                    for line in ["Input", "Output"] {
                                        Text::new(line).show(ui);
                                    }
                                })
                                .pan(|ui, _| {
                                    for line in ["Pan", "Left", "Right"] {
                                        Text::new(line).show(ui);
                                    }
                                })
                                .mode(|ui, _| {
                                    Text::new("Read").show(ui);
                                })
                                .fader_meter(|ui, _| {
                                    Stack::new().fill().show(ui, |ui, _| Text::new("Fader").show(ui));
                                })
                                .show(ui);
                        });
                    });
                });
            });
    });
    fixture.room(Vec2::new(400.0, 120.0)).settle();
    let at_rest = fixture.by_label("Audio 0").expect("the name shows").rect;
    assert!(at_rest.min.y >= 120.0, "the strips need more height than the view: their names start under it at {at_rest:?}");
    fixture.frame(vec![pointer::moved(Pos2::new(200.0, 40.0)), pointer::wheel(-10000.0)]).settle();
    let name = fixture.by_label("Audio 0").expect("the name shows");
    let bar = fixture.by_label("Transport").expect("the bar shows").rect;
    let seen = fixture.visible(&name).map_or(Rect::NOTHING, |seen| seen.rect);
    assert!(seen.height() + 0.5 >= name.rect.height(), "scrolled down, the strip's name is in view: {seen:?} of {:?}", name.rect);
    assert!(name.rect.max.y <= bar.min.y + 0.5, "the strip's name stands over the footer bar: {:?} against {bar:?}", name.rect);
}

/// A row of strips with every region settles: once it has, each frame runs one pass, as a frame with nothing new does,
/// for a Clip Mixer's shared row of clip strips and a Track Mixer's row of track strips.
#[trial]
fn a_settled_strip_row_runs_one_pass_a_frame() {
    for (kind, share) in [(StripKind::Clip, true), (StripKind::Track, false)] {
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, _| {
                StripRow::new("Mixer").share(share).show(ui, &[0, 1, 2], |ui, index| {
                    ChannelStrip::new(["A1", "A2", "A3"][index], format!("Audio {index}"))
                        .kind(kind)
                        .pan(|ui, _| {
                            Text::new("Pan").show(ui);
                        })
                        .mode(|ui, _| {
                            Text::new("Read").show(ui);
                        })
                        .switches(|ui, _| {
                            for label in ["M", "S"] {
                                Button::new(label).show(ui);
                            }
                        })
                        .fader_meter(|ui, _| {
                            Stack::new().fill().show(ui, |ui, _| Text::new("Fader").show(ui));
                        })
                        .value(|ui, _| {
                            Text::new("0.0").show(ui);
                        })
                        .show(ui);
                });
            });
        });
        fixture.room(Vec2::new(300.0, 400.0)).settle();
        let passes: Vec<usize> = (0..4).map(|_| fixture.frame(Vec::new()).passes()).collect();
        assert!(passes.iter().all(|passes| *passes == 1), "{kind:?} strips: the settled row's frames each run one pass: {passes:?}");
    }
}

/// The tops of a strip's mode and pan regions, as a strip of `kind` draws them.
fn mode_and_pan_tops(kind: StripKind) -> (f32, f32) {
    let mut fixture = Fixture::new(move |ui| {
        ChannelStrip::new("A1", "Audio")
            .kind(kind)
            .pan(|ui, _| {
                Text::new("Pan").show(ui);
            })
            .mode(|ui, _| {
                Text::new("Mode").show(ui);
            })
            .show(ui);
    });
    fixture.room(Vec2::new(180.0, 300.0)).settle();
    let top = |label: &str| fixture.by_label(label).expect("the region shows").rect.min.y;
    (top("Mode"), top("Pan"))
}

/// The tops of each strip's mode region in one row: the first strip has a tall pan, the second an empty one (the Mix
/// strip's), the third a short one.
fn mode_tops_in_a_row() -> Vec<f32> {
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, _| {
            StripRow::new("Mixer").show(ui, &[0, 1, 2], |ui, index| {
                ChannelStrip::new(["A1", "Mix", "A2"][index], "Audio")
                    .pan(move |ui, _| match index {
                        0 => {
                            for line in ["Pan", "Centre", "LFE"] {
                                Text::new(line).show(ui);
                            }
                        }
                        1 => {}
                        _ => {
                            Text::new("Balance").show(ui);
                        }
                    })
                    .mode(move |ui, _| {
                        Text::new(format!("Mode {index}")).show(ui);
                    })
                    .show(ui);
            });
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    (0..3).map(|index| fixture.by_label(&format!("Mode {index}")).expect("the mode shows").rect.min.y).collect()
}

/// The strips of a row share each section's height (`SectionGroup`), as production's fixed sections: a strip whose pan
/// is empty or shorter keeps the tallest pan's room, so every strip's mode, and the fader under it, starts level.
#[trial]
fn strips_in_a_row_start_each_section_level_whatever_a_strip_lacks() {
    let tops = mode_tops_in_a_row();
    assert!(tops.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.5), "the strips' modes start level: {tops:?}");
}

/// A clip's strip heads with its automation mode over its pan, as the Clip Mixer draws it; a track's strip keeps its
/// mode under its pan.
#[trial]
fn a_clip_strip_heads_with_its_mode_and_a_track_strip_keeps_it_under_its_pan() {
    let (mode, pan) = mode_and_pan_tops(StripKind::Clip);
    assert!(mode < pan, "a clip strip's mode is over its pan: {mode} against {pan}");
    let (mode, pan) = mode_and_pan_tops(StripKind::Track);
    assert!(pan < mode, "a track strip's mode is under its pan: {mode} against {pan}");
}

/// A strip's slots are a rack of dense rows: a button there stands shorter than the same button in the strip's pan
/// region, so the strip shows its slots at a glance.
#[trial]
fn a_slot_button_stands_shorter_than_the_same_button_elsewhere_in_the_strip() {
    let mut fixture = Fixture::new(move |ui| {
        StripRow::new("Mixer").show(ui, &[0], |ui, _| {
            ChannelStrip::new("A1", "Audio 1")
                .slots(|ui, _| {
                    Button::new("Slot").show(ui);
                })
                .pan(|ui, _| {
                    Button::new("Pan").show(ui);
                })
                .show(ui);
        });
    });
    fixture.room(Vec2::new(400.0, 600.0)).settle();
    let height = |label: &str| fixture.by_label(label).expect("the button shows").rect.height();
    let (slot, pan) = (height("Slot"), height("Pan"));
    assert!(slot < pan, "a slot stands shorter than a button outside the rack: {slot} against {pan}");
}

/// A clip strip in a short Clip Mixer fits its whole fader in the strip: the track ends above the strip's value, so the
/// scale compresses to the room and keeps its floor rather than losing its bottom under the value.
#[trial]
fn a_short_clip_strip_shows_its_whole_fader_above_the_value() {
    use craft_audio::ui::controls::Fader;
    use craft_audio::ui::mixer::fader_meter;
    use craft_ui::contract::Bind;
    use craft_ui::value_drag::SliderScale;
    const TAPER: [(f64, f64); 4] = [(-96.0, 0.0), (-20.0, 0.38), (0.0, 0.76), (15.0, 1.0)];
    let mut fixture = Fixture::new(move |ui| {
        // A Clip Mixer's row scrolls only sideways, so its strips fit the room's height.
        Stack::new().fill().scroll(Scroll::horizontal()).show(ui, |ui, _| {
            StripRow::new("Clip Mixer").share(true).show(ui, &[0], |ui, _| {
                ChannelStrip::new("A1", "Audio 1")
                    .kind(StripKind::Clip)
                    .mode(|ui, _| {
                        Button::new("Read").show(ui);
                    })
                    .pan(|ui, _| {
                        Text::new("Pan").show(ui);
                    })
                    .switches(|ui, _| {
                        Button::new("M").show(ui);
                    })
                    .fader_meter(fader_meter(
                        |ui| {
                            Fader::new("Volume", Bind::given(-8.0), -96.0..=15.0)
                                .scale(SliderScale::Table(&TAPER))
                                .marks(vec![15.0, 6.0, 0.0, -6.0, -12.0, -20.0, -30.0, -40.0, -60.0, -96.0])
                                .thin_marks(vec![15.0, 0.0, -12.0, -30.0, -96.0])
                                .floor_text("−∞".into())
                                .unit("dB".into())
                                .show(ui);
                        },
                        |ui| {
                            Stack::new().fill().show(ui, |ui, _| Text::new("Meter").show(ui));
                        },
                    ))
                    .value(|ui, _| {
                        Text::new("-8.0").show(ui);
                    })
                    .show(ui);
            });
        });
    });
    fixture.room(Vec2::new(120.0, 200.0)).settle();
    let texts = fixture.texts();
    let run = |text: &str| texts.iter().find(|run| run.text == text).map(|run| run.rect);
    let value = run("-8.0").expect("the value shows");
    let floor = run("−∞").expect("the scale keeps its floor label");
    assert!(floor.bottom() <= value.top(), "the scale's floor stands above the strip's value: floor {floor:?}, value {value:?}");
}

/// The rects of the last slot and of the strip's name in a strip whose slots need more height than the view gives.
fn tall_strip_rects() -> (Rect, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::both()).show(ui, |ui, _| {
            StripRow::new("Mixer").show(ui, &[0, 1], |ui, index| {
                ChannelStrip::new(["A1", "A2"][index], format!("Audio {index}"))
                    .slots(move |ui, _| {
                        for slot in 0..12 {
                            Text::new(format!("Slot {index}.{slot}")).show(ui);
                        }
                    })
                    .pan(|ui, _| {
                        Text::new("Pan").show(ui);
                    })
                    .show(ui);
            });
        });
    });
    fixture.room(Vec2::new(400.0, 160.0)).settle();
    let rect = |label: &str| fixture.by_label(label).expect("the part shows").rect;
    (rect("Slot 0.11"), rect("Audio 0"))
}

/// A mixer keeps its strips at least their content's height and scrolls them when the view is shorter; a strip
/// that took only the view's height painted its footer (the track name) over its upper sections.
#[trial]
fn a_strip_taller_than_the_view_keeps_its_content_height_and_scrolls() {
    let (last_slot, name) = tall_strip_rects();
    assert!(name.min.y >= last_slot.max.y, "the strip's name stands under its last slot, not over it: {name:?} against {last_slot:?}");
}
