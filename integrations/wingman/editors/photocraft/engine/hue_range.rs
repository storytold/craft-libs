use photocraft_algo::tone;
use photocraft_color::{ColorMode, PixelFormat, read_sample, write_sample};
use photocraft_geom::{Rect, TileCoord};
use photocraft_raster::Surface;

use super::{REMAP_HUE, bad};
use crate::{EngineError, Result};

fn remap_pixel(bytes: &mut [u8], format: PixelFormat, coverage: f32, from: [f32; 2], to: [f32; 2]) -> bool {
    if !coverage.is_finite() || coverage <= 0.0 {
        return false;
    }
    let rgb: [f32; 3] = std::array::from_fn(|i| read_sample(bytes, format.sample, i));
    let alpha = if format.alpha { read_sample(bytes, format.sample, 3) } else { 1.0 };
    if !alpha.is_finite() || alpha <= 0.0 || !rgb.iter().all(|c| (0.0..=1.0).contains(c)) {
        return false;
    }
    let mut pixel = [rgb[0], rgb[1], rgb[2], alpha];
    tone::remap_hues(std::slice::from_mut(&mut pixel), from, to);
    if pixel[..3] == rgb {
        return false;
    }
    for (i, original) in rgb.into_iter().enumerate() {
        let mapped = if coverage >= 1.0 { pixel[i] } else { original + (pixel[i] - original) * coverage };
        write_sample(bytes, format.sample, i, mapped);
    }
    true
}

/// Read only tiles that can change. Keep the native encoded samples, including hidden colours,
/// alpha, and out-of-range float pixels; a lasso is coverage, not its bounding rectangle.
pub(super) fn apply(surface: &mut Surface, selected: Option<(&Surface, Rect)>, canvas: Rect, from: [f32; 2], to: [f32; 2]) -> Result<()> {
    let format = surface.format();
    if format.mode != ColorMode::Rgb {
        return Err(bad(REMAP_HUE, "the target surface must contain RGB pixels"));
    }
    if from == to {
        return Ok(());
    }
    let mut default = surface.default_bytes().to_vec();
    let default_changes = remap_pixel(&mut default, format, 1.0, from, to);
    let bounds = selected.map_or_else(|| if default_changes { surface.tile_bounds().union(&canvas) } else { surface.tile_bounds() }, |(_, bounds)| bounds);
    let mut new_tiles = 0;
    let mut process = |surface: &mut Surface, tile: TileCoord| -> Result<()> {
        let rect = tile.rect().intersect(&bounds);
        if rect.is_empty() || (!default_changes && surface.tile(tile).is_none()) {
            return Ok(());
        }
        let allocation = |e: photocraft_raster::AllocationError| crate::allocation::error("Remap Hue Range", &e.to_string());
        let mut bytes = surface.try_to_interleaved(rect).map_err(allocation)?;
        let width = rect.width() as usize;
        let pixel_bytes = format.bytes_per_pixel();
        let mut coverage = crate::allocation::filled(width, 1.0, "Remap Hue Range")?;
        let mut changed = false;
        let outside_canvas = default_changes && selected.is_none() && !canvas.contains_rect(&rect);
        for (y, row) in bytes.chunks_exact_mut(width * pixel_bytes).enumerate() {
            let doc_y = rect.y0 + y as i32;
            if let Some((mask, _)) = selected {
                mask.sample_row_strided(doc_y, rect.x0, 1, 0, &mut coverage);
            }
            for (x, (p, &amount)) in row.chunks_exact_mut(pixel_bytes).zip(&coverage).enumerate() {
                if outside_canvas && !canvas.contains(rect.x0 + x as i32, doc_y) && p == surface.default_bytes() {
                    continue;
                }
                changed |= remap_pixel(p, format, amount, from, to);
            }
        }
        if changed {
            if surface.tile(tile).is_none() {
                new_tiles += 1;
                crate::pixels::check_adjustment_new_tiles(new_tiles, &format).map_err(EngineError::Other)?;
            }
            surface.try_write_interleaved(rect, &bytes).map_err(allocation)?;
        }
        Ok(())
    };
    if let Some((mask, _)) = selected.filter(|(mask, _)| mask.default_pixel()[0] == 0.0 && (default_changes || mask.tile_count() <= surface.tile_count())) {
        for (&tile, _) in mask.tiles() {
            process(surface, tile)?;
        }
    } else if !default_changes {
        let coords = || surface.tiles().map(|(c, _)| *c).filter(|c| !c.rect().intersect(&bounds).is_empty());
        let mut stored = crate::allocation::capacity(coords().count(), "Remap Hue Range tiles")?;
        stored.extend(coords());
        for tile in stored {
            process(surface, tile)?;
        }
    } else {
        // Implicit colour exists across the canvas. An off-canvas stored pixel must also be
        // remapped, but it must not materialize every empty tile between there and the canvas.
        let fill = selected.map_or(canvas, |(_, b)| b);
        let stored = surface.tiles().filter(|(c, _)| !c.rect().intersect(&fill).is_empty()).count();
        crate::pixels::check_adjustment_tile_budget(fill, stored, &format).map_err(EngineError::Other)?;
        let mut outside = crate::allocation::capacity(if selected.is_none() { surface.tile_count() - stored } else { 0 }, "Remap Hue Range tiles")?;
        if selected.is_none() {
            outside.extend(surface.tiles().map(|(c, _)| *c).filter(|c| c.rect().intersect(&fill).is_empty()));
        }
        for tile in fill.tiles().chain(outside) {
            process(surface, tile)?;
        }
    }
    Ok(())
}
