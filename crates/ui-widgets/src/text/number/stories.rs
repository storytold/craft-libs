//! Stories of `NumberField`.

use super::{NamedOr, NumberFace, NumberField, NumberFit, NumberLook, NumberName, NumberPick, NumberPrecision, StepArrows, UnitPlacement};
use crate::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, SideLabel, Validity};
use crate::display::Text;
use crate::form::{Field, FieldGroup};
use crate::layout_components::Row;
use crate::runtime::env::{Env, InchSpelling, LengthUnits, Message, ScrubDrags, UnitKind, with_env};
use crate::testing::{Drive, Fixture, StoryData, StoryOutput, pointer, story};
use crate::text::FieldLook;
use craft_behavior::{Mixed, NumberCodec, Reader};
use craft_theme::ControlSize;
use egui::{Key, Modifiers, Ui};

const SIZE: f64 = 12.5;
const HUGE: f64 = 123_456_789_012_345.0;
/// The number the Auto word reads as.
const AUTO: f64 = 0.0;
const RANGE: std::ops::RangeInclusive<f64> = 0.0..=100.0;
/// The range of the Invalid rows: the value 7 lies inside it.
const COLUMNS: std::ops::RangeInclusive<f64> = 1.0..=12.0;

#[story(NumberField<'static>, covers = [], drive = Drive::Never)]
fn number_field_inline(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Distance", data.bind("distance", Some(SIZE))).unit("px").look(crate::text::FieldLook::Inline).show(ui).edit.into()
}

/// Moves the pointer over the Distance field.
fn hover_distance(fixture: &mut Fixture) {
    if let Some(field) = fixture.by_label("Distance") {
        fixture.frame(vec![pointer::moved(field.center())]);
    }
    fixture.idle(2);
}

/// An inline field under the pointer at the app's [`InlineHover::Plain`](crate::style::InlineHover::Plain): no hover
/// fill, its text alone under the pointer (FilmCraft's hot numbers).
#[story(NumberField<'static>, covers = [], drive = Drive::Custom(hover_distance), title = "Inline, plain hover")]
fn number_field_inline_plain_hover(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(crate::style::InlineHover::Plain);
        },
        |ui| NumberField::new("Distance", data.bind("distance", Some(SIZE))).unit("px").look(crate::text::FieldLook::Inline).show(ui).edit,
    )
    .into()
}

/// A row of the states story, in the group's form rows.
fn row(label: &'static str) -> Field<'static> {
    Field::new(label).id_salt(label)
}

/// The zoom stops of the old PhotoCraft zoom field.
const ZOOM_STOPS: [f64; 11] = [12.5, 25.0, 50.0, 100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0, 6400.0, 12_800.0];

/// The next zoom stop above `value` for a positive `direction`, the previous one below it otherwise; the stops do not
/// scale with a modifier.
fn zoom_step(value: f64, direction: i32, _scale: f64) -> f64 {
    let mut stops = ZOOM_STOPS.into_iter();
    match direction > 0 {
        true => stops.find(|stop| *stop > value).unwrap_or(value),
        false => stops.rfind(|stop| *stop < value).unwrap_or(value),
    }
}

/// A check no value passes: the field reads as invalid whatever it holds.
fn refuse_all(_: &Option<f64>) -> Validity<Option<f64>> {
    Validity::Refuse(Message::new("Not accepted"))
}

#[story(NumberField<'static>, covers = [Default], drive = Drive::Type("42"))]
fn number_field(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let size = *data.choice("control_size", ControlSize::Md, &[("Sm", ControlSize::Sm), ("Md", ControlSize::Md)]);
    let units = Env::of(ui).view().units();
    let out = FieldGroup::new("Number field states").show(ui, |ui, _| {
        let first = row("Plain").show(ui, |ui, _| NumberField::new("Plain", data.bind("plain", Some(42.0))).size(size).show(ui).edit);
        row("With unit").show(ui, |ui, _| {
            NumberField::new("Gap", data.bind("gap", Some(SIZE)))
                .range(RANGE)
                .step(0.5)
                .unit(units.symbol(UnitKind::Millimetres))
                .size(size)
                .show(ui);
        });
        Row::new().show(ui, |ui, _| {
            row("Unit after").show(ui, |ui, _| {
                NumberField::new("Angle", data.bind("angle", Some(120.0)))
                    .range(0.0..=360.0)
                    .unit_kind(UnitKind::Degrees)
                    .unit_placement(UnitPlacement::After)
                    .size(size)
                    .show(ui);
            });
            Text::new(units.symbol(UnitKind::Degrees)).show(ui);
        });
        row("Mixed").show(ui, |ui, _| {
            NumberField::new("Mixed size", data.bind_mixed("mixed", Mixed::<Option<f64>>::Mixed))
                .unit(units.symbol(UnitKind::Points))
                .size(size)
                .show(ui);
        });
        row("Derived").show(ui, |ui, _| {
            NumberField::new("Leading", data.bind("derived", Some(SIZE))).unit_kind(UnitKind::Points).derived(true).size(size).show(ui);
        });
        row("Invalid").show(ui, |ui, _| {
            NumberField::new("Columns", data.bind("invalid", Some(7.0)).check(refuse_all)).range(COLUMNS).size(size).show(ui);
        });
        row("Pop-up slider").show(ui, |ui, _| {
            NumberField::new("Opacity", data.bind("opacity", Some(100.0))).range(RANGE).unit("%").popup_slider(RANGE).size(size).show(ui);
        });
        row("Zoom stops").show(ui, |ui, _| {
            NumberField::new("Zoom", data.bind("zoom", Some(100.0))).range(0.1..=12_800.0).unit("%").stepper(zoom_step).size(size).show(ui);
        });
        row("Disabled").show(ui, |ui, _| {
            NumberField::new("Disabled", Bind::bound(&mut Some(64.0)))
                .range(RANGE)
                .step(0.5)
                .unit(units.symbol(UnitKind::Pixels))
                .enabled(false)
                .size(size)
                .show(ui);
        });
        row("Not a number").show(ui, |ui, _| {
            // Held outside the story data: NaN is never equal to itself, so the suite would read it as changed.
            NumberField::new("Not a number", Bind::bound(&mut Some(f64::NAN))).size(size).show(ui);
        });
        first.inner
    });
    out.inner.flatten().map(StoryOutput::from).unwrap_or_default()
}

#[story(NumberField<'static>, covers = [LongText], drive = Drive::Never)]
fn number_field_long(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind("long", Some(HUGE))).show(ui).edit.into()
}

#[story(NumberField<'static>, covers = [Mixed], drive = Drive::Never)]
fn number_field_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind_mixed("mixed", Mixed::<Option<f64>>::Mixed)).show(ui).edit.into()
}

/// A value that follows from other settings (an automatic leading) reads in parentheses, with its unit, until it is edited.
#[story(NumberField<'static>, covers = [], drive = Drive::Never)]
fn number_field_derived(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Leading", data.bind("derived", Some(SIZE))).unit_kind(UnitKind::Points).derived(true).show(ui).edit.into()
}

#[story(NumberField<'static>, covers = [Invalid], drive = Drive::Never)]
fn number_field_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind("invalid", Some(7.0)).check(refuse_all)).range(COLUMNS).show(ui).edit.into()
}

/// Focuses the field and opens its list or slider with Alt+Down.
fn open_popup(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.idle(4);
}

#[story(NumberField<'static>, covers = [Open], drive = Drive::Custom(open_popup))]
fn number_field_presets(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let presets = [
        Entry::new(NumberPick::Choice(0), "Auto"),
        Entry::separator(),
        Entry::new(NumberPick::Number(8.0), "Small"),
        Entry::new(NumberPick::Number(24.0), "Large"),
    ];
    NumberField::new("Size", data.bind("presets", Some(SIZE))).presets(&presets).show(ui).edit.into()
}

/// A font size box: a click on the number opens the presets list (`PresetClick::OpensList`).
#[story(NumberField<'static>, covers = [], drive = Drive::Never)]
fn number_field_presets_open_on_click(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let presets = [Entry::new(NumberPick::Number(8.0), "8"), Entry::new(NumberPick::Number(12.0), "12"), Entry::new(NumberPick::Number(18.0), "18")];
    NumberField::new("Font size", data.bind("presets_click", Some(SIZE)))
        .presets(&presets)
        .preset_click(super::PresetClick::OpensList)
        .show(ui)
        .edit
        .into()
}

#[story(NumberField<'static>, covers = [Open], drive = Drive::Custom(open_popup))]
fn number_field_popup_slider(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind("slider", Some(SIZE))).range(RANGE).popup_slider(RANGE).show(ui).edit.into()
}

/// The popup slider as a strip with its opening thumb under the chevron (`PopupSliderPlace::UnderThumb`).
#[story(NumberField<'static>, covers = [Open], drive = Drive::Custom(open_popup))]
fn number_field_popup_slider_under_thumb(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind("slider_under_thumb", Some(SIZE)))
        .range(RANGE)
        .popup_slider(RANGE)
        .popup_slider_place(super::PopupSliderPlace::UnderThumb)
        .show(ui)
        .edit
        .into()
}

#[story(NumberField<'static>, covers = [], drive = Drive::Never)]
fn number_field_step_arrows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind("arrows", Some(SIZE))).step_arrows(StepArrows::Leading).show(ui).edit.into()
}

#[story(NumberField<'static>, covers = [], drive = Drive::Never)]
fn number_field_step_arrows_trailing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(NumberLook::Inline);
        },
        |ui| {
            NumberField::new("Size", data.bind("trailing_arrows", Some(SIZE))).max_decimals(2).step_arrows(StepArrows::Trailing).show(ui).edit.into()
        },
    )
}

/// Presses the up arrow and keeps it down, short of the repeat delay: one step, then the held arrow. The repeat is
/// the step-arrow trial's: every repeated step is an edit of its own, and a drive ends its edit once.
fn hold_up(fixture: &mut Fixture) {
    fixture.settle();
    let at = fixture.root_id().and_then(|root| fixture.part_rect(root, NumberField::STEP_UP)).map(|rect| rect.center());
    if let Some(at) = at {
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::press(at)]);
        fixture.idle(2);
    }
}

#[story(NumberField<'static>, covers = [], drive = Drive::Custom(hold_up))]
fn number_field_step_arrows_held(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind("held", Some(SIZE))).step_arrows(StepArrows::Leading).show(ui).edit.into()
}

/// The way the story drags the zoom's sign.
const SIGN_DRAG: egui::Vec2 = egui::Vec2::new(40.0, 0.0);

/// Drags the zoom's sign to the right.
fn drag_sign(fixture: &mut Fixture) {
    fixture.settle();
    let sign = fixture.texts().iter().find(|text| text.text == "%").map(|text| text.rect.center());
    if let Some(at) = sign {
        fixture.drag_at(at, SIGN_DRAG);
    }
}

/// Fields dragged by their handles (`ScrubDrags::Handle`): the side label of a width, whose up arrow is dimmed at the end
/// of the range, and the sign of a zoom, which a drag doubles for each 100 points.
#[story(NumberField<'static>, covers = [], drive = Drive::Custom(drag_sign), title = "Handles")]
fn number_field_handles(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ScrubDrags::Handle);
        },
        |ui| {
            let out = FieldGroup::new("Handles").show(ui, |ui, _| {
                row("Width").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                    let field = NumberField::new("Width", data.bind("handle_width", Some(*RANGE.end()))).range(RANGE);
                    field.step_arrows(StepArrows::Leading).scrub_by_label().show(ui);
                });
                let zoom = row("Zoom").show(ui, |ui, _| {
                    let field = NumberField::new("Zoom", data.bind("handle_zoom", Some(100.0))).unit("%").range(1.0..=6400.0);
                    field.scrub_by_unit().scrub_doubles().show(ui).edit
                });
                zoom.inner
            });
            out.inner.flatten().map(StoryOutput::from).unwrap_or_default()
        },
    )
}

#[story(NumberField<'static>, covers = [], drive = Drive::Never)]
fn number_field_step_arrows_disabled(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", Bind::bound(&mut Some(SIZE))).step_arrows(StepArrows::Leading).enabled(false).show(ui).edit.into()
}

#[story(NumberField<'static>, covers = [], drive = Drive::Type("Auto"))]
fn number_field_auto(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let codec = NumberCodec::new(Reader::new(), 1).or_parse(|text| text.trim().eq_ignore_ascii_case("auto").then_some(AUTO));
    NumberField::new("Size", data.bind("auto", Some(SIZE))).codec(codec).range(RANGE).show(ui).edit.into()
}

/// The one name of the named-length story's presets.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LengthName {
    Auto,
}

impl NumberName for LengthName {
    fn id(self) -> u32 {
        0
    }

    fn from_id(id: u32) -> Option<Self> {
        (id == 0).then_some(LengthName::Auto)
    }
}

/// A named-or-length field: "Auto" is a name, and the lengths are stored in points and shown in inches. It is a story
/// of the registered `NumberField` card: the named instantiation shares its parts, style and value cases, and a
/// registration of its own would need a full set of state stories for one builder.
#[story(NumberField<'static>, covers = [], drive = Drive::Never)]
fn number_field_named_length(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let presets = [Entry::new(NumberPick::Choice(0), "Auto")];
    let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
    NumberField::named("Leading", data.bind("named_length", NamedOr::<LengthName>::Number(36.0)))
        .lengths(lengths)
        .presets(&presets)
        .show(ui)
        .edit
        .into()
}

#[story(NumberField<'static>, covers = [], drive = Drive::Type("7"))]
fn number_field_snapped(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Size", data.bind("snapped", Some(SIZE))).range(RANGE).step(5.0).snap_typed(true).show(ui).edit.into()
}

/// Fields in the inline look ([`NumberLook::Inline`], the number and its unit one run at the field's start) or the
/// plain look ([`NumberLook::Plain`], that run at the field's end with no box at rest), at rest, mixed and disabled.
/// The drive types into the first, so its caret and selection run through the unit too.
fn run_fields(ui: &mut Ui, data: &mut StoryData, look: NumberLook) -> StoryOutput {
    let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0);
    let out = with_env(
        ui,
        |overrides| {
            overrides.values.set(look);
        },
        |ui| {
            FieldGroup::new(if look == NumberLook::Plain { "Plain number fields" } else { "Inline number fields" })
                .show(ui, |ui, _| {
                    let first = row("Length").show(ui, |ui, _| NumberField::length("Width", data.bind("width", Some(720.0)), lengths).show(ui).edit);
                    row("Angle").show(ui, |ui, _| {
                        NumberField::new("Angle", data.bind("angle", Some(0.0))).range(0.0..=360.0).unit_kind(UnitKind::Degrees).show(ui);
                    });
                    row("Percent").show(ui, |ui, _| {
                        NumberField::new("Opacity", data.bind("opacity", Some(100.0))).range(RANGE).unit("%").popup_slider(RANGE).show(ui);
                    });
                    row("Mixed").show(ui, |ui, _| {
                        NumberField::length("Height", data.bind_mixed("mixed", Mixed::<Option<f64>>::Mixed), lengths).show(ui);
                    });
                    row("Disabled").show(ui, |ui, _| {
                        NumberField::length("Depth", Bind::bound(&mut Some(64.0)), lengths).enabled(false).show(ui);
                    });
                    first.inner
                })
                .inner
        },
    );
    out.flatten().map(StoryOutput::from).unwrap_or_default()
}

#[story(NumberField<'static>, covers = [], drive = Drive::Type("42"), title = "Inline unit")]
fn number_field_inline_typed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    run_fields(ui, data, NumberLook::Inline)
}

/// A pair of inline fields fitted to their values ([`NumberFit::Value`]), as a property row's "960.0 540.0": each takes
/// the room of its number, not of its range's ends. The drive types a longer number into the first, which widens.
#[story(NumberField<'static>, covers = [], drive = Drive::Type("12345.5"), title = "Fitted to the value")]
fn number_field_fitted(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let out = Row::new().show(ui, |ui, _| {
        let first = NumberField::new("Position X", data.bind("x", Some(960.0)))
            .range(-100_000.0..=100_000.0)
            .fixed_decimals(1)
            .look(FieldLook::Inline)
            .fit(NumberFit::Value)
            .show(ui)
            .edit;
        NumberField::new("Position Y", data.bind("y", Some(540.0)))
            .range(-100_000.0..=100_000.0)
            .fixed_decimals(1)
            .look(FieldLook::Inline)
            .fit(NumberFit::Value)
            .show(ui);
        first
    });
    out.inner.map(StoryOutput::from).unwrap_or_default()
}

/// Focuses the first field with Tab: its whole run selected.
fn focus_first(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
}

#[story(NumberField<'static>, covers = [], drive = Drive::Custom(focus_first), title = "Inline unit, focused")]
fn number_field_inline_focused(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    run_fields(ui, data, NumberLook::Inline)
}

#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Plain value")]
fn number_field_plain(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    run_fields(ui, data, NumberLook::Plain)
}

#[story(NumberField<'static>, covers = [], drive = Drive::Custom(focus_first), title = "Plain value, focused")]
fn number_field_plain_focused(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    run_fields(ui, data, NumberLook::Plain)
}

/// Fields at the measured precision ([`NumberPrecision::Measured`]): a percentage reads whole, a length to a thousandth
/// of a point.
#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Measured precision")]
fn number_field_measured(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    precision_fields(ui, data, NumberPrecision::Measured, "Measured precision")
}

/// Fields at the hundredths precision ([`NumberPrecision::Hundredths`]): a percentage reads whole, a length to a
/// hundredth of a point.
#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Hundredths precision")]
fn number_field_hundredths(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    precision_fields(ui, data, NumberPrecision::Hundredths, "Hundredths precision")
}

/// A percent and a length field at `precision`.
fn precision_fields(ui: &mut Ui, data: &mut StoryData, precision: NumberPrecision, title: &'static str) -> StoryOutput {
    let out = with_env(
        ui,
        |overrides| {
            overrides.values.set(precision);
        },
        |ui| {
            FieldGroup::new(title)
                .show(ui, |ui, _| {
                    let first = row("Percent").show(ui, |ui, _| {
                        NumberField::new("Opacity", data.bind("opacity", Some(60.0))).range(RANGE).unit_kind(UnitKind::Percent).show(ui).edit
                    });
                    row("Length").show(ui, |ui, _| {
                        let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0);
                        NumberField::length("X", data.bind("x", Some(357.1138)), lengths).show(ui);
                    });
                    first.inner
                })
                .inner
        },
    );
    out.flatten().map(StoryOutput::from).unwrap_or_default()
}

/// Fields at the stepped precision ([`NumberPrecision::Stepped`]): each writes its step's decimals in full.
#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Stepped precision")]
fn number_field_stepped(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let out = with_env(
        ui,
        |overrides| {
            overrides.values.set(NumberPrecision::Stepped);
        },
        |ui| {
            FieldGroup::new("Stepped precision")
                .show(ui, |ui, _| {
                    let first = row("Tenths").show(ui, |ui, _| {
                        NumberField::new("Level", data.bind("level", Some(0.0))).range(-96.0..=15.0).step(0.1).unit("dB").show(ui).edit
                    });
                    row("Hundredths").show(ui, |ui, _| {
                        NumberField::new("Ratio", data.bind("ratio", Some(1.0))).range(RANGE).step(0.01).show(ui);
                    });
                    first.inner
                })
                .inner
        },
    );
    out.flatten().map(StoryOutput::from).unwrap_or_default()
}

#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Floor text")]
fn number_field_floor_text(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Level", data.bind("floor", Some(-96.0))).range(-96.0..=15.0).floor_text("−∞").unit("dB").show(ui).edit.into()
}

/// Lengths in inches under the inch mark ([`InchSpelling::Mark`]), in the inline look: a slide editor's size fields,
/// "2.5″".
#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Inch mark")]
fn number_field_inch_mark(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let out = with_env(
        ui,
        |overrides| {
            overrides.values.set(InchSpelling::Mark).set(NumberLook::Inline);
        },
        |ui| {
            FieldGroup::new("Inch mark")
                .show(ui, |ui, _| {
                    let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
                    let first =
                        row("Height").show(ui, |ui, _| NumberField::length("Height", data.bind("height", Some(180.0)), lengths).show(ui).edit);
                    row("Width").show(ui, |ui, _| {
                        NumberField::length("Width", data.bind("width", Some(300.0)), lengths).show(ui);
                    });
                    first.inner
                })
                .inner
        },
    );
    out.flatten().map(StoryOutput::from).unwrap_or_default()
}

/// The tempo range a split-fraction well is sized for: its widest value is 999.999.
const TEMPO: std::ops::RangeInclusive<f64> = 20.0..=999.999;

/// A tempo well ([`NumberFace::SplitFraction`]): the whole beats large and the thousandths one type step smaller on
/// the same baseline, right-aligned before the step arrows; a click shows the plain number to type over.
#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Split fraction")]
fn number_field_split_fraction(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Tempo", data.bind("tempo", Some(120.0)))
        .range(TEMPO)
        .step(1.0)
        .fixed_decimals(3)
        .step_arrows(StepArrows::Trailing)
        .face(NumberFace::SplitFraction)
        .show(ui)
        .edit
        .into()
}

/// How far the readout drive drags: a few points straight up, which scrubs the value up.
const SCRUB_UP: egui::Vec2 = egui::Vec2::new(0.0, -24.0);

/// Drags the readout up by a few points, scrubbing its value up.
fn scrub_readout(fixture: &mut Fixture) {
    if let Some(field) = fixture.by_label("Buffer") {
        fixture.drag_at(field.center(), SCRUB_UP);
    }
    fixture.idle(2);
}

/// A settings dial ([`NumberFace::Readout`]): the value centred in a sunken well with no arrows, raised by an upward
/// drag (`scrub_axis(Axis::Y)`) and stepped by Up and Down; it never enters text edit.
#[story(NumberField<'static>, covers = [], drive = Drive::Custom(scrub_readout), title = "Readout")]
fn number_field_readout(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Buffer", data.bind("buffer", Some(256.0)))
        .range(32.0..=4096.0)
        .step(32.0)
        .scrub_step(16.0)
        .fixed_decimals(0)
        .face(NumberFace::Readout)
        .scrub_axis(craft_behavior::Axis::Y)
        .show(ui)
        .edit
        .into()
}

/// A rack readout shares the bar's quiet field surface while retaining focus and drag feedback.
#[story(NumberField<'static>, covers = [], drive = Drive::Custom(scrub_readout), title = "Quiet readout")]
fn number_field_quiet_readout(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    NumberField::new("Buffer", data.bind("buffer", Some(256.0)))
        .range(32.0..=4096.0)
        .step(32.0)
        .scrub_step(16.0)
        .fixed_decimals(0)
        .look(crate::text::FieldLook::Quiet)
        .face(NumberFace::Readout)
        .scrub_axis(craft_behavior::Axis::Y)
        .show(ui)
        .edit
        .into()
}

/// Fields whose shown text is the host's own (`format`): a gain written with its sign and decibels, and the same
/// format in a split-fraction well. Editing shows the plain number.
#[story(NumberField<'static>, covers = [], drive = Drive::Never, title = "Formatted")]
fn number_field_formatted(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let out = FieldGroup::new("Formatted").show(ui, |ui, _| {
        let first = row("Gain").show(ui, |ui, _| {
            NumberField::new("Gain", data.bind("gain", Some(-3.5))).range(-60.0..=12.0).step(0.5).format(|v| format!("{v:+.1} dB")).show(ui).edit
        });
        row("Rate").show(ui, |ui, _| {
            NumberField::new("Rate", data.bind("rate", Some(44.1)))
                .range(8.0..=192.0)
                .format(|v| format!("{v:.1} kHz"))
                .face(NumberFace::SplitFraction)
                .show(ui);
        });
        first.inner
    });
    out.inner.flatten().map(StoryOutput::from).unwrap_or_default()
}
