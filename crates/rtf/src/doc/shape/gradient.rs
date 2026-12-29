//! A shape's gradient fill: the `fillType`, `fillBackColor`, `fillBackOpacity`, `fillAngle` and
//! `fillFocus` properties, which are the OfficeArt ones of the same names ([MS-ODRAW] 2.3.7).

use craft_wordmodel::fill::{Fill, Gradient, GradientFlip, GradientKind};
use craft_wordmodel::props::Rgb;
use craft_wordmodel::wordart::GradStop;
use std::sync::Arc;

/// The properties read, as the file gives them.
#[derive(Default)]
pub(super) struct Props {
    kind: Option<i64>,
    back: Option<Rgb>,
    back_opacity: Option<i64>,
    angle: i64,
    focus: i64,
}

/// Percent, from an opacity in 65536ths.
fn transparency(opacity: Option<i64>) -> f32 {
    opacity.map_or(0.0, |o| 100.0 - o.clamp(0, 65_536) as f32 / 655.36)
}

impl Props {
    /// Keeps the property `name` when it is one of a gradient's.
    pub(super) fn set(&mut self, name: &str, value: Option<i64>) -> bool {
        match name {
            "fillType" => self.kind = value,
            "fillBackColor" => self.back = value.and_then(super::colorref),
            "fillBackOpacity" => self.back_opacity = value,
            "fillAngle" => self.angle = value.unwrap_or(0),
            "fillFocus" => self.focus = value.unwrap_or(0),
            _ => return false,
        }
        true
    }

    /// The gradient of a shape filled with `color`, or `None` when its fill isn't a linear one
    /// (`msofillShade` and `msofillShadeScale`).
    pub(super) fn fill(&self, color: Rgb, opacity: Option<i64>) -> Option<Fill> {
        if !matches!(self.kind, Some(4 | 7)) {
            return None;
        }
        let fore = |pos| GradStop { pos, color, transparency: transparency(opacity) };
        let back = |pos| GradStop { pos, color: self.back.unwrap_or(Rgb::WHITE), transparency: transparency(self.back_opacity) };
        // Without a focus the gradient starts at the back colour, and at ±100 % at the shape's own.
        // In between, the back colour is at the focus and the shape's at both ends; a negative
        // focus swaps them.
        let at = self.focus.unsigned_abs().min(100) as f32;
        let stops = match self.focus {
            0 => vec![back(0.0), fore(100.0)],
            _ if at >= 100.0 => vec![fore(0.0), back(100.0)],
            f if f > 0 => vec![fore(0.0), back(at), fore(100.0)],
            _ => vec![back(0.0), fore(at), back(100.0)],
        };
        // The file's angle (16.16 fixed point) turns counterclockwise from a gradient that runs
        // down the shape; the model's turns clockwise from one that runs to the right.
        let angle = (90.0 - self.angle as f64 / 65_536.0).rem_euclid(360.0) as f32;
        // `msofillShadeScale` turns the angle with the shape's proportions.
        let kind = GradientKind::Linear { angle, scaled: self.kind == Some(7) };
        Fill::Gradient(Arc::new(Gradient { stops, kind, tile: None, rot_with_shape: true, flip: GradientFlip::None })).sanitized()
    }
}

#[cfg(test)]
mod tests {
    use craft_wordmodel::para::InlineObject;

    use super::*;
    use crate::doc::import;

    /// The fill of a red rectangle with a blue back colour and the properties `props`.
    fn fill(props: &str) -> Option<Fill> {
        let props: String =
            props.split_whitespace().map(|p| p.split_once('=').unwrap()).map(|(n, v)| format!(r"{{\sp{{\sn {n}}}{{\sv {v}}}}}")).collect();
        let shape = r"\shpright2000\shpbottom1000{\sp{\sn shapeType}{\sv 1}}{\sp{\sn fillColor}{\sv 255}}{\sp{\sn fillBackColor}{\sv 16711680}}";
        let d = import(format!(r"{{\rtf1\pard {{\shp{{\*\shpinst{shape}{props}}}}}\par}}").as_bytes()).unwrap();
        let shapes = d.body.iter().filter_map(|b| b.as_para()).flat_map(|p| p.objects.iter());
        let fills: Vec<Option<Fill>> =
            shapes.filter_map(|o| if let InlineObject::Shape { fill, .. } = o { Some(fill.clone()) } else { None }).collect();
        assert_eq!(fills.len(), 1);
        fills.into_iter().next().unwrap()
    }

    fn gradient(props: &str) -> Arc<Gradient> {
        match fill(props) {
            Some(Fill::Gradient(g)) => g,
            other => panic!("{props}: {other:?}"),
        }
    }

    const RED: Rgb = Rgb(255, 0, 0);
    const BLUE: Rgb = Rgb(0, 0, 255);

    #[test]
    fn a_gradients_colors_stand_around_its_focus() {
        let stops =
            |focus: &str| -> Vec<(f32, Rgb)> { gradient(&format!("fillType=7 fillFocus={focus}")).stops.iter().map(|s| (s.pos, s.color)).collect() };
        assert_eq!(stops("0"), [(0.0, BLUE), (100.0, RED)]);
        assert_eq!(stops("50"), [(0.0, RED), (50.0, BLUE), (100.0, RED)]);
        assert_eq!(stops("-20"), [(0.0, BLUE), (20.0, RED), (100.0, BLUE)]);
        assert_eq!(stops("100"), [(0.0, RED), (100.0, BLUE)]);
        // Outside the range it is held to it.
        assert_eq!(stops("-9223372036854775808"), stops("100"));
    }

    #[test]
    fn a_gradients_angle_turns_counterclockwise_from_downwards() {
        let angle = |degrees: i64| match gradient(&format!("fillType=4 fillAngle={}", degrees * 65_536)).kind {
            GradientKind::Linear { angle, .. } => angle,
            other => panic!("{other:?}"),
        };
        assert_eq!([0, 90, -45, -90, 180].map(angle), [90.0, 0.0, 135.0, 180.0, 270.0]);
    }

    #[test]
    fn only_a_scaled_gradients_angle_follows_the_shapes_proportions() {
        let scaled = |kind: &str| matches!(gradient(&format!("fillType={kind} fillAngle=2949120")).kind, GradientKind::Linear { scaled: true, .. });
        assert_eq!(["4", "7"].map(scaled), [false, true]);
    }

    #[test]
    fn each_color_of_a_gradient_has_its_own_opacity() {
        let g = gradient("fillType=7 fillBackOpacity=16384 fillFocus=100");
        assert_eq!(g.stops.iter().map(|s| s.transparency).collect::<Vec<_>>(), [0.0, 75.0]);
    }

    #[test]
    fn only_a_filled_shape_has_a_gradient() {
        assert_eq!(fill("fillType=7 fFilled=0"), None);
        assert!(matches!(fill("fillType=0 fillFocus=50"), Some(Fill::Solid { color: RED, .. })));
    }
}
