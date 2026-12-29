//! Encode unhinted cubic outlines and horizontal metrics for OpenType variable fonts.
//!
//! The caller supplies the default outlines and the deltas for each normalized variation
//! region, in glyph ID order. The returned CFF2 and HVAR tables use the caller's axis order.
//! The surrounding font supplies its own cmap, fvar, hmtx and other OpenType tables.
//!
//! See the [CFF2](https://learn.microsoft.com/en-us/typography/opentype/spec/cff2)
//! and [HVAR](https://learn.microsoft.com/en-us/typography/opentype/spec/hvar) specifications.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use write_fonts::tables::hvar::Hvar;
use write_fonts::tables::variations::ivs_builder::VariationStoreBuilder;
use write_fonts::tables::variations::{
    DeltaSetIndexMap, ItemVariationData, ItemVariationStore, RegionAxisCoordinates, VariationRegion, VariationRegionList,
};
use write_fonts::types::F2Dot14;

const MAX_CHARSTRING_BYTES: usize = 65_535;
const MAX_STACK: usize = 513;
const MAX_REGIONS_PER_GLYPH: usize = MAX_STACK - 7;

/// A variation region along one normalized axis, in signed 2.14 coordinates.
/// Use zero for all three coordinates when this region does not constrain the axis.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AxisRegion {
    pub start: i16,
    pub peak: i16,
    pub end: i16,
}

/// Absolute coordinates of an unhinted cubic contour, in font units.
/// A new Move closes the previous contour, as does the end of the glyph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CubicCommand {
    Move([i16; 2]),
    Line([i16; 2]),
    Curve([i16; 6]),
}

impl CubicCommand {
    fn operands(&self) -> (&[i16], u8) {
        match self {
            Self::Move(points) => (points, 21),
            Self::Line(points) => (points, 5),
            Self::Curve(points) => (points, 8),
        }
    }
}

/// Additive coordinate and metric deltas for one glyph in a variation region.
/// Outline deltas follow the same commands and point order as the default outline.
/// An empty outline delta changes only metrics.
#[derive(Clone, Debug)]
pub struct GlyphVariation {
    pub region: u16,
    pub outline_deltas: Vec<CubicCommand>,
    pub advance_delta: i16,
    pub left_bearing_delta: i16,
    pub right_bearing_delta: i16,
}

/// Default outline and variation data for one glyph ID, including empty space glyphs.
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub outline: Vec<CubicCommand>,
    pub variations: Vec<GlyphVariation>,
}

/// The two tables that describe cubic outlines and their horizontal metric variation.
pub struct Tables {
    pub cff2: Vec<u8>,
    pub hvar: Vec<u8>,
}

/// Encode a font with 1000 units per em. Region axes must match fvar's axis order.
/// Glyphs must be in glyph ID order, starting with .notdef.
/// The byte limit bounds the combined size of the returned tables.
pub fn encode(axis_count: u16, regions: &[Vec<AxisRegion>], glyphs: &[Glyph], byte_limit: usize) -> Result<Tables, String> {
    encode_tables(axis_count, regions, glyphs, byte_limit, true)
}

/// Encode advances in HVAR and obtain side bearings from the interpolated CFF2 outlines.
/// Use this when a glyph's horizontal extrema can change between supplied designs.
pub fn encode_advance_only(axis_count: u16, regions: &[Vec<AxisRegion>], glyphs: &[Glyph], byte_limit: usize) -> Result<Tables, String> {
    encode_tables(axis_count, regions, glyphs, byte_limit, false)
}

fn encode_tables(
    axis_count: u16,
    regions: &[Vec<AxisRegion>],
    glyphs: &[Glyph],
    byte_limit: usize,
    include_side_bearings: bool,
) -> Result<Tables, String> {
    if axis_count == 0 || regions.len() > usize::from(u16::MAX) || glyphs.is_empty() || glyphs.len() > usize::from(u16::MAX) {
        return Err("Invalid CFF2 axis, region or glyph count.".into());
    }
    let regions = checked_regions(axis_count, regions)?;
    let mut programs = Vec::with_capacity(glyphs.len());
    let mut subsets = BTreeMap::<Vec<u16>, u16>::new();
    let mut data = Vec::new();
    let mut bytes = 0usize;
    let mut metrics = VariationStoreBuilder::new(axis_count);
    let mut advances = Vec::with_capacity(glyphs.len());
    let mut left_bearings = Vec::with_capacity(glyphs.len());
    let mut right_bearings = Vec::with_capacity(glyphs.len());
    for glyph in glyphs {
        let mut seen = BTreeSet::new();
        let mut outline_variations = Vec::new();
        let mut advance = Vec::new();
        let mut left_bearing = Vec::new();
        let mut right_bearing = Vec::new();
        for variation in &glyph.variations {
            let region = regions.get(usize::from(variation.region)).ok_or("Unknown CFF2 variation region.")?;
            if !seen.insert(variation.region) {
                return Err("A glyph repeats the same CFF2 variation region.".into());
            }
            if !variation.outline_deltas.is_empty() {
                if variation.outline_deltas.len() != glyph.outline.len() {
                    return Err("CFF2 master outlines must have matching commands.".into());
                }
                outline_variations.push(variation);
            }
            if variation.advance_delta != 0 {
                advance.push((region.clone(), variation.advance_delta));
            }
            if include_side_bearings && variation.left_bearing_delta != 0 {
                left_bearing.push((region.clone(), variation.left_bearing_delta));
            }
            if include_side_bearings && variation.right_bearing_delta != 0 {
                right_bearing.push((region.clone(), variation.right_bearing_delta));
            }
        }
        outline_variations.sort_by_key(|variation| variation.region);
        if outline_variations.len() > MAX_REGIONS_PER_GLYPH {
            return Err("Too many CFF2 variation regions for one glyph.".into());
        }
        let index = if outline_variations.is_empty() {
            0
        } else {
            let keys: Vec<_> = outline_variations.iter().map(|variation| variation.region).collect();
            if let Some(&index) = subsets.get(&keys) {
                index
            } else {
                let index = u16::try_from(data.len()).map_err(|_| "Too many CFF2 variation subsets.")?;
                if index > i16::MAX as u16 {
                    return Err("Too many CFF2 variation subsets.".into());
                }
                data.push(Some(ItemVariationData::new(0, 0, keys.clone(), Vec::new())));
                subsets.insert(keys, index);
                index
            }
        };
        let program = charstring(&glyph.outline, &outline_variations, index)?;
        bytes = bytes.checked_add(program.len()).filter(|&total| total <= byte_limit).ok_or("CFF2 exceeds the font byte limit.")?;
        programs.push(program);
        advances.push(metrics.add_deltas(advance));
        if include_side_bearings {
            left_bearings.push(metrics.add_deltas(left_bearing));
            right_bearings.push(metrics.add_deltas(right_bearing));
        }
    }
    let store = if data.is_empty() {
        Vec::new()
    } else {
        let store = ItemVariationStore::new(VariationRegionList::new(axis_count, regions), data);
        let data = write_fonts::dump_table(&store).map_err(|error| error.to_string())?;
        let length = u16::try_from(data.len()).map_err(|_| "CFF2 variation store exceeds its size limit.")?;
        let mut bytes = length.to_be_bytes().to_vec();
        bytes.extend(data);
        bytes
    };
    let cff2 = cff2_table(programs, store, byte_limit)?;
    let (store, remap) = metrics.build();
    // The builder packs the two-byte column count into the low 15 bits.
    // Our deltas are i16, so the four-byte column flag cannot be valid here,
    // including when the builder merges region sets from different glyphs.
    if store.item_variation_data.iter().any(|data| data.as_ref().is_some_and(|data| data.word_delta_count & 0x8000 != 0)) {
        return Err("Too many two-byte HVAR variation columns.".into());
    }
    let mapping = |indexes: &[u32]| -> Result<DeltaSetIndexMap, String> {
        indexes
            .iter()
            .map(|&index| remap.get(index).map(u32::from).ok_or_else(|| "Missing HVAR metric delta".into()))
            .collect::<Result<DeltaSetIndexMap, String>>()
    };
    let (left_bearing_map, right_bearing_map) =
        if include_side_bearings { (Some(mapping(&left_bearings)?), Some(mapping(&right_bearings)?)) } else { (None, None) };
    let hvar = Hvar::new(store, Some(mapping(&advances)?), left_bearing_map, right_bearing_map);
    let hvar = write_fonts::dump_table(&hvar).map_err(|error| error.to_string())?;
    if cff2.len().checked_add(hvar.len()).is_none_or(|size| size > byte_limit) {
        return Err("CFF2 and HVAR exceed the font byte limit.".into());
    }
    Ok(Tables { cff2, hvar })
}

fn checked_regions(axis_count: u16, regions: &[Vec<AxisRegion>]) -> Result<Vec<VariationRegion>, String> {
    let mut seen = BTreeSet::new();
    regions
        .iter()
        .map(|axes| {
            if axes.len() != usize::from(axis_count) || !seen.insert(axes) || axes.iter().all(|axis| axis.peak == 0) {
                return Err("Invalid or duplicate CFF2 variation region.".into());
            }
            let axes = axes
                .iter()
                .map(|axis| {
                    let AxisRegion { start, peak, end } = *axis;
                    if !(-16384..=16384).contains(&start)
                        || !(-16384..=16384).contains(&end)
                        || start > peak
                        || peak > end
                        || (start < 0 && end > 0)
                        || (peak == 0 && (start != 0 || end != 0))
                    {
                        return Err("Invalid CFF2 variation axis coordinates.".into());
                    }
                    Ok(RegionAxisCoordinates::new(F2Dot14::from_bits(start), F2Dot14::from_bits(peak), F2Dot14::from_bits(end)))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(VariationRegion::new(axes))
        })
        .collect()
}

fn relative(points: &[i16], previous: &mut [i16; 2]) -> [i32; 6] {
    let mut result = [0; 6];
    for (index, point) in points.iter().enumerate() {
        let axis = index % 2;
        result[index] = i32::from(*point) - i32::from(previous[axis]);
        previous[axis] = *point;
    }
    result
}

fn charstring(outline: &[CubicCommand], variations: &[&GlyphVariation], index: u16) -> Result<Vec<u8>, String> {
    if !outline.is_empty() && !matches!(outline.first(), Some(CubicCommand::Move(_))) {
        return Err("A CFF2 contour must start with a move.".into());
    }
    let mut output = Vec::new();
    if index != 0 {
        integer(&mut output, i32::from(index))?;
        output.push(15);
    }
    let mut base_point = [0; 2];
    let mut delta_points = vec![[0; 2]; variations.len()];
    let mut offsets = Vec::with_capacity(variations.len());
    for (position, command) in outline.iter().enumerate() {
        let (points, operator) = command.operands();
        let base = relative(points, &mut base_point);
        offsets.clear();
        for (variation, previous) in variations.iter().zip(&mut delta_points) {
            let (delta, delta_operator) = variation.outline_deltas[position].operands();
            if delta_operator != operator {
                return Err("CFF2 master outlines must have matching commands.".into());
            }
            offsets.push(relative(delta, previous));
        }
        let mut start = 0;
        while start < points.len() {
            let count = ((MAX_STACK - start - 1) / (offsets.len() + 1)).min(points.len() - start);
            if count == 0 {
                return Err("Too many CFF2 blend operands.".into());
            }
            let end = start + count;
            for &value in &base[start..end] {
                integer(&mut output, value)?;
            }
            if offsets.iter().any(|delta| delta[start..end].iter().any(|&value| value != 0)) {
                for operand in start..end {
                    for delta in &offsets {
                        integer(&mut output, delta[operand])?;
                    }
                }
                integer(&mut output, count as i32)?;
                output.push(16);
            }
            start = end;
        }
        output.push(operator);
        if output.len() > MAX_CHARSTRING_BYTES {
            return Err("Simplify the glyph outline for CFF2 export.".into());
        }
    }
    Ok(output)
}

fn integer(output: &mut Vec<u8>, value: i32) -> Result<(), String> {
    match value {
        -107..=107 => output.push((value + 139) as u8),
        108..=1131 => {
            let value = value - 108;
            output.extend([(247 + value / 256) as u8, value as u8]);
        }
        -1131..=-108 => {
            let value = -value - 108;
            output.extend([(251 + value / 256) as u8, value as u8]);
        }
        _ => {
            let value = i16::try_from(value).map_err(|_| "CFF2 coordinate delta exceeds the CharString range.")?;
            output.push(28);
            output.extend(value.to_be_bytes());
        }
    }
    Ok(())
}

fn cff2_table(programs: Vec<Vec<u8>>, store: Vec<u8>, byte_limit: usize) -> Result<Vec<u8>, String> {
    use write_fonts::ps::cff::v2::Index;
    // Bound the total before asking the INDEX builder to calculate offsets.
    let program_bytes = programs.iter().try_fold(0usize, |size, program| size.checked_add(program.len())).ok_or("CFF2 size overflow.")?;
    let index_overhead = (programs.len() + 1).checked_mul(4).and_then(|size| size.checked_add(5)).ok_or("CFF2 size overflow.")?;
    if program_bytes.checked_add(index_overhead).is_none_or(|size| size > byte_limit || size > i32::MAX as usize) {
        return Err("CFF2 exceeds the font byte limit.".into());
    }
    let strings = write_fonts::dump_table(&Index::from_items(programs)).map_err(|error| error.to_string())?;
    // An empty Private DICT has the required size and offset operands both set to zero.
    let dictionaries = write_fonts::dump_table(&Index::from_items(vec![vec![139, 139, 18]])).map_err(|error| error.to_string())?;
    let top_length = if store.is_empty() { 13 } else { 19 };
    let strings_offset = 5 + top_length + 4;
    let dict_offset = strings_offset + strings.len();
    let store_offset = dict_offset + dictionaries.len();
    let total = store_offset
        .checked_add(store.len())
        .filter(|&size| size <= byte_limit && size <= i32::MAX as usize)
        .ok_or("CFF2 exceeds the font byte limit.")?;
    let mut output = Vec::with_capacity(total);
    output.extend([2, 0, 5]);
    output.extend((top_length as u16).to_be_bytes());
    // Fixed-length DICT integers make offsets independent of their encoded values.
    let mut offset = |value: usize, operator: &[u8]| {
        output.push(29);
        output.extend((value as i32).to_be_bytes());
        output.extend(operator);
    };
    offset(strings_offset, &[17]);
    offset(dict_offset, &[12, 36]);
    if !store.is_empty() {
        offset(store_offset, &[24]);
    }
    output.extend([0; 4]); // Empty Global Subr INDEX.
    output.extend(strings);
    output.extend(dictionaries);
    output.extend(store);
    Ok(output)
}
