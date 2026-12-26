//! Stories of `ThumbRow`: a levels row with split black and white thumbs, a wrapping hue row, and a hue range bar
//! ordered round from its first thumb.

use super::{Anchor, Order, SpanEnd, SpanFace, SpanInk, Thumb, ThumbRow, ThumbSpan};
use crate::contract::{Bind, Props as _, Show as _, Validity};
use crate::display::Progress;
use crate::runtime::env::Message;
use crate::style::DataColor;
use crate::testing::{Drive, Grip, StoryData, StoryOutput, story};
use crate::value_drag::{SliderScale, TrackFace};
use craft_behavior::Mixed;
use egui::{Color32, Ui};

const LEVELS: std::ops::RangeInclusive<f64> = 0.0..=255.0;
const HUES: std::ops::RangeInclusive<f64> = 0.0..=360.0;
const LIMIT: f64 = 100.0;

#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Drag(Grip::new(Thumb::PART)))]
fn thumb_row_crossovers(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let thumbs = [
        Thumb::new("Low").order(Order::between(None, Some(1), 0.0)),
        Thumb::new("Mid").order(Order::between(Some(0), Some(2), 0.0)),
        Thumb::new("High").order(Order::between(Some(1), None, 0.0)),
    ];
    let spans = [
        ThumbSpan::between(SpanEnd::Start, SpanEnd::Thumb(0), SpanInk::Series(0)).caption("Low".into()),
        ThumbSpan::new(0, 1, SpanInk::Series(1)).caption("Low mid".into()),
        ThumbSpan::new(1, 2, SpanInk::Series(2)).caption("High mid".into()),
        ThumbSpan::between(SpanEnd::Thumb(2), SpanEnd::End, SpanInk::Series(3)).caption("High".into()),
    ];
    ThumbRow::new(data.bind("crossovers", Mixed::each([200.0, 1000.0, 5000.0])), 20.0..=20000.0)
        .scale(SliderScale::Log)
        .thumbs(thumbs)
        .value_texts(["200 Hz".into(), "1000 Hz".into(), "5000 Hz".into()])
        .spans(&spans)
        .label("Crossovers")
        .show(ui)
        .into()
}

/// The same crossovers as blocks two controls tall, each thumb a line across them with its value beside it at the top:
/// a multiband effect's bands.
#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Drag(Grip::new(Thumb::PART)))]
fn thumb_row_crossover_blocks(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let thumbs = [
        Thumb::new("Low").order(Order::between(None, Some(1), 0.0)),
        Thumb::new("Mid").order(Order::between(Some(0), Some(2), 0.0)),
        Thumb::new("High").order(Order::between(Some(1), None, 0.0)),
    ];
    let spans = [
        ThumbSpan::between(SpanEnd::Start, SpanEnd::Thumb(0), SpanInk::Series(0)).caption("Band 1".into()),
        ThumbSpan::new(0, 1, SpanInk::Series(1)).caption("Band 2".into()),
        ThumbSpan::new(1, 2, SpanInk::Series(2)).caption("Band 3".into()),
        ThumbSpan::between(SpanEnd::Thumb(2), SpanEnd::End, SpanInk::Series(3)).caption("Band 4".into()),
    ];
    ThumbRow::new(data.bind("crossovers", Mixed::each([120.0, 2000.0, 10000.0])), 20.0..=20000.0)
        .scale(SliderScale::Log)
        .thumbs(thumbs)
        .value_texts(["120 Hz".into(), "2000 Hz".into(), "10000 Hz".into()])
        .spans(&spans)
        .span_face(SpanFace::Blocks)
        .label("Crossovers")
        .show(ui)
        .into()
}

fn gray(level: u8) -> DataColor {
    DataColor::new(Color32::from_gray(level))
}

/// Black and white, each a split pair: Alt-drag moves a half alone.
fn levels(value: Bind<'_, [Mixed<f64>; 4]>) -> ThumbRow<'_, 4> {
    let ordered = |below, above| Order::between(below, above, 0.0);
    let thumbs = [
        Thumb::new("Black").face(gray(20)).split().order(ordered(None, Some(2))),
        Thumb::new("Black").face(gray(20)).order(ordered(Some(0), Some(2))),
        Thumb::new("White").face(gray(240)).split().order(ordered(Some(1), None)),
        Thumb::new("White").face(gray(240)).order(ordered(Some(1), None)),
    ];
    ThumbRow::new(value, LEVELS).step(1.0).thumbs(thumbs)
}

#[story(ThumbRow<'static, 4>, covers = [Default], drive = Drive::Step)]
fn thumb_row(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    levels(data.bind("levels", Mixed::each([30.0, 60.0, 190.0, 220.0]))).label("Levels").show(ui).into()
}

#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Drag(Grip::new(super::ROW)))]
fn thumb_row_drag(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    levels(data.bind("levels", Mixed::each([30.0, 60.0, 190.0, 220.0]))).label("Levels").show(ui).into()
}

#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Drag(Grip::new(Thumb::PART)))]
fn thumb_row_wrapping(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let thumbs = [
        Thumb::new("Hue from").face(DataColor::new(Color32::from_rgb(220, 60, 60))),
        Thumb::new("Hue to").face(DataColor::new(Color32::from_rgb(220, 160, 60))),
        Thumb::new("Hue to").face(DataColor::new(Color32::from_rgb(60, 160, 220))),
        Thumb::new("Hue to").face(DataColor::new(Color32::from_rgb(160, 60, 220))),
    ];
    ThumbRow::new(data.bind("hues", Mixed::each([330.0, 40.0, 120.0, 250.0])), HUES).step(1.0).wrap().thumbs(thumbs).label("Hues").show(ui).into()
}

#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Never)]
fn thumb_row_hue_range(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let thumbs = [
        Thumb::new("Range outer start").face(gray(150)),
        Thumb::new("Range inner start").face(gray(230)),
        Thumb::new("Range inner end").face(gray(230)),
        Thumb::new("Range outer end").face(gray(150)),
    ];
    ThumbRow::new(data.bind("range", Mixed::each([340.0, 10.0, 50.0, 80.0])), HUES)
        .step(1.0)
        .anchor(Anchor::new(0, 359.0))
        .thumbs(thumbs)
        .label("Hue range")
        .show(ui)
        .into()
}

#[story(ThumbRow<'static, 4>, covers = [Mixed], drive = Drive::Never)]
fn thumb_row_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    levels(data.bind_mixed("mixed", Mixed::<[Mixed<f64>; 4]>::Mixed)).label("Levels").show(ui).into()
}

#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Never)]
fn thumb_row_part_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let row = [Mixed::Same(30.0), Mixed::Mixed, Mixed::Same(190.0), Mixed::Mixed];
    levels(data.bind("part-mixed", row)).label("Levels").show(ui).into()
}

#[story(ThumbRow<'static, 4>, covers = [Invalid], drive = Drive::Never)]
fn thumb_row_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse_over = |row: &[Mixed<f64>; 4]| {
        if row[0].same().is_some_and(|black| *black > LIMIT) { Validity::Refuse(Message::new("Black is above the limit")) } else { Validity::Ok }
    };
    levels(data.bind("over", Mixed::each([150.0, 160.0, 190.0, 220.0])).check(refuse_over)).label("Levels").show(ui).into()
}

/// A row whose second thumb is locked, its value driven by an input elsewhere: it draws as the others and shows its
/// value on hover, and a press or a key moves only the unlocked thumbs.
#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Never)]
fn thumb_row_locked(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let thumbs = [
        Thumb::new("Black").face(gray(20)),
        Thumb::new("Shadows").face(gray(90)).locked(true),
        Thumb::new("Highlights").face(gray(170)),
        Thumb::new("White").face(gray(240)),
    ];
    ThumbRow::new(data.bind("locked", Mixed::each([20.0, 80.0, 170.0, 230.0])), LEVELS).step(1.0).thumbs(thumbs).label("Levels").show(ui).into()
}

/// A row whose second thumb [`opens`](Thumb::opens) and has no default: a double click or Enter on it reports
/// `opened` for the host to show its exact entry, where the other thumbs reset on a double click.
#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Never)]
fn thumb_row_opens(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let thumbs = [
        Thumb::new("Black").face(gray(20)).reset(0.0),
        Thumb::new("Shadows").face(gray(90)).opens(),
        Thumb::new("Highlights").face(gray(170)).reset(192.0),
        Thumb::new("White").face(gray(240)).reset(255.0),
    ];
    ThumbRow::new(data.bind("opens", Mixed::each([20.0, 80.0, 170.0, 230.0])), LEVELS).step(1.0).thumbs(thumbs).label("Levels").show(ui).into()
}

#[story(ThumbRow<'static, 4>, covers = [], drive = Drive::Never)]
fn thumb_row_track_face(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    levels(data.bind("levels", Mixed::each([30.0, 60.0, 190.0, 220.0])))
        .track_face(TrackFace::new(Progress::new(1.0).label("Track")))
        .label("Levels")
        .show(ui)
        .into()
}
