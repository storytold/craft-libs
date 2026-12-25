//! [`RulerBar`]: the Ruler tool's options as children of the app's options bar: the seven readouts, Use Measurement
//! Scale, Straighten Layer and Clear.

use super::model::RulerLine;
use super::words::RulerWords;
use craft_ui::buttons::Button;
use craft_ui::canvas::{CanvasRulers, RulerText};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Gap, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Divider, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Env, Label, UnitKind, Units};
use craft_ui::style::TypeRole;
use egui::{Response, Ui};

/// The digits of a scaled readout, of a length in pixels and of the zeros shown with no line.
const DECIMALS: usize = 2;

/// The digits of the angle.
const ANGLE_DECIMALS: usize = 1;

/// What the Ruler bar reported this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct RulerBarOutput {
    /// The strip's response.
    pub response: Response,
    /// Straighten Layer was clicked: the app runs its command.
    pub straighten_layer: bool,
    /// Clear was clicked: the app clears the line.
    pub clear: bool,
}

impl Outcome for RulerBarOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Ruler tool's options, shown as children of the app's options bar.
///
/// - Readouts X, Y (the start), W, H (end minus start), A, L1 and L2 (blank without a protractor), each a caption and
///   a tabular value; live while the line is dragged (the app passes the line of this pass). While Use Measurement
///   Scale is off, X, Y, W and H are numbers in the canvas's ruler units ([`rulers`](Self::rulers)) with no unit
///   name, at the unit's digits (pixels 0, inches 3, centimetres and picas 2, millimetres and points 1, percent 1
///   with `%`, of the width for X and W and of the height for Y and H); L1 and L2 take two digits in pixels, the
///   unit's digits in the other length units and are blank in percent. Scaled values have two digits. A has one
///   digit and `°`. Every value keeps its trailing zeros, and one that rounds to zero is never `-0`. Without a line
///   the readouts are `0.00`, A is `0.0°` and L2 is blank.
/// - Use Measurement Scale multiplies X, Y, W, H, L1 and L2 by the scale factor, not the angle
///   ([`RulerReading::scaled`](super::RulerReading::scaled)); the values are then plain numbers in the scale's own
///   unit, which the bar does not know.
/// - One rule after the readouts, then the check box, Straighten Layer (disabled with no line or without
///   [`can_straighten`](Self::can_straighten)) and Clear (disabled with no line).
/// - **AccessKit:** each readout is a field named by the `*_name` words, valued with its text.
#[must_use = "show the bar's children with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct RulerBar<'a> {
    line: Option<RulerLine>,
    use_scale: Bind<'a, bool>,
    /// The measurement scale's factor (document units to the scale's units).
    #[prop(quantity = "scale factor")]
    factor: f64,
    /// The units of the canvas the line is on, which `CanvasSpace::rulers` gives: the bar sits outside the canvas, so
    /// it cannot read them itself. Default: document pixels.
    #[prop]
    rulers: CanvasRulers,
    /// Whether Straighten Layer can run: the app's command state (the document has a layer to turn). It also needs a line.
    #[prop]
    can_straighten: bool,
}

impl<'a> RulerBar<'a> {
    /// The bar for `line`, with the Use Measurement Scale check box editing `use_scale`.
    pub fn new(line: Option<RulerLine>, use_scale: Bind<'a, bool>) -> Self {
        Self { line, use_scale, factor: 1.0, rulers: CanvasRulers::default(), can_straighten: true }
    }

    /// Shows the bar's children.
    pub fn show(self, ui: &mut Ui) -> RulerBarOutput {
        let Self { line, mut use_scale, factor, rulers, can_straighten } = self;
        let env = Env::of(ui);
        let words = env.words::<RulerWords>();
        let units = env.units();
        let mut straighten_layer = false;
        let mut clear = false;
        // The readouts and controls are the bar's members, spaced as the bar spaces them.
        let shown = Row::new().gap(Gap::Item).show(ui, |ui, cx| {
            let scaled = use_scale.reborrow().read(cx).is_some_and(|held| matches!(held, craft_behavior::Mixed::Same(true)));
            let values = ruler_readouts(line, scaled.then_some(factor), &rulers, &units);
            let names = [&words.x_name, &words.y_name, &words.w_name, &words.h_name, &words.angle_name, &words.l1_name, &words.l2_name];
            for ((salt, name), value) in ["x", "y", "w", "h", "angle", "l1", "l2"].into_iter().zip(names).zip(values) {
                readout(ui, salt, name.clone(), value);
            }
            Divider::vertical().show(ui);
            Checkbox::new(use_scale.reborrowed()).label(words.use_scale.clone()).show(ui);
            let enabled = line.is_some();
            straighten_layer = clicked(&Button::new(words.straighten_layer.clone()).enabled(enabled && can_straighten).show(ui));
            clear = clicked(&Button::new(words.clear.clone()).enabled(enabled).show(ui));
        });
        RulerBarOutput { response: shown.output, straighten_layer, clear }
    }
}

/// The digits X, Y, W and H take in the ruler unit `kind` while the scale is off.
fn unit_decimals(kind: UnitKind) -> usize {
    match kind {
        UnitKind::Pixels => 0,
        UnitKind::Inches => 3,
        UnitKind::Centimetres | UnitKind::Picas => 2,
        UnitKind::Millimetres | UnitKind::Points | UnitKind::Percent => 1,
        other => *other.decimals().end(),
    }
}

/// `n`, or zero when it rounds to zero at `decimals` digits: no `-0.0` for `atan2(-0.0, dx)` or an angle of -0.03°.
fn signed_unless_zero(n: f64, decimals: usize) -> f64 {
    let scale = 10f64.powi(i32::try_from(decimals).unwrap_or(0));
    if (n * scale).abs() < 0.5 { 0.0 } else { n }
}

/// The texts [`RulerBar`] shows for X, Y, W, H, A, L1 and L2 (in that order; blank is empty): `line` measured with
/// `rulers` and written by `units`, multiplied by `scale` (the measurement scale's factor) when Use Measurement
/// Scale is on.
pub fn ruler_readouts(line: Option<RulerLine>, scale: Option<f64>, rulers: &CanvasRulers, units: &Units) -> [String; 7] {
    let fixed = |n: f64, decimals: usize| units.number_ungrouped(signed_unless_zero(n, decimals), decimals..=decimals);
    let angle = |a: f64| units.text(UnitKind::Degrees, signed_unless_zero(a, ANGLE_DECIMALS), ANGLE_DECIMALS..=ANGLE_DECIMALS);
    let Some(line) = line else {
        let zero = fixed(0.0, DECIMALS);
        return [zero.clone(), zero.clone(), zero.clone(), zero.clone(), angle(0.0), zero, String::new()];
    };
    let r = line.reading();
    // A position or a size along the axis `ruler` measures.
    let along = |ruler: &RulerText, value: f64| -> String {
        if let Some(factor) = scale {
            return fixed(value * factor, DECIMALS);
        }
        let (n, decimals) = (ruler.units.distance(value, 0.0), unit_decimals(ruler.kind));
        if ruler.kind == UnitKind::Percent {
            units.text(UnitKind::Percent, signed_unless_zero(n, decimals), decimals..=decimals)
        } else {
            fixed(n, decimals)
        }
    };
    // A line's length: no percent of a length along no one axis.
    let length = |value: f64| -> String {
        if let Some(factor) = scale {
            return fixed(value * factor, DECIMALS);
        }
        let n = rulers.x.units.distance(value, 0.0);
        match rulers.x.kind {
            UnitKind::Percent => String::new(),
            UnitKind::Pixels => fixed(n, DECIMALS),
            kind => fixed(n, unit_decimals(kind)),
        }
    };
    [
        along(&rulers.x, r.x),
        along(&rulers.y, r.y),
        along(&rulers.x, r.w),
        along(&rulers.y, r.h),
        angle(r.angle),
        length(r.l1),
        r.l2.map_or_else(String::new, length),
    ]
}

/// One readout: a caption above a tabular value, named `name` for AccessKit.
fn readout(ui: &mut Ui, salt: &'static str, name: Label, value: String) {
    Field::new(name).id_salt(salt).value(value.clone()).show(ui, |ui, _| {
        Text::new(value.clone()).role(TypeRole::Mono).show(ui);
    });
}
