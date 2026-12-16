//! WordArt styles: named looks for decorative text, as data.
//!
//! A [`WordArtStyle`] says how the letters of a text are filled and outlined, what is drawn
//! around them (shadow, glow, reflection) and, optionally, which preset text warp
//! ([`crate::warp`]) bends them. Every colour is a theme slot with transforms, never a fixed
//! RGB value, so a style takes the colours of whatever theme the document uses.
//!
//! The table is app-neutral: an app maps a style onto its own text properties and paints its
//! gallery tiles; nothing here draws or edits a document. Lengths are points.

use crate::color::{ColorScheme, ColorTransform, SchemeSlot};
use crate::style::{ColorRef, Effects, Fill, Glow, Gradient, GradientShape, GradientStop, Line, Reflection, Shadow};

/// One WordArt style.
#[derive(Clone, Debug, PartialEq)]
pub struct WordArtStyle {
    /// Stable id for commands and files (`"solid"`).
    pub id: &'static str,
    /// English name for the gallery; apps translate it.
    pub label: &'static str,
    /// Fill of the letters: [`Fill::None`] draws only the outline.
    pub fill: Fill,
    /// Line around the letters.
    pub line: Option<Line>,
    /// Shadow, glow and reflection of the letters.
    pub effects: Effects,
    /// Preset text warp (`a:prstTxWarp`) applied with the style, one of [`crate::warp`]'s presets.
    pub warp: Option<&'static str>,
}

impl WordArtStyle {
    /// The colour the letters show at a glance, resolved in `scheme`: the fill's colour (a
    /// gradient's middle stop), or the line's colour for hollow letters. Plain-text fallbacks
    /// (caret, exports without effects) use it.
    pub fn main_color(&self, scheme: &ColorScheme) -> Option<crate::color::Rgba> {
        let from_fill = |f: &Fill| match f {
            Fill::Solid { color } => Some(color.resolve(scheme, None)),
            Fill::Gradient(g) => {
                let stops = g.sorted_stops();
                stops.get(stops.len() / 2).map(|s| s.color.resolve(scheme, None))
            }
            _ => None,
        };
        from_fill(&self.fill).or_else(|| self.line.as_ref().and_then(|l| l.fill.as_ref()).and_then(from_fill))
    }
}

fn slot(s: SchemeSlot) -> ColorRef {
    ColorRef::scheme(s)
}

fn solid(s: SchemeSlot) -> Fill {
    Fill::solid(slot(s))
}

fn line(s: SchemeSlot, width: f64) -> Option<Line> {
    Some(Line::solid(slot(s), width))
}

/// A top-to-bottom gradient from `a` to `b`.
fn gradient(a: SchemeSlot, b: SchemeSlot) -> Fill {
    let stop = |pos, s| GradientStop { pos, color: slot(s) };
    Fill::Gradient(Gradient {
        stops: vec![stop(0.0, a), stop(1.0, b)],
        shape: Some(GradientShape::Linear { angle: 90.0, scaled: false }),
        flip: None,
        rotate_with_shape: Some(true),
        tile: [0.0; 4],
    })
}

/// The WordArt styles, in gallery order.
pub fn styles() -> Vec<WordArtStyle> {
    use SchemeSlot::{Accent1, Accent2, Accent4, Accent5, Dk2, Lt1};
    let plain = |id, label, fill, line| WordArtStyle { id, label, fill, line, effects: Effects::default(), warp: None };
    vec![
        plain("solid", "Solid Accent", solid(Accent1), None),
        plain("outlined", "Light with Outline", solid(Lt1), line(Accent1, 1.0)),
        plain("hollow", "Hollow", Fill::None, line(Dk2, 1.0)),
        plain("gradient", "Accent Gradient", gradient(Accent1, Accent4), None),
        WordArtStyle {
            effects: Effects {
                outer_shadow: Some(Shadow {
                    color: ColorRef::scheme(SchemeSlot::Dk1).with(ColorTransform::Alpha(45_000)),
                    blur: 3.0,
                    dist: 3.0,
                    dir: 45.0,
                    inner: false,
                    sx: 1.0,
                    sy: 1.0,
                    kx: 0.0,
                    ky: 0.0,
                    align: String::new(),
                    rotate_with_shape: false,
                }),
                ..Effects::default()
            },
            ..plain("shadowed", "Dark with Shadow", solid(Dk2), None)
        },
        WordArtStyle {
            effects: Effects {
                glow: Some(Glow { color: ColorRef::scheme(Accent1).with(ColorTransform::Alpha(45_000)), radius: 6.0 }),
                ..Effects::default()
            },
            ..plain("glowing", "Soft Glow", solid(Lt1), line(Accent1, 0.5))
        },
        WordArtStyle {
            effects: Effects {
                reflection: Some(Reflection { blur: 0.5, start_alpha: 0.5, end_alpha: 0.0, end_pos: 0.5, ..Reflection::default() }),
                ..Effects::default()
            },
            ..plain("reflected", "Accent with Reflection", solid(Accent1), None)
        },
        plain("sunset", "Warm Gradient with Outline", gradient(Accent2, Accent5), line(Dk2, 0.5)),
    ]
}

/// The style `id` (see [`styles`]); `None` for an unknown id.
pub fn style(id: &str) -> Option<WordArtStyle> {
    styles().into_iter().find(|s| s.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;

    fn scheme(base: u8) -> ColorScheme {
        ColorScheme::new("t", std::array::from_fn(|i| Rgba::rgb(base.wrapping_add(i as u8 * 17), (i as u8).wrapping_mul(40), base)))
    }

    #[test]
    fn ids_are_unique_and_found() {
        let all = styles();
        for (i, s) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|o| o.id != s.id), "{} repeats", s.id);
            assert_eq!(style(s.id).as_ref(), Some(s));
        }
        assert!(style("no such style").is_none());
    }

    #[test]
    fn a_style_follows_the_theme() {
        // Every style that shows a colour shows a different one under another theme: no colour
        // is fixed in the table.
        let (a, b) = (scheme(10), scheme(200));
        for s in styles() {
            let (ca, cb) = (s.main_color(&a), s.main_color(&b));
            assert!(ca.is_some(), "{} shows no colour", s.id);
            assert_ne!(ca, cb, "{} ignores the theme", s.id);
        }
    }
}
