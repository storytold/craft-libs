//! Trials of mixer strip layout and culling.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::controls::Fader;
use craft_audio::ui::meter::{ChannelLevel, MeterBridge, MeterLook};
use craft_audio::ui::mixer::{
    ChannelStrip, NameTurn, RouteCablesStyle, RouteKind, StripKind, StripLayout, StripRoute, StripRow, StripWidth, fader_meter,
};
use craft_ui::buttons::Button;
use craft_ui::choice::{Switch, SwitchLook};
use craft_ui::contract::{Bind, Gap, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::{Env, Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, is_measuring, pointer, trial};
use craft_ui::value_drag::{AngleDial, DialSize};
use egui::{Pos2, Rect, Shape, Vec2, pos2};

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
                shown.borrow_mut()[index] = response.response.rect;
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
                shown.set(strip.show(ui).response.rect);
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

/// The bounds of the access node keyed `key` in the latest tree.
fn keyed(fixture: &Fixture, key: &str) -> Option<Rect> {
    fixture.tree().find_key(key).first().and_then(|node| fixture.target(*node)).map(|target| target.rect)
}

/// A sideways wheel turn of `dx` points: a negative one scrolls towards the row's end.
fn sideways_wheel(dx: f32) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(dx, 0.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    }
}

/// The widths of a desk row's leading strips: the master, then one of each width; the rest are narrow.
const DESK_WIDTHS: [StripWidth; 4] = [StripWidth::MasterNarrow, StripWidth::Narrow, StripWidth::Wide, StripWidth::Large];

/// A desk row keyed `mixer` with its master fixed, as the desk host shows it, and what the trials read of it.
struct DeskRow {
    fixture: Fixture,
    /// Each strip's rect in the latest pass; `Rect::NOTHING` for a strip the row did not run.
    rects: StripRects,
    /// The row's reported scroll offset.
    scroll: Rc<Cell<f32>>,
    /// The id of the strip to reveal, taken by the next pass: a request is sent once.
    reveal: Rc<Cell<Option<u64>>>,
    /// Whether the row reported a reveal still in flight in the latest pass.
    revealing: Rc<Cell<bool>>,
}

fn desk_row(count: usize, routes: Vec<StripRoute>) -> DeskRow {
    let rects = Rc::new(RefCell::new(vec![Rect::NOTHING; count]));
    let scroll = Rc::new(Cell::new(0.0));
    let reveal = Rc::new(Cell::new(None));
    let revealing = Rc::new(Cell::new(false));
    let (shown, offset, request, in_flight) = (Rc::clone(&rects), Rc::clone(&scroll), Rc::clone(&reveal), Rc::clone(&revealing));
    let ids: Vec<u64> = (0..count as u64).collect();
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().iter_mut().for_each(|rect| *rect = Rect::NOTHING);
        let reveal = request.take();
        // The row stands in a body that scrolls only along y; it scrolls its own strips sideways.
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            let mut row = StripRow::new("Mixer").automation_key("mixer").fixed(1).routes(routes.clone());
            if let Some(id) = reveal {
                row = row.reveal(id);
            }
            let out = row.show(ui, &ids, |ui, index| {
                let width = DESK_WIDTHS.get(index).copied().unwrap_or(StripWidth::Narrow);
                let strip = ChannelStrip::new(format!("A{index}"), format!("Channel {index}"))
                    .layout(StripLayout::Desk)
                    .width(width)
                    .automation_key(format!("mixer.{index}"))
                    .head(move |ui, _| {
                        Text::new(format!("{index}")).show(ui);
                    })
                    .switches(move |ui, _| {
                        Button::new(format!("Solo {index}")).show(ui);
                    })
                    .show(ui);
                if !is_measuring(ui.ctx()) {
                    shown.borrow_mut()[index] = strip.response.rect;
                }
            });
            offset.set(out.scroll);
            in_flight.set(out.revealing);
        });
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    DeskRow { fixture, rects, scroll, reveal, revealing }
}

/// An automation client holds a request on a strip scrolled out of view while the row reveals it: the row reports the
/// reveal in flight until the pass that runs the strip in view, so the strip's controls have access nodes when it
/// stops (journeys 3 and 14: `mixer.1.select` after the row scrolled to strip 6).
#[trial]
fn a_row_reports_its_reveal_until_the_revealed_strip_has_access_nodes() {
    let DeskRow { mut fixture, reveal, revealing, scroll, rects } = desk_row(43, Vec::new());
    let solo = |fixture: &Fixture| fixture.by_label("Solo 42").map(|node| node.rect);
    assert!(solo(&fixture).is_none() && !revealing.get(), "the far strip's control has no node, and nothing reveals");
    reveal.set(Some(42));
    fixture.frame(Vec::new());
    assert!(revealing.get(), "the pass that asks for the reveal reports it in flight");
    for _ in 0..600 {
        if !revealing.get() {
            break;
        }
        fixture.frame(Vec::new());
    }
    assert!(!revealing.get(), "the reveal ends");
    let view = keyed(&fixture, "mixer.scroll").expect("the strips' view");
    let control = solo(&fixture).expect("the pass that ends the reveal gives the strip's control its node");
    let strip = rects.borrow()[42];
    assert!(view.expand(0.5).contains_rect(strip), "and the whole strip shows in the view: {strip:?} in {view:?}");
    assert!(strip.contains(control.center()), "with the control on it: {control:?} on {strip:?}");

    // Back the other way: a strip before the view (journey 14).
    let first = |fixture: &Fixture| fixture.by_label("Solo 1").map(|node| node.rect);
    assert!(first(&fixture).is_none(), "the first scrolled strip is out of view");
    let far = scroll.get();
    reveal.set(Some(1));
    fixture.frame(Vec::new());
    assert!(revealing.get(), "the reveal of a strip before the view is in flight");
    for _ in 0..600 {
        if !revealing.get() {
            break;
        }
        fixture.frame(Vec::new());
    }
    assert!(!revealing.get() && scroll.get() < far, "the row scrolls back: {far} then {}", scroll.get());
    let control = first(&fixture).expect("the strip before the view runs once revealed");
    let strip = rects.borrow()[1];
    assert!(view.expand(0.5).contains_rect(strip), "and the whole strip shows in the view: {strip:?} in {view:?}");
    assert!(strip.contains(control.center()), "with its control on it: {control:?} on {strip:?}");

    // A short way: the row scrolled just past strip 1 (journey 14's offset).
    fixture.frame(vec![pointer::moved(view.center()), sideways_wheel(-41.0)]).settle();
    let near = scroll.get();
    assert!(near > 0.0 && first(&fixture).is_none(), "a short scroll hides strip 1: {near}");
    reveal.set(Some(1));
    fixture.frame(Vec::new());
    for _ in 0..600 {
        if !revealing.get() {
            break;
        }
        fixture.frame(Vec::new());
    }
    assert!(scroll.get() < near && first(&fixture).is_some(), "the row scrolls back to strip 1 and runs it: {near} then {}", scroll.get());
}

/// A desk row beside a column of its own width (a mixer's effects column) in a row that fills the window: the strips
/// scroll in what the column leaves, and the column shows whole at its width inside the window (K04: production's
/// effects column kept its width and the strips scrolled under a bar).
#[trial]
fn a_desk_row_beside_a_column_scrolls_its_strips_in_what_the_column_leaves() {
    use craft_ui::contract::{LeastWidth, Sizing};
    let column = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&column);
    let ids: Vec<u64> = (0..12).collect();
    let mut fixture = Fixture::new(move |ui| {
        // The desk stands in a body that scrolls only along y, as the mixer panel's.
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            Row::new().sizing(Sizing::Fill).gap(Gap::None).show(ui, |ui, _| {
                StripRow::new("Mixer").automation_key("mixer").fixed(1).show(ui, &ids, |ui, index| {
                    let width = if index == 0 { StripWidth::MasterNarrow } else { StripWidth::Narrow };
                    ChannelStrip::new(format!("A{index}"), format!("Channel {index}"))
                        .layout(StripLayout::Desk)
                        .width(width)
                        .switches(move |ui, _| {
                            Button::new(format!("Solo {index}")).show(ui);
                        })
                        .show(ui);
                });
                let shown = Stack::new().sizing(Sizing::RoleWidth(LeastWidth::StripLarge)).show(ui, |ui, _| {
                    Text::new("Effects").show(ui);
                });
                if !is_measuring(ui.ctx()) {
                    seen.set(shown.output.rect);
                }
            });
        });
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    let effects = column.get();
    let view = keyed(&fixture, "mixer.scroll").expect("the strips' view");
    assert!(effects.width() > 0.0 && room.expand(0.5).contains_rect(effects), "the column shows whole in the window: {effects:?}");
    assert!(view.right() <= effects.left() + 0.5, "the strips' view ends where the column starts: {view:?}, {effects:?}");
    let last = fixture.by_label("Solo 11");
    assert!(last.is_none_or(|node| !view.contains(node.rect.center())), "the last strip is past the view, to scroll to");
}

/// Production LoopCraft's mixer showed its master and its first inserts whole in a narrow docked column
/// (`mixer.rs:44-46`), each control inside its strip; strips as wide as a console's left the third one out of view.
/// Guards the desk's width roles, and the controls' own least widths against the narrowest of them.
#[trial]
fn a_desks_narrow_strips_hold_their_controls_and_stand_whole_beside_the_master() {
    const STRIPS: usize = 5;
    let rects = Rc::new(RefCell::new(vec![Rect::NOTHING; STRIPS]));
    let shown = Rc::clone(&rects);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            StripRow::new("Mixer").automation_key("mixer").fixed(1).show(ui, &[0, 1, 2, 3, 4], |ui, index| {
                let key = move |what: &str| format!("mixer.{index}.{what}");
                let strip = ChannelStrip::new("Strip", "Insert")
                    .layout(StripLayout::Desk)
                    .width(if index == 0 { StripWidth::MasterNarrow } else { StripWidth::Narrow })
                    .name_turn(NameTurn::Upward)
                    .switches(move |ui, _| {
                        let _ = Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Audible").automation_key(key("mute")).show(ui);
                    })
                    .pan(move |ui, _| {
                        let _ = with_env(
                            ui,
                            |overrides| {
                                overrides.values.set(DialSize::Small);
                            },
                            |ui| AngleDial::new(Bind::given(0.0)).range(-1.0..=1.0).label("Panning").automation_key(key("pan")).show(ui),
                        );
                    })
                    .value(move |ui, _| {
                        let _ = Button::new("-36.5").tight().automation_key(key("peak")).show(ui);
                    })
                    .fader_meter(fader_meter(
                        move |ui| {
                            let _ = Fader::new("Volume", Bind::given(0.0), -60.0..=6.0).automation_key(key("volume")).show(ui);
                        },
                        |ui| {
                            let levels = [ChannelLevel { level: -12.0, peak: None }; 2];
                            let desk = |ui: &mut egui::Ui| MeterBridge::new("Level", &levels).show(ui);
                            let _ = with_env(
                                ui,
                                |overrides| {
                                    overrides.values.set(MeterLook::Desk);
                                },
                                desk,
                            );
                        },
                    ))
                    .show(ui);
                if !is_measuring(ui.ctx()) {
                    shown.borrow_mut()[index] = strip.response.rect;
                }
            });
        });
    });
    fixture.room(Vec2::new(300.0, 400.0)).settle();
    let strips = rects.borrow().clone();
    assert!(strips[0].width() > strips[1].width(), "the master is wider than its strips: {strips:?}");
    for (index, strip) in strips.iter().enumerate() {
        assert!(strip.right() <= 300.0, "strip {index} stands whole in the column: {strip:?}");
        for what in ["mute", "pan", "peak", "volume"] {
            let control = keyed(&fixture, &format!("mixer.{index}.{what}")).unwrap_or_else(|| panic!("strip {index} shows its {what}"));
            let inside = control.left() + 0.5 >= strip.left() && control.right() <= strip.right() + 0.5;
            assert!(inside, "the {what} of strip {index} stands inside it: {control:?} in {strip:?}");
            if matches!(what, "pan" | "peak") {
                let offset = (control.center().x - strip.center().x).abs();
                assert!(offset <= 1.0, "the {what} of strip {index} sits on its centre line: {control:?} in {strip:?}");
            }
        }
    }
}

/// A fixed master followed by a short source name, a longer destination name and a third insert.
/// The source's empty routing slot must leave it the same fader travel as its neighbours.
#[trial]
fn a_desks_turned_names_and_empty_source_keep_the_faders_level() {
    let mut fixture = Fixture::new(|ui| {
        Stack::new().fill().show(ui, |ui, _| {
            StripRow::new("Mixer").fixed(1).show(ui, &[0, 1, 2, 3], |ui, index| {
                let name = ["Master", "Kick", "Snare and clap", "Bass"][index];
                ChannelStrip::new(name, name)
                    .layout(StripLayout::Desk)
                    .width(if index == 0 { StripWidth::MasterNarrow } else { StripWidth::Narrow })
                    .name_turn(NameTurn::Upward)
                    .switches(move |ui, _| {
                        let _ =
                            Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Audible").automation_key(format!("mute.{index}")).show(ui);
                    })
                    .fader_meter(move |ui, _| {
                        let _ = Fader::new("Volume", Bind::given(0.0), -60.0..=6.0).automation_key(format!("volume.{index}")).show(ui);
                    })
                    .routing(move |ui, _| {
                        if index != 1 {
                            let _ = Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Send").show(ui);
                        }
                    })
                    .show(ui);
            });
        });
    });
    fixture.room(Vec2::new(300.0, 400.0)).settle();
    let control = |what: &str, index: usize| keyed(&fixture, &format!("{what}.{index}")).expect("the control shows");
    let mute = control("mute", 0);
    let source = control("volume", 1);
    for index in 1..4 {
        let switch = control("mute", index);
        let fader = control("volume", index);
        assert!((mute.top() - switch.top()).abs() <= 0.5, "the switches line up: {mute:?}, {switch:?}");
        assert!((source.top() - fader.top()).abs() <= 0.5, "the faders start level: {source:?}, {fader:?}");
        assert!((source.bottom() - fader.bottom()).abs() <= 0.5, "the faders end level: {source:?}, {fader:?}");
    }
}

/// A one-shot forward reveal reaches a distant strip before a wheel has built it.
#[trial]
fn a_forward_reveal_reaches_the_last_unbuilt_mixer_strip() {
    assert_forward_reveal(43);
}

/// With strips past it, a revealed interior strip aligns without the row's end clamping it.
#[trial]
fn a_forward_reveal_reaches_an_unbuilt_interior_mixer_strip() {
    assert_forward_reveal(61);
}

fn assert_forward_reveal(count: usize) {
    let DeskRow { mut fixture, rects, scroll, reveal, .. } = desk_row(count, Vec::new());
    let master = rects.borrow()[0];
    assert_eq!(rects.borrow()[42], Rect::NOTHING);
    reveal.set(Some(42));
    fixture.frame(Vec::new()).idle(120).settle();
    let view = keyed(&fixture, "mixer.scroll").expect("strip viewport");
    let target = rects.borrow()[42];
    assert!(scroll.get() > 0.5, "forward reveal offset {}", scroll.get());
    assert!(target != Rect::NOTHING && target.left() + 0.5 >= view.left() && target.right() <= view.right() + 0.5, "strip 42 {target:?} in {view:?}");
    assert!((rects.borrow()[0].left() - master.left()).abs() < 0.5);
}

/// Production's mixer kept its master strip still while the tracks scrolled, and scrolled a newly selected track into
/// view; a row in the caller's scroll body would scroll the master away, and a reveal that missed left the track
/// unseen.
#[trial]
fn a_fixed_strip_stays_while_the_rest_scroll_and_a_revealed_strip_comes_into_view() {
    let DeskRow { mut fixture, rects, scroll, reveal, .. } = desk_row(12, Vec::new());
    let at_rest = rects.borrow().clone();
    assert!(
        at_rest[1].width() < at_rest[2].width() && at_rest[2].width() < at_rest[3].width(),
        "narrow, wide and large strips widen in turn: {:?}",
        &at_rest[1..4]
    );
    assert_eq!(at_rest[11], Rect::NOTHING, "the last strip starts out of view");
    let view = keyed(&fixture, "mixer.scroll").expect("the row keyed `mixer` keys its scroll container `mixer.scroll`");
    assert!(view.left() + 0.5 >= at_rest[0].right(), "the scrolling strips stand after the fixed one: {view:?} against {:?}", at_rest[0]);
    assert!(scroll.get().abs() < 0.5, "the row starts unscrolled: {}", scroll.get());

    fixture.frame(vec![pointer::moved(view.center()), sideways_wheel(-10000.0)]).settle();
    let scrolled = rects.borrow().clone();
    let offset = scroll.get();
    assert!(offset > 0.5, "the wheel scrolls the row's own container: {offset}");
    assert!((scrolled[0].left() - at_rest[0].left()).abs() < 0.5, "the fixed strip stays: {:?} against {:?}", scrolled[0], at_rest[0]);
    assert!(
        scrolled[11] != Rect::NOTHING && scrolled[11].x_range().intersects(view.x_range()),
        "scrolling reaches the last strip: {:?} in {view:?}",
        scrolled[11]
    );
    assert!(
        scrolled[1] == Rect::NOTHING || scrolled[1].right() <= view.left() + 0.5,
        "the first scrolling strip has left the view: {:?}",
        scrolled[1]
    );

    reveal.set(Some(1));
    // The reveal glides (the fixture runs motion at full speed and `settle` stops after a few frames of a running
    // animation): two seconds of 60 Hz frames let the glide arrive, as the body trials let theirs.
    const GLIDE_FRAMES: usize = 120;
    fixture.frame(Vec::new()).idle(GLIDE_FRAMES).settle();
    let revealed = rects.borrow().clone();
    assert!(scroll.get() < offset, "revealing an earlier strip scrolls back: {} against {offset}", scroll.get());
    assert!(
        revealed[1] != Rect::NOTHING && revealed[1].left() + 0.5 >= view.left() && revealed[1].right() <= view.right() + 0.5,
        "the revealed strip stands in the view: {:?} in {view:?}",
        revealed[1]
    );
    assert!((revealed[0].left() - at_rest[0].left()).abs() < 0.5, "the fixed strip stays: {:?} against {:?}", revealed[0], at_rest[0]);
}

/// The cables a frame painted, as their three points (the source's top, the turn onto the rail, the end), sorted from
/// the upper rail to the lower.
fn cables(shapes: &[Shape]) -> Vec<[Pos2; 3]> {
    let mut cables: Vec<[Pos2; 3]> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if !path.closed && path.points.len() == 3 => {
                let [top, turn, end] = [path.points[0], path.points[1], path.points[2]];
                (top.x == turn.x && turn.y == end.y && top.y < turn.y && turn.x != end.x).then_some([top, turn, end])
            }
            _ => None,
        })
        .collect();
    cables.sort_by(|a, b| a[1].y.total_cmp(&b[1].y));
    cables
}

/// Whether a filled mark (an arrow) covers the middle of a cable's end, between its rail and its top.
fn arrow_at(shapes: &[Shape], cable: &[Pos2; 3]) -> bool {
    let at = pos2(cable[2].x, (cable[0].y + cable[2].y) / 2.0);
    shapes.iter().any(|shape| matches!(shape, Shape::Mesh(mesh) if mesh.calc_bounds().expand(0.5).contains(at)))
}

/// Production ran its cables only between strips on screen; a route to a strip the lazy row did not build (or built
/// out of view because it holds focus) would end at a stale or empty place, or point an arrow at nothing.
#[trial]
fn a_route_to_a_strip_out_of_view_ends_at_the_view_edge_without_an_arrow() {
    let routes = vec![
        StripRoute { from: 1, to: 0, kind: RouteKind::Send, level: 1.0 },
        StripRoute { from: 1, to: 11, kind: RouteKind::Sidechain, level: 1.0 },
    ];
    let DeskRow { mut fixture, rects, .. } = desk_row(12, routes);
    let view = keyed(&fixture, "mixer.scroll").expect("the row's scroll container is keyed");
    assert_eq!(rects.borrow()[11], Rect::NOTHING, "the destination starts out of view");
    let check = |shapes: &[Shape], master: Rect, case: &str| {
        let drawn = cables(shapes);
        assert_eq!(drawn.len(), 2, "{case}: both routes are drawn: {drawn:?}");
        let (sidechain, send) = (drawn[0], drawn[1]);
        assert!(
            drawn.iter().all(|cable| cable[0].y + 0.5 >= master.bottom()),
            "{case}: the cables run under the strips, clear of their foot: {drawn:?} against {master:?}"
        );
        assert!(master.x_range().contains(send[2].x), "{case}: the send ends on the master: {send:?} against {master:?}");
        assert!(arrow_at(shapes, &send), "{case}: a cable to a strip in view ends in an arrow: {send:?}");
        assert!(
            sidechain[2].x >= view.left() - 0.5 && sidechain[2].x <= view.right() + 0.5,
            "{case}: the cable to the strip out of view ends inside the view: {sidechain:?} in {view:?}"
        );
        assert!(sidechain[2].x > sidechain[0].x, "{case}: it runs towards the view's trailing edge: {sidechain:?}");
        assert!(!arrow_at(shapes, &sidechain), "{case}: a cable to a strip out of view has no arrow: {sidechain:?}");
    };
    let master = rects.borrow()[0];
    check(&fixture.frame_shapes(), master, "unbuilt");

    // Focus a switch of the last strip, then scroll back: the row still builds that strip, past the view.
    fixture.frame(vec![pointer::moved(view.center()), sideways_wheel(-10000.0)]).settle();
    let solo = fixture.by_label("Solo 11").expect("the last strip's switch shows once scrolled to");
    fixture.access(AccessActionKind::Focus, &solo).settle();
    fixture.frame(vec![pointer::moved(view.center()), sideways_wheel(10000.0)]).settle();
    let focused = rects.borrow()[11];
    assert!(focused != Rect::NOTHING && focused.left() >= view.right() - 0.5, "the focused strip is built out of view: {focused:?} past {view:?}");
    let master = rects.borrow()[0];
    check(&fixture.frame_shapes(), master, "built out of view");
}

/// A desk strip keyed `mixer.0` with a head showing its number, its `name` turned by `turn`, and a switch under the
/// head; its rect, the press counts its head reported (one entry per pass that reported any), whether it reported a
/// head, and the longest run of an upward name (`size.length.strip_name`).
type DeskStrip = (Fixture, Rc<Cell<Rect>>, Rc<RefCell<Vec<u32>>>, Rc<Cell<bool>>, Rc<Cell<f32>>);

fn desk_strip_fixture(name: &'static str, turn: NameTurn) -> DeskStrip {
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let headed = Rc::new(Cell::new(false));
    let most = Rc::new(Cell::new(0.0));
    let (shown, log, head, run) = (Rc::clone(&rect), Rc::clone(&clicks), Rc::clone(&headed), Rc::clone(&most));
    let mut fixture = Fixture::new(move |ui| {
        run.set(Env::of(ui).tokens.size.length.strip_name);
        let out = ChannelStrip::new("A7", name)
            .layout(StripLayout::Desk)
            .name_turn(turn)
            .automation_key("mixer.0")
            .head(|ui, _| {
                Text::new("7").show(ui);
            })
            .switches(|ui, _| {
                Text::new("Mute").show(ui);
            })
            .show(ui);
        shown.set(out.response.rect);
        head.set(out.head.is_some());
        if out.head_clicks > 0 {
            log.borrow_mut().push(out.head_clicks);
        }
    });
    fixture.room(Vec2::new(400.0, 600.0)).settle();
    (fixture, rect, clicks, headed, most)
}

const LONG_NAME: &str = "Overhead drums, left and right, second room microphone pair";

/// A turned run is measured unturned: a swap of its width and height, or a wrong origin, would run the name over the
/// section under it or out of its strip.
#[trial]
fn a_turned_name_takes_a_line_of_width_and_stays_inside_its_head_section() {
    let (fixture, strip, _, _, most) = desk_strip_fixture(LONG_NAME, NameTurn::Upward);
    let (strip, name, most) = (strip.get(), keyed(&fixture, "mixer.0.name").expect("the name part is keyed"), most.get());
    let head = keyed(&fixture, "mixer.0.select").expect("the head is keyed");
    let under = fixture.by_label("Mute").expect("the switch shows").rect;
    assert!(name.height() > name.width(), "an upward name is taller than wide: {name:?}");
    assert!(strip.expand(0.5).contains_rect(name), "an upward name stays inside its strip: {name:?} in {strip:?}");
    assert!(head.expand(0.5).contains_rect(name), "an upward name stays inside its head: {name:?} in {head:?}");
    assert!(name.bottom() <= under.top() + 0.5, "an upward name stands over the next section: {name:?} against {under:?}");
    assert!(name.height() <= most + 0.5, "a long upward name is elided, no longer than its most length: {name:?} against {most}");
    assert!(name.height() + 0.5 >= most, "a name longer than its most length runs to it before it elides: {name:?} against {most}");

    let (fixture, strip, _, _, _) = desk_strip_fixture(LONG_NAME, NameTurn::Level);
    let (strip, name) = (strip.get(), keyed(&fixture, "mixer.0.name").expect("the name part is keyed"));
    let under = fixture.by_label("Mute").expect("the switch shows").rect;
    assert!(name.width() > name.height(), "a level name is wider than tall: {name:?}");
    assert!(strip.expand(0.5).contains_rect(name), "a level name stays inside its strip: {name:?} in {strip:?}");
    assert!(name.bottom() <= under.top() + 0.5, "a level name stands over the next section: {name:?} against {under:?}");
}

/// Solo can silence a strip while it stays selected. Either orientation must reflect that change in place.
#[trial]
fn inaudible_desk_names_change_ink_without_moving_the_select_target() {
    for turn in [NameTurn::Upward, NameTurn::Level] {
        let audible = Rc::new(Cell::new(true));
        let state = Rc::clone(&audible);
        let mut fixture = Fixture::new(move |ui| {
            ChannelStrip::new("1", "Kick")
                .layout(StripLayout::Desk)
                .automation_key("mix")
                .name_turn(turn)
                .selected(true)
                .audible(state.get())
                .show(ui);
        });
        fixture.room(Vec2::new(400.0, 600.0)).settle();
        let ink = |fixture: &mut Fixture| {
            fixture
                .frame_shapes()
                .iter()
                .find_map(|shape| match shape {
                    Shape::Text(text) if text.galley.text() == "Kick" => {
                        let color = text.galley.job.sections.first()?.format.color;
                        Some(text.override_text_color.unwrap_or(if color == egui::Color32::PLACEHOLDER { text.fallback_color } else { color }))
                    }
                    _ => None,
                })
                .expect("the strip name is painted")
        };
        let normal = ink(&mut fixture);
        let head = keyed(&fixture, "mix.select").expect("the head is a target");
        audible.set(false);
        fixture.frame(Vec::new()).settle();
        assert_ne!(normal, ink(&mut fixture), "the name reflects a silenced channel");
        assert_eq!(Some(head), keyed(&fixture, "mix.select"));
        audible.set(true);
        fixture.frame(Vec::new()).settle();
        assert_eq!(normal, ink(&mut fixture), "the name returns to normal when audible");
    }
}

/// Production selected a strip on a press anywhere in its head and renamed it on a double click; a head region or name
/// that took the press, or a lost press count, would leave the host neither.
#[trial]
fn a_click_anywhere_on_the_desk_head_selects_and_a_double_click_counts_two() {
    let (mut fixture, _, clicks, headed, _) = desk_strip_fixture(LONG_NAME, NameTurn::Upward);
    assert!(headed.get(), "a desk strip reports its head");
    let head = keyed(&fixture, "mixer.0.select").expect("the head is keyed `mixer.0.select`");
    let number = fixture.by_label("7").expect("the head region shows").rect;
    let name = keyed(&fixture, "mixer.0.name").expect("the name part is keyed");
    let empty = pos2(head.right() - 2.0, number.center().y);
    assert!(!number.contains(empty) && !name.contains(empty), "the empty point is on neither the region nor the name");
    for (place, at) in [("region", number.center()), ("name", name.center()), ("empty space", empty)] {
        assert!(head.contains(at), "the {place} lies in the head: {at:?} in {head:?}");
        clicks.borrow_mut().clear();
        fixture.advance(1.0).click_at(at);
        assert_eq!(*clicks.borrow(), vec![1], "a click on the head's {place} selects once");
    }
    clicks.borrow_mut().clear();
    fixture.advance(1.0).click_at(empty).click_at(empty);
    assert_eq!(*clicks.borrow(), vec![1, 2], "a double click counts its first click, then two");
}

/// A hint well above the mixer reads before the strips run. A name with its own tooltip would replace the
/// head's action hint on hover and release, costing another pass at each transition.
#[trial]
fn hovering_and_pressing_a_desk_name_share_the_head_hint() {
    use craft_ui::contract::tooltip::hovered_hint;
    for turn in [NameTurn::Upward, NameTurn::Level] {
        let hint = Rc::new(RefCell::new(None));
        let reader = Rc::clone(&hint);
        let mut fixture = Fixture::new(move |ui| {
            *reader.borrow_mut() = hovered_hint(ui.ctx());
            let _ = ChannelStrip::new("A7", LONG_NAME).layout(StripLayout::Desk).name_turn(turn).automation_key("mixer.0").show(ui);
        });
        fixture.room(Vec2::new(400.0, 600.0)).settle();
        let name = keyed(&fixture, "mixer.0.name").expect("the strip name is shown").center();
        fixture.frame(vec![pointer::moved(name)]);
        let arrived = hint.borrow().clone().expect("the hint reaches the reader on arrival");
        assert!(arrived.contains(LONG_NAME), "the hint includes the full name: {arrived}");
        fixture.frame(Vec::new());
        let idle = fixture.passes();
        for event in [pointer::press(name), pointer::release(name)] {
            fixture.frame(vec![event]);
            assert_eq!(hint.borrow().as_deref(), Some(arrived.as_ref()), "the hint stays on the head");
            assert_eq!(fixture.passes(), idle, "a press over the name needs no extra hint pass");
        }
    }
}

/// A desk strip's head and its keyed fader say what a press on them does (L-196) with no words from the host: both
/// nodes are hinted, so an agent reading the tree finds them explained. The host's words take the defaults' place.
#[trial]
fn a_desk_strips_head_and_fader_are_hinted_by_default_or_by_the_host() {
    use craft_audio::ui::controls::Fader;
    use craft_audio::ui::mixer::fader_meter;
    use craft_ui::contract::Bind;
    fn shown(host: bool) -> Vec<(String, bool, Option<String>)> {
        let mut fixture = Fixture::new(move |ui| {
            let fader = move |ui: &mut egui::Ui| {
                let fader = Fader::new("Volume", Bind::given(0.0), -96.0..=15.0).reset(0.0).automation_key("mix.1.volume");
                let _ = if host { fader.tooltip("Host fader words") } else { fader }.show(ui);
            };
            let strip = ChannelStrip::new("Mix", "Bass").layout(StripLayout::Desk).automation_key("mix.1").fader_meter(fader_meter(fader, |_| {}));
            let _ = if host { strip.head_hint("Host head words") } else { strip }.show(ui);
        });
        fixture.room(Vec2::new(300.0, 500.0)).settle();
        let tree = fixture.tree();
        ["mix.1.select", "mix.1.volume"]
            .into_iter()
            .map(|key| {
                let node = *tree.find_key(key).first().unwrap_or_else(|| panic!("{key} is shown"));
                (key.to_owned(), tree.hinted(node), tree.description_of(node).map(str::to_owned))
            })
            .collect()
    }
    for (key, hinted, _) in shown(false) {
        assert!(hinted, "{key} is hinted without the host's words");
    }
    let hosted = shown(true);
    assert!(hosted.iter().all(|(_, hinted, _)| *hinted), "{hosted:?}");
    let head = hosted[0].2.as_deref().unwrap_or_default();
    assert!(head.contains("Host head words"), "the host's head words replace the default: {head:?}");
}

/// The name of the group node `key` sits in: its nearest ancestor with the group role.
fn group_of(fixture: &Fixture, key: craft_ui::testing::access::NodeKey) -> Option<String> {
    let tree = fixture.tree();
    std::iter::successors(tree.parent_of_key(key), |at| tree.parent_of_key(*at))
        .find(|at| tree.role_of(*at) == Some(craft_ui::contract::Role::GROUP))
        .map(|at| tree.name_of(at).unwrap_or_default().to_owned())
}

/// Each strip, in either layout, is a group named by its track with its own controls in it, so a control is named by
/// what it is within the strip rather than repeating the track (LoopCraft #108: mixer strips as groups).
#[trial]
fn a_strip_is_a_group_named_by_its_track_holding_its_controls() {
    for layout in [StripLayout::Console, StripLayout::Desk] {
        let mut fixture = Fixture::new(move |ui| {
            Row::new().show(ui, |ui, _| {
                for (track, name) in [("Master", "Main"), ("Insert 1", "Drums")] {
                    ChannelStrip::new(track, name)
                        .layout(layout)
                        .switches(|ui, _| {
                            Button::new(format!("Audible {track}")).show(ui);
                        })
                        .show(ui);
                }
            });
        });
        fixture.room(Vec2::new(600.0, 600.0)).settle();
        for track in ["Master", "Insert 1"] {
            let audible = fixture.by_label(&format!("Audible {track}")).expect("the strip's control is in the tree");
            let group = group_of(&fixture, audible.node);
            assert_eq!(group.as_deref(), Some(track), "the {layout:?} strip's control sits in the group named by its track");
        }
    }
}

/// L-231: two strips side by side in a spatial roving row: Left and Right move between their faders, and Up and Down
/// step the focused fader's value. Guards against a vertical fader that kept all four arrows, so Left stepped its value
/// instead of reaching the strip before.
#[trial]
fn left_and_right_move_between_the_faders_of_a_strip_row_and_up_and_down_step_the_value() {
    use craft_behavior::Roving;
    use craft_behavior::nav::NavShape;
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    let volumes = Rc::new(RefCell::new([0.0_f64; 2]));
    let shown = Rc::clone(&volumes);
    let mut fixture = Fixture::new(move |ui| {
        Row::new().roving(Roving::new(NavShape::Spatial)).show(ui, |ui, _| {
            for index in 0..2 {
                let volumes = Rc::clone(&shown);
                ChannelStrip::new("Strip", format!("Insert {index}"))
                    .fader_meter(fader_meter(
                        move |ui| {
                            let mut volume = volumes.borrow()[index];
                            let key = format!("mixer.{index}.volume");
                            let _ = Fader::new("Volume", Bind::bound(&mut volume), -60.0..=6.0).automation_key(key).show(ui);
                            volumes.borrow_mut()[index] = volume;
                        },
                        |_| {},
                    ))
                    .show(ui);
            }
        });
    });
    fixture.room(Vec2::new(400.0, 500.0)).settle();
    let node = |fixture: &Fixture, key: &str| fixture.tree().find_key(key).first().copied().unwrap_or_else(|| panic!("{key} shows"));
    let second = node(&fixture, "mixer.1.volume");
    let target = fixture.target(second).expect("the second fader");
    fixture.access(AccessActionKind::Focus, &target).settle();
    assert_eq!(fixture.tree().focused_key(), second, "the second fader holds the focus");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), node(&fixture, "mixer.0.volume"), "Left reaches the fader of the strip before");
    assert_eq!(*volumes.borrow(), [0.0, 0.0], "Left moved the focus and stepped no value");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let stepped = *volumes.borrow();
    assert!(stepped[0] > 0.0 && stepped[1] == 0.0, "Up raised the focused fader only: {stepped:?}");
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), second, "Right comes back to the second fader");
}

/// L-239: a desk row of twenty strips, its master fixed, in a spatial roving row too narrow for most of them. Right
/// walks the faders to the last strip and Left back to the master, each fader in view once it has the focus. Guards
/// against a move that saw only the strips the row built, so Right from the last strip in view fell to its own mute.
#[trial]
fn left_and_right_walk_the_faders_of_strips_the_row_has_not_built() {
    walk_faders(false);
}

/// A memoized body and the lazy strip around it can report the same focus stops to the scroll area.
/// The next strip is outside both, in either direction.
#[trial]
fn left_and_right_walk_past_the_last_visible_memoized_strip() {
    walk_faders(true);
}

fn walk_faders(memo: bool) {
    use craft_behavior::Roving;
    use craft_behavior::nav::NavShape;
    use egui::{Key, Modifiers};
    const STRIPS: usize = 20;
    let ids: Vec<u64> = (0..STRIPS as u64).collect();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            Row::new().roving(Roving::new(NavShape::Spatial)).show(ui, |ui, _| {
                StripRow::new("Mixer").automation_key("mixer").fixed(1).show(ui, &ids, |ui, index| {
                    let draw = |at: &mut usize, ui: &mut egui::Ui| {
                        let index = *at;
                        let key = move |what: &str| format!("mixer.{index}.{what}");
                        ChannelStrip::new("Strip", format!("Insert {index}"))
                            .layout(StripLayout::Desk)
                            .width(if index == 0 { StripWidth::MasterNarrow } else { StripWidth::Narrow })
                            .switches(move |ui, _| {
                                let _ = Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Audible").automation_key(key("mute")).show(ui);
                            })
                            .fader_meter(fader_meter(
                                move |ui| {
                                    let _ = Fader::new("Volume", Bind::given(0.0), -60.0..=6.0).automation_key(key("volume")).show(ui);
                                },
                                |_| {},
                            ))
                            .show(ui);
                    };
                    if memo {
                        craft_ui::contract::MemoView::new(("strip", index), index, draw).shown_out_of_view().show(ui);
                    } else {
                        let mut at = index;
                        draw(&mut at, ui);
                    }
                });
            });
        });
    });
    fixture.room(Vec2::new(300.0, 400.0)).settle();
    assert!(keyed(&fixture, "mixer.19.volume").is_none(), "the last strip starts unbuilt");
    let master = fixture.tree().find_key("mixer.0.volume").first().copied().expect("the master's fader shows");
    let target = fixture.target(master).expect("the master's fader");
    fixture.access(AccessActionKind::Focus, &target).settle();
    let focused_in_view = |fixture: &Fixture, index: usize| {
        let key = format!("mixer.{index}.volume");
        let node = fixture.tree().find_key(&key).first().copied().unwrap_or_else(|| panic!("{key} shows"));
        assert_eq!(fixture.tree().focused_key(), node, "{key} holds the focus");
        let fader = keyed(fixture, &key).expect("the focused fader has a node");
        let view = if index == 0 {
            Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 400.0))
        } else {
            keyed(fixture, "mixer.scroll").expect("the strips' view")
        };
        assert!(view.expand(0.5).contains_rect(fader), "{key} shows in the view: {fader:?} in {view:?}");
    };
    focused_in_view(&fixture, 0);
    for index in 1..STRIPS {
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        focused_in_view(&fixture, index);
    }
    for index in (0..STRIPS - 1).rev() {
        fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
        focused_in_view(&fixture, index);
    }
}

/// A master and one insert with full control-sized dials. The master and insert have different widths.
fn pan_desk(widths: [StripWidth; 2], density: craft_theme::Size, pair: bool) -> Fixture {
    use craft_behavior::Roving;
    use craft_behavior::nav::NavShape;
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |scope| {
                scope.values.set(DialSize::Control);
            },
            |ui| {
                Row::new().fill().roving(Roving::new(NavShape::Spatial)).show(ui, |ui, _| {
                    StripRow::new("Mixer").fixed(1).show(ui, &[0, 1], |ui, index| {
                        let key = move |what: &str| format!("mixer.{index}.{what}");
                        ChannelStrip::new("Strip", "Channel")
                            .layout(StripLayout::Desk)
                            .width(widths[index])
                            .pair_pan_dials(pair)
                            .pan(move |ui, _| {
                                let _ = AngleDial::new(Bind::given(0.0)).label("Pan").automation_key(key("pan")).show(ui);
                            })
                            .under_pan(move |ui, _| {
                                let _ = AngleDial::new(Bind::given(0.0)).label("Width").automation_key(key("width")).show(ui);
                            })
                            .fader_meter(move |ui, _| {
                                let _ = Fader::new("Volume", Bind::given(0.0), -60.0..=6.0).automation_key(key("volume")).show(ui);
                            })
                            .show(ui);
                    });
                });
            },
        );
    });
    fixture.density(density).room(Vec2::new(400.0, 600.0)).settle();
    fixture
}

#[trial]
fn desk_dials_share_a_row_only_when_both_fit_and_give_the_fader_the_space() {
    use craft_theme::Size;
    use egui::{Key, Modifiers};
    let wide = [StripWidth::MasterWide, StripWidth::Wide];
    let large = [StripWidth::MasterLarge, StripWidth::Large];
    for (widths, density) in [(wide, Size::Compact), (large, Size::Comfortable)] {
        let stacked = pan_desk(widths, density, false);
        let mut paired = pan_desk(widths, density, true);
        let controls = |desk: &Fixture, index: usize| {
            ["pan", "width", "volume"].map(|what| keyed(desk, &format!("mixer.{index}.{what}")).expect("strip control"))
        };
        for index in 0..2 {
            let [before_pan, before_width, before_fader] = controls(&stacked, index);
            let [pan, width, fader] = controls(&paired, index);
            assert!(before_pan.bottom() <= before_width.top());
            assert!(pan.right() < width.left() && pan.y_range() == width.y_range(), "{pan:?} and {width:?}");
            assert_eq!(pan.size(), before_pan.size());
            assert_eq!(width.size(), before_width.size());
            assert!(fader.height() > before_fader.height(), "{fader:?} after {before_fader:?}");
        }
        let target = paired.target(node_keyed(&paired, "mixer.1.pan")).expect("pan");
        paired.access(AccessActionKind::Focus, &target).settle();
        paired.key(Key::ArrowRight, Modifiers::NONE).settle();
        assert_eq!(paired.tree().focused_key(), node_keyed(&paired, "mixer.1.width"));
    }
    // Comfortable dials need more room than a Wide insert offers. Keep its master in step.
    let desk = pan_desk(wide, Size::Comfortable, true);
    for index in 0..2 {
        let pan = keyed(&desk, &format!("mixer.{index}.pan")).expect("pan");
        let width = keyed(&desk, &format!("mixer.{index}.width")).expect("width");
        assert!(pan.bottom() <= width.top(), "{pan:?} over {width:?}");
    }
}

/// A spatial roving row of two desk strips keyed `mixer.<n>`, each with a mute switch, a pan dial, a width dial, a
/// peak button, a fader and a send, then a button after the row; and the pan values the dials hold.
fn walked_desk() -> (Fixture, Rc<RefCell<[f64; 2]>>) {
    use craft_behavior::Roving;
    use craft_behavior::nav::NavShape;
    let pans = Rc::new(RefCell::new([0.0_f64; 2]));
    let shown = Rc::clone(&pans);
    let mut fixture = Fixture::new(move |ui| {
        Row::new().roving(Roving::new(NavShape::Spatial)).show(ui, |ui, _| {
            for index in 0..2 {
                let key = move |what: &str| format!("mixer.{index}.{what}");
                let pans = Rc::clone(&shown);
                ChannelStrip::new("Strip", format!("Insert {index}"))
                    .layout(StripLayout::Desk)
                    .automation_key(format!("mixer.{index}"))
                    .switches(move |ui, _| {
                        let _ = Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Audible").automation_key(key("mute")).show(ui);
                    })
                    .pan(move |ui, _| {
                        let mut pan = pans.borrow()[index];
                        let _ = AngleDial::new(Bind::bound(&mut pan)).range(-135.0..=135.0).label("Pan").automation_key(key("pan")).show(ui);
                        pans.borrow_mut()[index] = pan;
                    })
                    .under_pan(move |ui, _| {
                        let _ = AngleDial::new(Bind::given(0.0)).range(-135.0..=135.0).label("Width").automation_key(key("width")).show(ui);
                    })
                    .value(move |ui, _| {
                        let _ = Button::new("Peak").tight().automation_key(key("peak")).show(ui);
                    })
                    .fader_meter(fader_meter(
                        move |ui| {
                            let _ = Fader::new("Volume", Bind::given(0.0), -60.0..=6.0).automation_key(key("volume")).show(ui);
                        },
                        |_| {},
                    ))
                    .routing(move |ui, _| {
                        let _ = Button::new("Send").automation_key(key("send")).show(ui);
                    })
                    .show(ui);
            }
        });
        Button::new("After").show(ui);
    });
    fixture.room(Vec2::new(600.0, 1000.0)).settle();
    (fixture, pans)
}

/// The access node keyed `key`.
fn node_keyed(fixture: &Fixture, key: &str) -> craft_ui::testing::access::NodeKey {
    fixture.tree().find_key(key).first().copied().unwrap_or_else(|| panic!("{key} shows"))
}

/// A short desk shows a strip's head but hides the first control beneath it. A move into that
/// control must scroll it into view even when none of its hit area is currently visible.
#[trial]
fn down_in_a_short_strip_reveals_a_fully_hidden_control() {
    use craft_behavior::Roving;
    use craft_behavior::nav::NavShape;
    use egui::{Key, Modifiers};
    let mut fixture = Fixture::new(|ui| {
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            Row::new().fill_width().room_height(260.0).roving(Roving::new(NavShape::Spatial)).show(ui, |ui, _| {
                ChannelStrip::new("Master", "Master")
                    .layout(StripLayout::Desk)
                    .width(StripWidth::MasterNarrow)
                    .automation_key("master")
                    .name_turn(NameTurn::Upward)
                    .head(|ui, _| {
                        Text::new("M").show(ui);
                    })
                    .switches(|ui, _| {
                        let _ = Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Audible").automation_key("master.mute").show(ui);
                    })
                    .show(ui);
            });
        });
    });
    // At a fractional height the least move can round short and cut the switch off at the bottom.
    for height in [60.0, 59.75] {
        fixture.room(Vec2::new(300.0, height)).settle();
        let target = fixture.target(node_keyed(&fixture, "master.select")).expect("the strip head");
        fixture.access(AccessActionKind::Focus, &target).settle();
        let mute = node_keyed(&fixture, "master.mute");
        assert!(fixture.tree().clipped(mute), "the mute is outside the short desk");
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(fixture.tree().focused_key(), mute);
        assert!(!fixture.tree().clipped(mute), "the mute scrolls fully into view");
    }
}

/// Journey 17: the next strip's peak can sit just below the master's, much nearer than the centre of a tall
/// fader. Down still reaches the master's own fader, and Right then reaches the next strip's fader.
#[trial]
fn down_from_a_desk_peak_stays_in_its_strip_when_the_next_peak_is_lower() {
    use craft_behavior::Roving;
    use craft_behavior::nav::NavShape;
    use egui::{Key, Modifiers};
    let mut fixture = Fixture::new(|ui| {
        Row::new().roving(Roving::new(NavShape::Spatial)).show(ui, |ui, _| {
            for index in 0..2 {
                let key = move |what: &str| format!("mixer.{index}.{what}");
                let strip = ChannelStrip::new("Strip", format!("Insert {index}"))
                    .layout(StripLayout::Desk)
                    .width(if index == 0 { StripWidth::MasterNarrow } else { StripWidth::Narrow })
                    .automation_key(format!("mixer.{index}"));
                let strip = if index == 0 {
                    strip
                } else {
                    strip.pan(|ui, _| {
                        Text::new("Pan").show(ui);
                    })
                };
                strip
                    .value(move |ui, _| {
                        let _ = Button::new("Peak").tight().automation_key(key("peak")).show(ui);
                    })
                    .fader_meter(fader_meter(
                        move |ui| {
                            let _ = Fader::new("Volume", Bind::given(0.0), -60.0..=6.0).automation_key(key("volume")).show(ui);
                        },
                        |_| {},
                    ))
                    .show(ui);
            }
        });
    });
    fixture.room(Vec2::new(600.0, 1000.0)).settle();
    let peak = keyed(&fixture, "mixer.0.peak").expect("master peak").center();
    let next = keyed(&fixture, "mixer.1.peak").expect("insert peak").center();
    let fader = keyed(&fixture, "mixer.0.volume").expect("master fader").center();
    assert!(peak.y < next.y && peak.distance(next) < peak.distance(fader), "the adjacent peak is below and nearer: {peak:?}, {next:?}, {fader:?}");
    let target = fixture.target(node_keyed(&fixture, "mixer.0.peak")).expect("master peak");
    fixture.access(AccessActionKind::Focus, &target).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), node_keyed(&fixture, "mixer.0.volume"));
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), node_keyed(&fixture, "mixer.1.volume"));
}

/// L-234 (app-r30a): the desk head was a Tab stop of its own outside the strip row's roving group, so Up from a strip's
/// mute went to the first strip's mute and the arrows did nothing on the head. Up from the mute reaches its own head,
/// Down comes back, and Tab leaves the row, which is one stop.
#[trial]
fn the_desk_head_is_a_member_of_its_rows_roving_group() {
    use egui::{Key, Modifiers};
    let (mut fixture, _) = walked_desk();
    let target = fixture.target(node_keyed(&fixture, "mixer.1.mute")).expect("the second strip's mute");
    fixture.access(AccessActionKind::Focus, &target).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), node_keyed(&fixture, "mixer.1.select"), "Up from the mute reaches its strip's head");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), node_keyed(&fixture, "mixer.1.mute"), "Down from the head comes back to the mute");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let after = fixture.by_label("After").expect("the button after the row").node;
    assert_eq!(fixture.tree().focused_key(), after, "Tab leaves the row for the button after it");
}

/// L-244 (app-r30a, journey 17): a dial kept all four arrows inside the strip row's spatial group, so Down stopped on
/// the pan dial and nothing under it was reached. Down walks a strip from its head through both dials and the peak to
/// the fader without stepping a dial, and the Page keys and + and − step the focused pan dial.
#[trial]
fn down_walks_a_desk_strip_past_its_dials_and_the_page_and_sign_keys_step_a_dial() {
    use egui::{Key, Modifiers};
    let (mut fixture, pans) = walked_desk();
    let target = fixture.target(node_keyed(&fixture, "mixer.0.select")).expect("the first strip's head");
    fixture.access(AccessActionKind::Focus, &target).settle();
    for part in ["mute", "pan", "width", "peak", "volume"] {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let key = format!("mixer.0.{part}");
        assert_eq!(fixture.tree().focused_key(), node_keyed(&fixture, &key), "Down reaches {key}");
    }
    assert_eq!(*pans.borrow(), [0.0, 0.0], "the walk stepped no dial");

    let pan = fixture.target(node_keyed(&fixture, "mixer.0.pan")).expect("the first strip's pan dial");
    fixture.access(AccessActionKind::Focus, &pan).settle();
    fixture.key(Key::PageUp, Modifiers::NONE).settle();
    let paged = pans.borrow()[0];
    assert!(paged > 0.0, "PageUp raises the pan: {paged}");
    fixture.key(Key::Minus, Modifiers::NONE).settle();
    let lowered = pans.borrow()[0];
    assert!(lowered < paged, "− lowers the pan: {lowered} after {paged}");
    fixture.key(Key::Plus, Modifiers::NONE).settle();
    assert!(pans.borrow()[0] > lowered, "+ raises the pan again");
    assert_eq!(fixture.tree().focused_key(), node_keyed(&fixture, "mixer.0.pan"), "the keys kept the focus on the dial");
    assert_eq!(pans.borrow()[1], 0.0, "only the focused dial stepped");
}

/// What a docked desk's strip 1 showed in the last real run: its fader region with the fader's least length, and the
/// stack that holds the row.
struct DockedDesk {
    fader: Cell<(Rect, f32)>,
    body: Cell<Rect>,
}

impl Default for DockedDesk {
    fn default() -> Self {
        DockedDesk { fader: Cell::new((Rect::NOTHING, 0.0)), body: Cell::new(Rect::NOTHING) }
    }
}

/// A docked mixer that does not scroll along y (LoopCraft's): the master and one strip, each with a pan dial, a width
/// dial under it, a peak button, a fader region and a send button as its routing.
fn docked_desk(seen: &Rc<DockedDesk>, layout: StripLayout) -> Fixture {
    let seen = Rc::clone(seen);
    Fixture::new(move |ui| {
        let shown = Stack::new().fill().show(ui, |ui, _| {
            StripRow::new("Mixer").fixed(1).show(ui, &[0, 1], |ui, index| {
                let seen = Rc::clone(&seen);
                let width = if index == 0 { StripWidth::MasterNarrow } else { StripWidth::Narrow };
                ChannelStrip::new(["M", "1"][index], ["Master", "Drums"][index])
                    .layout(layout)
                    .width(width)
                    .pan(move |ui, _| {
                        AngleDial::new(Bind::given(0.0)).range(-1.0..=1.0).label(["Pan M", "Pan 1"][index]).show(ui);
                    })
                    .under_pan(move |ui, _| {
                        AngleDial::new(Bind::given(0.0)).range(-1.0..=1.0).label(["Width M", "Width 1"][index]).show(ui);
                    })
                    .value(move |ui, _| {
                        Button::new(["Peak M", "Peak 1"][index]).tight().show(ui);
                    })
                    .fader_meter(move |ui, _| {
                        let response = Stack::new().fill().show(ui, |ui, _| Text::new("Fader").show(ui));
                        if index == 1 && !is_measuring(ui.ctx()) {
                            seen.fader.set((response.output.rect, Env::of(ui).tokens.size.fader.least));
                        }
                    })
                    .routing(move |ui, _| {
                        Button::new(["Send M", "Send 1"][index]).show(ui);
                    })
                    .show(ui);
            });
        });
        if !is_measuring(ui.ctx()) {
            seen.body.set(shown.output.rect);
        }
    })
}

/// Production's docked mixer, short, left its stereo width knob out first, so the fader kept its travel and the peak
/// and the send stayed whole (`short_docked_strips_keep_the_fader_and_send_usable`): a dial under the pan that kept
/// its place pushed the fader under its least length and the send past the strip's foot. With room the dial stands
/// under the pan, over the fader, and it comes back when the room does. Both layouts.
#[trial]
fn a_short_docked_strip_leaves_its_dial_under_the_pan_out_and_keeps_its_fader_peak_and_send() {
    for layout in [StripLayout::Desk, StripLayout::Console] {
        let seen = Rc::new(DockedDesk::default());
        let mut fixture = docked_desk(&seen, layout);
        let rect = |fixture: &Fixture, label: &str| fixture.by_label(label).map(|node| node.rect);
        fixture.room(Vec2::new(400.0, 900.0)).settle();
        let (fader, least) = seen.fader.get();
        let pan = rect(&fixture, "Pan 1").expect("the pan shows");
        let dial = rect(&fixture, "Width 1").expect("with room the dial under the pan shows");
        assert!(dial.min.y >= pan.max.y - 0.5 && dial.max.y <= fader.min.y + 0.5, "{layout:?}: the dial stands under the pan, over the fader");
        // The strips' height with the fader at its least, less half the dial: too short to keep the dial.
        let peak = rect(&fixture, "Peak 1").expect("the peak shows");
        let foot = rect(&fixture, "Send 1").expect("the send shows").max.y.max(peak.max.y);
        let short = foot - seen.body.get().min.y - (fader.height() - least) - dial.height() / 2.0;
        fixture.room(Vec2::new(400.0, short)).settle();
        assert!(rect(&fixture, "Width 1").is_none(), "{layout:?}: a short strip leaves its dial under the pan out");
        let (fader, least) = seen.fader.get();
        assert!(fader.height() + 0.5 >= least, "{layout:?}: the fader keeps its least length: {fader:?} against {least}");
        let (peak, send) = (rect(&fixture, "Peak 1").expect("the peak shows"), rect(&fixture, "Send 1").expect("the send shows"));
        let room = seen.body.get();
        for (part, at) in [("peak", peak), ("send", send), ("fader", fader)] {
            assert!(
                at.min.y >= room.min.y - 0.5 && at.max.y <= room.max.y + 0.5,
                "{layout:?}: the {part} stands whole in the room: {at:?} in {room:?}"
            );
        }
        let inner = fader.shrink(0.5);
        assert!(!peak.intersects(inner) && !send.intersects(inner), "{layout:?}: the peak and the send keep clear of the fader");
        fixture.room(Vec2::new(400.0, 900.0)).settle();
        assert!(rect(&fixture, "Width 1").is_some(), "{layout:?}: with room again the dial comes back");
    }
}

/// A change of a scope's settings.
type Change = fn(&mut Overrides);

static LOW_RAIL: Adjust<RouteCablesStyle> = Adjust::new("test.low-rail", |style, _| style.send_rail += 20.0);
static BIG_DOT: Adjust<RouteCablesStyle> = Adjust::new("test.big-dot", |style, _| style.dot = 15.0);

/// The band under a row holds the rail an app moved down and the dots it enlarged.
#[trial]
fn the_band_of_the_routes_grows_with_its_rails_and_dots() {
    let row = |change: Change| {
        let height = Rc::new(Cell::new(0.0));
        let seen = Rc::clone(&height);
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().show(ui, |ui, _| {
                with_env(ui, change, |ui| {
                    let routes = vec![StripRoute { from: 1, to: 0, kind: RouteKind::Send, level: 1.0 }];
                    let out = StripRow::new("Mixer").routes(routes).show(ui, &[0, 1], |ui, index| {
                        ChannelStrip::new(format!("A{index}"), format!("Channel {index}")).show(ui);
                    });
                    seen.set(out.response.rect.height());
                });
            });
        });
        fixture.room(Vec2::new(400.0, 900.0)).settle();
        height.get()
    };
    let shared = row(|_| {});
    let rows: [(&str, Change, f32); 2] = [("rail", |scope| _ = scope.adjust(&LOW_RAIL), 19.0), ("dot", |scope| _ = scope.adjust(&BIG_DOT), 10.0)];
    for (name, change, by) in rows {
        let grown = row(change) - shared;
        assert!(grown >= by, "{name}: the row grows by {grown}");
    }
}
