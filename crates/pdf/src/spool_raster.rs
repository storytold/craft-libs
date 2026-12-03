//! Bounded opaque raster tiles for a PDF sheet sent through a legacy driver.
//!
//! The caller decides which sheets require flattening and supplies its print renderer. That
//! renderer keeps the caller's print font, optional content and annotation policy. Adapted from
//! PdfCraft's v3 spool preparation (storytold/pdfcraft#6955 and #8237).

use std::fmt::Write as _;

use crate::cos::{Object, serialize};

/// Default v3 transparency-flattening resolution.
pub const FLATTEN_DPI: f64 = 300.0;
/// Largest tile side, below the Windows PDF renderer's large-image downsampling threshold.
pub const FLATTEN_TILE: u32 = 2000;
/// The area limit for a sheet in device pixels. A 24 × 36 in sheet retains 300 dpi.
pub const MAX_FLATTENED_PIXELS: f64 = 80.0e6;
/// The maximum number of device pixels along a sheet's longer side.
pub const MAX_FLATTENED_SIDE: f64 = 16_000.0;
/// Whole-job allowance for encoded flattened pictures.
pub const MAX_FLATTENED_BYTES: usize = 512 << 20;

/// Geometry and colour policy for one sheet.
#[derive(Clone, Copy, Debug)]
pub struct Sheet {
    /// Width and height as displayed, after cropping and rotation, in points.
    pub size: [f64; 2],
    /// Matrix from display space with a bottom-left origin to PDF page user space.
    pub display_to_user: [f64; 6],
    /// Requested resolution before the per-sheet pixel limits are applied.
    pub dpi: f64,
    /// Store the opaque tiles as DeviceGray.
    pub grayscale: bool,
}

/// What the caller's renderer should return as premultiplied RGBA8.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileRequest {
    /// Pixels per point, including reductions for large sheets.
    pub scale: f32,
    /// Left edge in device pixels of the displayed sheet.
    pub x: u32,
    /// Top edge in device pixels of the displayed sheet.
    pub y: u32,
    /// Tile width in pixels.
    pub width: u32,
    /// Tile height in pixels.
    pub height: u32,
}

/// One encoded opaque image tile.
#[derive(Debug)]
pub struct Tile {
    /// The XObject resource name used by the replacement content stream.
    pub name: Vec<u8>,
    /// Tile width in pixels.
    pub width: u32,
    /// Tile height in pixels.
    pub height: u32,
    /// 8-bit components, one for DeviceGray or three for DeviceRGB, encoded with Flate.
    pub flate_samples: Vec<u8>,
}

/// The contents and resources that replace the page's original artwork.
#[derive(Debug)]
pub struct RasterizedSheet {
    /// Replacement page content drawing each tile where it appeared on the sheet.
    pub content: Vec<u8>,
    /// Opaque XObjects to bind in the replacement page resources.
    pub tiles: Vec<Tile>,
}

/// Why a sheet kept its original vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterFailure {
    /// The job requested cancellation before the sheet completed.
    Cancelled,
    /// The display dimensions or transform were unusable.
    Geometry,
    /// The renderer refused a tile or gave the wrong byte count.
    TileUnavailable,
    /// Encoding the entire sheet would exceed the available job allowance.
    Budget,
}

/// Pixels per point before the renderer's device rounding, capped for a sheet's dimensions.
pub fn flatten_scale(w: f64, h: f64, dpi: f64) -> f64 {
    let dpi = if dpi.is_finite() { dpi.clamp(72.0, 600.0) } else { FLATTEN_DPI };
    let (w, h) = (w.max(1.0), h.max(1.0));
    (dpi / 72.0).min((MAX_FLATTENED_PIXELS / (w * h)).sqrt()).min(MAX_FLATTENED_SIDE / w.max(h))
}

/// Draw a sheet as opaque, Flate-encoded image tiles. The callback keeps control of the PDF
/// renderer and must return the requested premultiplied RGBA8 rectangle. The allowance is
/// charged only once a complete sheet is ready, so a failed tile leaves the original intact.
pub fn rasterize<R: AsRef<[u8]>>(
    sheet: Sheet,
    remaining: &mut usize,
    mut cancelled: impl FnMut() -> bool,
    mut render: impl FnMut(TileRequest) -> Option<R>,
) -> Result<RasterizedSheet, RasterFailure> {
    let (scale, width, height) = sheet_geometry(sheet)?;
    let mut content = format!("q {} cm\n", matrix(sheet.display_to_user));
    let mut tiles = Vec::new();
    let mut used = 0usize;
    for y in (0..height).step_by(FLATTEN_TILE as usize) {
        for x in (0..width).step_by(FLATTEN_TILE as usize) {
            if cancelled() {
                return Err(RasterFailure::Cancelled);
            }
            let request = TileRequest { scale, x, y, width: FLATTEN_TILE.min(width - x), height: FLATTEN_TILE.min(height - y) };
            let rgba = render(request).ok_or(RasterFailure::TileUnavailable)?;
            let tile = encode_tile(request, sheet, tiles.len(), rgba.as_ref(), &mut content)?;
            used = used.saturating_add(tile.flate_samples.len());
            if used > *remaining {
                return Err(RasterFailure::Budget);
            }
            tiles.push(tile);
        }
    }
    if cancelled() {
        return Err(RasterFailure::Cancelled);
    }
    content.push_str("Q\n");
    *remaining -= used;
    Ok(RasterizedSheet { content: content.into_bytes(), tiles })
}

fn sheet_geometry(sheet: Sheet) -> Result<(f32, u32, u32), RasterFailure> {
    if sheet.size.iter().any(|side| !side.is_finite() || *side <= 0.0) || sheet.display_to_user.iter().any(|value| !value.is_finite()) {
        return Err(RasterFailure::Geometry);
    }
    let scale = flatten_scale(sheet.size[0], sheet.size[1], sheet.dpi) as f32;
    if !(scale.is_finite() && scale > 0.0) {
        return Err(RasterFailure::Geometry);
    }
    // Keep PdfCraft's rounding. Let the crop cover the final partial pixel while absorbing
    // floating-point noise up to 1/100 pixel from the device rectangle.
    let pixels = |pt: f64| (pt as f32 * scale - 0.01).ceil().max(1.0) as u32;
    let [width, height] = sheet.size.map(pixels);
    if width > MAX_FLATTENED_SIDE as u32 + 1 || height > MAX_FLATTENED_SIDE as u32 + 1 {
        return Err(RasterFailure::Geometry);
    }
    Ok((scale, width, height))
}

fn encode_tile(tile: TileRequest, sheet: Sheet, index: usize, rgba: &[u8], content: &mut String) -> Result<Tile, RasterFailure> {
    let pixels = (tile.width as usize) * (tile.height as usize);
    if rgba.len() != pixels * 4 {
        return Err(RasterFailure::TileUnavailable);
    }
    let channels = if sheet.grayscale { 1 } else { 3 };
    let mut samples = Vec::with_capacity(pixels * channels);
    for &[r, g, b, alpha] in rgba.as_chunks::<4>().0 {
        let gap = 255 - alpha;
        let rgb = [r, g, b].map(|sample| sample.saturating_add(gap));
        if sheet.grayscale {
            let [r, g, b] = rgb.map(u32::from);
            samples.push(((299 * r + 587 * g + 114 * b) / 1000) as u8);
        } else {
            samples.extend_from_slice(&rgb);
        }
    }
    let name = format!("PCFlat{index}");
    let scale = f64::from(tile.scale);
    let place = [
        f64::from(tile.width) / scale,
        0.0,
        0.0,
        f64::from(tile.height) / scale,
        f64::from(tile.x) / scale,
        sheet.size[1] - f64::from(tile.y + tile.height) / scale,
    ];
    let _ = writeln!(content, "q {} cm /{name} Do Q", matrix(place));
    Ok(Tile { name: name.into_bytes(), width: tile.width, height: tile.height, flate_samples: crate::filters::encode_flate(&samples) })
}

fn matrix(values: [f64; 6]) -> String {
    let mut bytes = Vec::new();
    for (i, value) in values.into_iter().enumerate() {
        if i > 0 {
            bytes.push(b' ');
        }
        serialize(&Object::Real(value), &mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{MAX_FLATTENED_BYTES, RasterFailure, Sheet, rasterize};
    use crate::cos::{Dict, Object, Stream};

    fn sheet() -> Sheet {
        Sheet { size: [2001.0, 1.0], display_to_user: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], dpi: 72.0, grayscale: true }
    }

    #[test]
    fn transparent_pixels_composite_over_white_and_tiles_keep_their_edges() -> Result<(), String> {
        let mut budget = MAX_FLATTENED_BYTES;
        let result = rasterize(
            sheet(),
            &mut budget,
            || false,
            |tile| {
                let px: [u8; 4] = if tile.x == 0 { [0, 0, 0, 0] } else { [255, 0, 0, 255] };
                Some(px.repeat(tile.width as usize * tile.height as usize))
            },
        )
        .map_err(|error| format!("{error:?}"))?;
        let [first, last] = result.tiles.as_slice() else { return Err("expected two tiles".into()) };
        assert_eq!(first.width + last.width, 2001);
        let decode = |tile: &super::Tile| {
            let mut dict = Dict::new();
            dict.set("Filter", Object::name("FlateDecode"));
            Stream::from_raw(dict, tile.flate_samples.clone()).decoded().map_err(|error| error.to_string())
        };
        assert!(decode(first)?.iter().all(|pixel| *pixel == 255));
        assert_eq!(decode(last)?, [76]);
        assert_eq!(budget, MAX_FLATTENED_BYTES - first.flate_samples.len() - last.flate_samples.len());
        Ok(())
    }

    #[test]
    fn a_cancelled_or_failed_sheet_never_consumes_the_budget() {
        let cancelled = Cell::new(false);
        let mut budget = MAX_FLATTENED_BYTES;
        let result = rasterize(
            sheet(),
            &mut budget,
            || cancelled.get(),
            |tile| {
                cancelled.set(true);
                Some(vec![255; 4 * (tile.width * tile.height) as usize])
            },
        );
        assert!(matches!(result, Err(RasterFailure::Cancelled)));
        assert_eq!(budget, MAX_FLATTENED_BYTES);
        let result = rasterize(sheet(), &mut budget, || false, |_| Some([0]));
        assert!(matches!(result, Err(RasterFailure::TileUnavailable)));
        assert_eq!(budget, MAX_FLATTENED_BYTES);
    }
}
