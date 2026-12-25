//! Encode static color glyphs with solid, linear, radial and sweep fills.
//!
//! The caller supplies the font's glyph IDs and colors in design coordinates. The
//! resulting [COLR](https://learn.microsoft.com/en-us/typography/opentype/spec/colr)
//! and [CPAL](https://learn.microsoft.com/en-us/typography/opentype/spec/cpal) tables
//! retain COLR version 0 for glyphs that need only ordinary palette layers.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::BTreeMap;
use write_fonts::{
    tables::{
        colr::{
            Affine2x3, BaseGlyph, BaseGlyphList, BaseGlyphPaint, ColorLine, ColorStop as OtStop, Colr, Extend as OtExtend, Layer as OtLayer,
            LayerList, Paint, PaintColrLayers, PaintGlyph, PaintLinearGradient, PaintRadialGradient, PaintSolid, PaintSweepGradient, PaintTransform,
        },
        cpal::{ColorRecord, Cpal},
    },
    types::{F2Dot14, FWord, Fixed, GlyphId16, UfWord},
};

#[cfg(test)]
mod tests;

const OPAQUE: u16 = 16384;

/// The gradient's behavior outside the first and last stops.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Extend {
    Pad,
    Repeat,
    Reflect,
}

/// A palette color with opacity, at a signed 2.14 gradient position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorStop {
    pub offset: i16,
    pub palette_index: u16,
    /// Unsigned 2.14 value in the range 0..=16384.
    pub alpha: u16,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Gradient {
    pub extend: Extend,
    pub stops: Vec<ColorStop>,
}

/// The fill of an outline in a color glyph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Fill {
    Solid {
        palette_index: u16,
        alpha: u16,
    },
    Linear {
        points: [[i16; 2]; 3],
        gradient: Gradient,
    },
    Radial {
        centers: [[i16; 2]; 2],
        radii: [u16; 2],
        gradient: Gradient,
    },
    /// Angles use COLR's biased signed 2.14 representation:
    /// counter-clockwise degrees = (angle / 16384 + 1) * 180.
    Sweep {
        center: [i16; 2],
        angles: [i16; 2],
        gradient: Gradient,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layer {
    pub glyph: u16,
    pub fill: Fill,
    /// Optional affine transform of the fill only, in signed 16.16 values,
    /// ordered xx, yx, xy, yy, dx, dy.
    pub transform: Option<[i32; 6]>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Glyph {
    pub base: u16,
    /// Back to front, in painting order.
    pub layers: Vec<Layer>,
}

pub struct Tables {
    pub colr: Vec<u8>,
    pub cpal: Vec<u8>,
}

/// Encode glyphs using equal-length RGBA palettes. The first palette is the default.
/// The glyph count must match maxp, and byte_limit bounds both returned tables.
pub fn encode(glyph_count: u16, glyphs: &[Glyph], palettes: &[Vec<[u8; 4]>], byte_limit: usize) -> Result<Tables, String> {
    let entries = palettes.first().map_or(0, Vec::len);
    let count = u16::try_from(palettes.len()).map_err(|_| "Too many COLR palettes.")?;
    let total = entries.checked_mul(palettes.len()).and_then(|n| u16::try_from(n).ok()).ok_or("Too many CPAL color records.")?;
    if glyph_count == 0 || glyphs.is_empty() || entries == 0 || palettes.iter().any(|palette| palette.len() != entries) {
        return Err("Invalid color glyph or palette count.".into());
    }
    let records = palettes.iter().flatten().map(|&[r, g, b, a]| ColorRecord::new(b, g, r, a)).collect();
    let entries = entries as u16;
    let starts = (0..count).map(|index| index * entries).collect();
    let cpal = write_fonts::dump_table(&Cpal::new(entries, count, total, Some(records), starts)).map_err(|error| error.to_string())?;
    if cpal.len() > byte_limit {
        return Err("Color font tables exceed the byte limit.".into());
    }

    let mut sorted = BTreeMap::new();
    for glyph in glyphs {
        if glyph.base >= glyph_count || glyph.layers.is_empty() || sorted.insert(glyph.base, glyph).is_some() {
            return Err("Invalid or duplicate color base glyph.".into());
        }
    }
    let mut bases = Vec::new();
    let mut v0_layers = Vec::new();
    let mut v1_bases = Vec::new();
    let mut v1_layers = Vec::new();
    for (base, glyph) in sorted {
        let mut paints = Vec::with_capacity(glyph.layers.len());
        // The glyph's layers as version 0 has them, while each one is an opaque palette color in place.
        let mut simple = Some(Vec::with_capacity(glyph.layers.len()));
        for layer in &glyph.layers {
            if layer.glyph >= glyph_count {
                return Err("Unknown color layer glyph.".into());
            }
            match (&mut simple, &layer.fill) {
                (Some(simple), Fill::Solid { palette_index, alpha: OPAQUE }) if layer.transform.is_none() => {
                    simple.push(OtLayer::new(GlyphId16::new(layer.glyph), *palette_index));
                }
                _ => simple = None,
            }
            paints.push(layer_paint(layer, entries)?);
        }
        if let Some(simple) = simple {
            let first = u16::try_from(v0_layers.len()).map_err(|_| "Too many COLR version 0 layers.")?;
            let count = u16::try_from(glyph.layers.len()).map_err(|_| "Too many COLR version 0 layers.")?;
            if first.checked_add(count).is_none() {
                return Err("Too many COLR version 0 layers.".into());
            }
            bases.push(BaseGlyph::new(GlyphId16::new(base), first, count));
            v0_layers.extend(simple);
        } else {
            v1_bases.push(BaseGlyphPaint::new(GlyphId16::new(base), layer_group(paints, &mut v1_layers)?));
        }
    }
    let base_count = bases.len() as u16;
    let layer_count = v0_layers.len() as u16;
    let mut colr = Colr::new(base_count, (!bases.is_empty()).then_some(bases), (!v0_layers.is_empty()).then_some(v0_layers), layer_count);
    if !v1_bases.is_empty() {
        colr.base_glyph_list = Some(BaseGlyphList::new(v1_bases.len() as u32, v1_bases)).into();
    }
    if !v1_layers.is_empty() {
        colr.layer_list = Some(LayerList::new(v1_layers.len() as u32, v1_layers)).into();
    }
    let colr = write_fonts::dump_table(&colr).map_err(|error| error.to_string())?;
    if colr.len().checked_add(cpal.len()).is_none_or(|n| n > byte_limit) {
        return Err("Color font tables exceed the byte limit.".into());
    }
    Ok(Tables { colr, cpal })
}

fn color_index(index: u16, entries: u16, alpha: u16) -> Result<F2Dot14, String> {
    if (index >= entries && index != u16::MAX) || alpha > OPAQUE {
        return Err("Invalid color palette index or opacity.".into());
    }
    Ok(F2Dot14::from_bits(alpha as i16))
}

fn line(gradient: &Gradient, entries: u16) -> Result<ColorLine, String> {
    let mut stops = gradient.stops.clone();
    let count = u16::try_from(stops.len()).map_err(|_| "Too many color stops.")?;
    if stops.len() < 2 {
        return Err("Use at least two gradient stops.".into());
    }
    // Stable ordering preserves the two sides of a hard stop.
    stops.sort_by_key(|stop| stop.offset);
    if gradient.extend != Extend::Pad && stops.first().zip(stops.last()).is_some_and(|(first, last)| first.offset == last.offset) {
        return Err("A repeating gradient must span distinct stop positions.".into());
    }
    let stops = stops
        .into_iter()
        .map(|stop| Ok(OtStop::new(F2Dot14::from_bits(stop.offset), stop.palette_index, color_index(stop.palette_index, entries, stop.alpha)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let extend = match gradient.extend {
        Extend::Pad => OtExtend::Pad,
        Extend::Repeat => OtExtend::Repeat,
        Extend::Reflect => OtExtend::Reflect,
    };
    Ok(ColorLine::new(extend, count, stops))
}

fn layer_paint(layer: &Layer, entries: u16) -> Result<Paint, String> {
    let w = FWord::new;
    let mut paint = match &layer.fill {
        Fill::Solid { palette_index, alpha } => Paint::Solid(PaintSolid::new(*palette_index, color_index(*palette_index, entries, *alpha)?)),
        Fill::Linear { points: [[x0, y0], [x1, y1], [x2, y2]], gradient } => {
            let dx = i64::from(*x1) - i64::from(*x0);
            let dy = i64::from(*y1) - i64::from(*y0);
            let ux = i64::from(*x2) - i64::from(*x0);
            let uy = i64::from(*y2) - i64::from(*y0);
            if dx * uy == dy * ux {
                return Err("Gradient points must form a nondegenerate color line.".into());
            }
            Paint::LinearGradient(PaintLinearGradient::new(line(gradient, entries)?, w(*x0), w(*y0), w(*x1), w(*y1), w(*x2), w(*y2)))
        }
        Fill::Radial { centers: [[x0, y0], [x1, y1]], radii: [r0, r1], gradient } => {
            if (*x0, *y0, *r0) == (*x1, *y1, *r1) || (*r0 == 0 && *r1 == 0) {
                return Err("Gradient circles must describe a nonempty radial fill.".into());
            }
            Paint::RadialGradient(PaintRadialGradient::new(
                line(gradient, entries)?,
                w(*x0),
                w(*y0),
                UfWord::new(*r0),
                w(*x1),
                w(*y1),
                UfWord::new(*r1),
            ))
        }
        Fill::Sweep { center: [x, y], angles: [start, end], gradient } => {
            if start == end && gradient.extend != Extend::Pad {
                return Err("A repeating sweep must span distinct angles.".into());
            }
            Paint::SweepGradient(PaintSweepGradient::new(
                line(gradient, entries)?,
                w(*x),
                w(*y),
                F2Dot14::from_bits(*start),
                F2Dot14::from_bits(*end),
            ))
        }
    };
    if let Some([xx, yx, xy, yy, dx, dy]) = layer.transform {
        if i128::from(xx) * i128::from(yy) == i128::from(xy) * i128::from(yx) {
            return Err("Gradient transform must be invertible.".into());
        }
        let f = Fixed::from_bits;
        paint = Paint::Transform(PaintTransform::new(paint, Affine2x3::new(f(xx), f(yx), f(xy), f(yy), f(dx), f(dy))));
    }
    Ok(Paint::Glyph(PaintGlyph::new(paint, GlyphId16::new(layer.glyph))))
}

fn layer_group(mut paints: Vec<Paint>, list: &mut Vec<Paint>) -> Result<Paint, String> {
    // A PaintColrLayers node has an eight-bit count. Group larger layer
    // lists in order without changing the source-over composition.
    while paints.len() > 255 {
        let mut groups = Vec::with_capacity(paints.len().div_ceil(255));
        let mut iter = paints.into_iter();
        loop {
            let chunk: Vec<_> = iter.by_ref().take(255).collect();
            if chunk.is_empty() {
                break;
            }
            groups.push(layer_group(chunk, list)?);
        }
        paints = groups;
    }
    if paints.len() == 1 {
        return paints.pop().ok_or_else(|| "Missing color paint layer.".into());
    }
    let first = u32::try_from(list.len()).map_err(|_| "Too many color paint layers.")?;
    let count = paints.len() as u8;
    first.checked_add(u32::from(count)).ok_or("Too many color paint layers.")?;
    list.extend(paints);
    Ok(Paint::ColrLayers(PaintColrLayers::new(count, first)))
}
