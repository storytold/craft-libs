//! Mixer strip and row stories.

use super::{ChannelStrip, NameTurn, RouteKind, StripKind, StripLayout, StripRoute, StripRow, StripWidth, fader_meter};
use crate::ui::controls::Fader;
use crate::ui::meter::{ChannelLevel, MeterBridge, MeterLook};
use craft_ui::buttons::Button;
use craft_ui::choice::{Switch, SwitchLook};
use craft_ui::contract::{Bind, Gap, Props as _, Scroll, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use craft_ui::value_drag::{AngleDial, DialSize};
use egui::Ui;

const STEREO: [ChannelLevel; 2] = [ChannelLevel { level: -12.0, peak: Some(-6.0) }, ChannelLevel { level: -18.0, peak: Some(-9.0) }];
const SURROUND: [ChannelLevel; 6] = [ChannelLevel { level: -12.0, peak: Some(-6.0) }; 6];

/// A desk row: the master of each width, the first fixed, then a strip of each.
const DESK: [(&str, &str, StripWidth); 6] = [
    ("M", "Master", StripWidth::MasterNarrow),
    ("M", "Master", StripWidth::MasterWide),
    ("M", "Master", StripWidth::MasterLarge),
    ("1", "Drums", StripWidth::Narrow),
    ("2", "Bass", StripWidth::Wide),
    ("3", "Lead vocal", StripWidth::Large),
];

/// Long names, one per width, to show the upward name elided in a narrow head and the level one across a large strip.
const NAMES: [(&str, &str, StripWidth); 3] = [
    ("1", "Overhead drums, left and right", StripWidth::Narrow),
    ("2", "Bass guitar direct input", StripWidth::Wide),
    ("3", "Lead vocal, second take", StripWidth::Large),
];

/// The routes of the routes story: a send to the master, a sidechain between scrolling strips, and a send to a strip
/// past the view's end.
const ROUTES: [StripRoute; 3] = [
    StripRoute { from: 1, to: 0, kind: RouteKind::Send, level: 0.8 },
    StripRoute { from: 2, to: 1, kind: RouteKind::Sidechain, level: 0.5 },
    StripRoute { from: 1, to: 11, kind: RouteKind::Send, level: 0.3 },
];

/// The name turn the desk host gives a strip of `width`: upward in the narrow and wide strips, level in a large one.
fn turn_for(width: StripWidth) -> NameTurn {
    if matches!(width, StripWidth::Large | StripWidth::MasterLarge) { NameTurn::Level } else { NameTurn::Upward }
}

/// A desk strip numbered `number` with every desk region.
fn desk_strip(ui: &mut Ui, number: &'static str, name: &'static str, width: StripWidth, selected: bool) -> egui::Response {
    desk(number, name, width, selected, true).show(ui).response
}

/// A small dial labelled `label` at `value` in -1..=1, as a desk strip's pan and the dial under it stand.
fn small_dial(ui: &mut Ui, label: &'static str, value: f64) {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(DialSize::Small);
        },
        |ui| AngleDial::new(Bind::given(value)).range(-1.0..=1.0).label(label).show(ui),
    );
}

/// The desk strip `desk_strip` shows, not yet shown.
fn desk(number: &'static str, name: &'static str, width: StripWidth, selected: bool, audible: bool) -> ChannelStrip<'static> {
    ChannelStrip::new(number, name)
        .layout(StripLayout::Desk)
        .width(width)
        .name_turn(turn_for(width))
        .selected(selected)
        .audible(audible)
        .head(move |ui, _| {
            Text::new(number).show(ui);
        })
        .switches(move |ui, _| {
            Switch::new(Bind::given(audible)).look(SwitchLook::Lamp).label("Audible").show(ui);
        })
        .pan(|ui, _| small_dial(ui, "Panning", 0.0))
        .value(|ui, _| {
            Button::new("-6.0").tight().show(ui);
        })
        .fader_meter(fader_meter(
            |ui| {
                Fader::new("Volume", Bind::given(0.0), -96.0..=12.0).show(ui);
            },
            |ui| {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(MeterLook::Desk);
                    },
                    |ui| MeterBridge::new("Meters", &STEREO).show(ui),
                );
            },
        ))
        .routing(|ui, _| {
            Text::new("Out").show(ui);
        })
}

fn strip(ui: &mut Ui, label: &'static str, name: &'static str, kind: StripKind, channels: &'static [ChannelLevel], routing: bool) -> egui::Response {
    let mut strip = ChannelStrip::new(label, name)
        .kind(kind)
        .pan(|ui, _| {
            Text::new("Pan").show(ui);
        })
        .mode(|ui, _| {
            Text::new("Read").show(ui);
        })
        .switches(|ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                for label in ["M", "S", "R"] {
                    Text::new(label).show(ui);
                }
            });
        })
        .fader_meter(fader_meter(
            |ui| {
                Fader::new("Volume", Bind::given(0.0), -96.0..=12.0).show(ui);
            },
            move |ui| {
                MeterBridge::new("Meters", channels).show(ui);
            },
        ))
        .value(|ui, _| {
            Text::new("0 dB").show(ui);
        });
    if routing {
        strip = strip.routing(|ui, _| {
            Stack::new().show(ui, |ui, _| {
                Text::new("Input").show(ui);
                Text::new("Mix").show(ui);
            });
        });
    }
    strip.show(ui).response
}

#[story(ChannelStrip<'static>, covers = [Default], drive = Drive::Never)]
fn channel_strip_track(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "A1", "Dialogue", StripKind::Track, &STEREO, true).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_submix(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "S1", "Submix", StripKind::Track, &STEREO, true).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_master(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "M", "Master", StripKind::Track, &STEREO, false).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_51(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "A2", "Surround", StripKind::Track, &SURROUND, true).into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_clip(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    strip(ui, "A3", "Clip", StripKind::Clip, &STEREO, false).into()
}

#[story(StripRow, covers = [Default], drive = Drive::Never)]
fn strip_row_narrow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .fill()
        .scroll(Scroll::horizontal())
        .show(ui, |ui, _| {
            StripRow::new("Mixer").share(true).show(ui, &[1, 2, 3, 4, 5, 6, 7, 8], |ui, _| {
                strip(ui, "A", "Audio", StripKind::Clip, &STEREO, false);
            });
        })
        .into()
}

/// A lone desk strip gets the same vertical room as the strips in a bank.
fn single_desk_strip(ui: &mut Ui, mut strip: impl FnMut(&mut Ui) -> egui::Response) -> StoryOutput {
    let mut shown = StoryOutput::default();
    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
        StripRow::new("Mixer").show(ui, &[1], |ui, _| {
            shown = strip(ui).into();
        });
    });
    shown
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_desk_selected(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    single_desk_strip(ui, |ui| desk_strip(ui, "1", "Drums", StripWidth::Narrow, true))
}

/// A desk strip whose head carries the host's words in place of the default "Click to select ..." (L-196).
#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_desk_head_hint(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    single_desk_strip(ui, |ui| {
        ChannelStrip::new("2", "Bass")
            .layout(StripLayout::Desk)
            .head_hint("Click to select Bass; double-click to rename it")
            .fader_meter(fader_meter(
                |ui| {
                    Fader::new("Volume", Bind::given(0.0), -96.0..=12.0).show(ui);
                },
                |ui| {
                    MeterBridge::new("Meters", &STEREO).show(ui);
                },
            ))
            .show(ui)
            .response
    })
}

/// The desk row stands in a body that scrolls only along y: the row scrolls its own strips after the fixed master.
#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_desk_widths(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .fill()
        .scroll(Scroll::vertical())
        .show(ui, |ui, _| {
            StripRow::new("Mixer").fixed(1).show(ui, &[0, 1, 2, 3, 4, 5], |ui, index| {
                let (number, name, width) = DESK[index];
                desk_strip(ui, number, name, width, false);
            });
        })
        .into()
}

/// A docked desk that does not scroll along y, its strips carrying a second dial under the pan (a stereo width): a
/// frame too short for the fader's least length, the value and the routing leaves the dial out first.
#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_desk_under_pan(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .fill()
        .show(ui, |ui, _| {
            StripRow::new("Mixer").fixed(1).show(ui, &[0, 1, 2], |ui, index| {
                let (number, name, width) = [DESK[0], DESK[3], DESK[4]][index];
                desk(number, name, width, false, true).under_pan(|ui, _| small_dial(ui, "Stereo width", 0.0)).show(ui);
            });
        })
        .into()
}

#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_desk_names(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Stack::new()
        .fill()
        .scroll(Scroll::both())
        .show(ui, |ui, _| {
            StripRow::new("Mixer").show(ui, &[1, 2, 3], |ui, index| {
                let (number, name, width) = NAMES[index];
                desk_strip(ui, number, name, width, false);
            });
        })
        .into()
}

/// The names follow their audible lamps across both orientations, including a selected silent strip.
#[story(ChannelStrip<'static>, covers = [], drive = Drive::Never)]
fn channel_strip_desk_audibility(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let strips = [
        ("1", "Kick", StripWidth::Narrow, false),
        ("2", "Snare", StripWidth::Narrow, true),
        ("3", "Bass", StripWidth::Large, false),
        ("4", "Voice", StripWidth::Large, true),
    ];
    Stack::new()
        .fill()
        .scroll(Scroll::both())
        .show(ui, |ui, _| {
            StripRow::new("Mixer").show(ui, &[1, 2, 3, 4], |ui, index| {
                let Some(&(number, name, width, audible)) = strips.get(index) else { return };
                desk(number, name, width, index == 0, audible).show(ui);
            });
        })
        .into()
}

#[story(StripRow, covers = [], drive = Drive::Never)]
fn strip_row_routes(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    const NUMBERS: [&str; 12] = ["M", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11"];
    Stack::new()
        .fill()
        .scroll(Scroll::vertical())
        .show(ui, |ui, _| {
            let ids: Vec<u64> = (0..NUMBERS.len() as u64).collect();
            StripRow::new("Mixer").fixed(1).routes(ROUTES.to_vec()).show(ui, &ids, |ui, index| {
                let width = if index == 0 { StripWidth::MasterNarrow } else { StripWidth::Narrow };
                desk_strip(ui, NUMBERS[index], "Channel", width, false);
            });
        })
        .into()
}
