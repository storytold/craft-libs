//! The label step: the label beside or above a fill-width control, and the trailing group a `Field`, the label step's
//! container, ends its row with.

pub(crate) mod after_wrap;
pub(crate) mod align;
pub(crate) mod baseline;
pub(crate) mod bracket;
pub(crate) mod caption;
pub(crate) mod click;
pub(crate) mod field_name;
pub(crate) mod field_row;
pub(crate) mod field_trailing;
pub mod group;
pub(crate) mod hit;
pub(crate) mod hold;
pub(crate) mod inside;
pub mod kit;
pub(crate) mod line;
pub(crate) mod link;
pub(crate) mod reach;
pub(crate) mod reset;
pub(crate) mod rounding;
pub(crate) mod row_least;
pub(crate) mod scheme;
pub(crate) mod scrub_drags;
pub(crate) mod short;
pub(crate) mod stacked;
pub(crate) mod tip_pointer;
pub(crate) mod tooltip;
pub(crate) mod wrap;

use self::kit::{Field, Wide};
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::testing::{Frames, trial};
use egui::{Pos2, Rect, Vec2};

/// The value the scrub trials start from.
const START: f64 = 10.0;
/// How far right of the row start a label beside its control begins at least.
const BESIDE: f32 = 20.0;
/// How far below the row start a stacked label begins at least.
const STACKED: f32 = 5.0;
const ROW_A: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(310.0, 40.0) };

#[trial]
fn a_label_stays_beside_a_fill_width_control_and_follows_the_row_width() {
    let mut frames = Frames::new();
    let rect = std::cell::Cell::new(Rect::NOTHING);
    let at = |frames: &mut Frames, width: f32, count: usize| {
        let row = Rect::from_min_size(ROW_A.min, Vec2::new(width, 60.0));
        frames.idle(count, |ui| {
            Field::new("Opacity", SideLabel::new()).id_salt("fill").show_at(ui, row, |ui, _| {
                rect.set(Wide::new().show(ui).rect);
            });
        });
        rect.get()
    };
    let wide = at(&mut frames, 300.0, 6);
    assert!(wide.min.x > ROW_A.min.x + BESIDE, "a wide row keeps the label beside a control that fills its width: {wide:?}");
    let narrow = at(&mut frames, 80.0, 4);
    assert!(narrow.min.y > ROW_A.min.y + STACKED, "a row narrower than label, gap and the control's minimum stacks the label: {narrow:?}");
    let again = at(&mut frames, 300.0, 4);
    assert!(again.min.x > ROW_A.min.x + BESIDE, "the label returns beside the control when the row widens: {again:?}");
}
