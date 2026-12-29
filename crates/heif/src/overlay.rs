//! The `iovl` derived image (ISO/IEC 23008-12, 6.6.2.2): pictures laid over one another on a
//! canvas, the first one lowest.
//!
//! The descriptor gives the canvas its size and the colour it has where no picture lies, and every
//! input picture (the item's `dimg` references, in order) the place of its top-left corner, which
//! may be outside the canvas. An input is what its own item describes: transformed, and with its
//! alpha plane, which blends it over what is below.
//!
//! Everything an input costs is counted before it is decoded, as for a grid's tiles: a descriptor
//! of a few bytes can name one picture many times.

use heic_rs::context::Context;
use heic_rs::meta::iref::RefKind;

use crate::{Error, GRID_BUDGET, Info, Options, PropertyReads, check_alloc, check_image, check_transforms, decode_item, err, item_visits, orient};

/// The item type.
const IOVL: &[u8; 4] = b"iovl";
/// Most input pictures of one overlay.
const MAX_LAYERS: usize = 64;
/// How much larger, in either direction, the coded pictures of an input may be than its declared
/// size: a coding block of a single picture, or a tile of a grid.
const CODED_STEP: u64 = 512;
const OPAQUE: u16 = u16::MAX;
/// The code point of ITU-T H.273 for primaries or a transfer that the file doesn't name.
const UNSPECIFIED: u16 = 2;

const NESTED: &str = "an overlay of images that are not HEVC pictures or grids of them";
const ALPHA: &str = "an overlay with an alpha image of its own";
const COLOURS: &str = "an overlay of images with different colour spaces";

/// The descriptor of an `iovl` item.
pub(crate) struct Overlay {
    id: u32,
    width: u32,
    height: u32,
    /// R, G, B, A of the canvas where no input lies.
    fill: [u16; 4],
    /// Bottom first.
    layers: Vec<Layer>,
}

struct Layer {
    item: u32,
    x: i32,
    y: i32,
}

/// What an input declares, transforms applied.
struct Shape {
    width: u32,
    height: u32,
    bit_depth: u8,
}

impl Overlay {
    /// The descriptor of `id`; `None` when it is not an overlay.
    pub fn read(ctx: &Context<'_>, id: u32) -> Result<Option<Overlay>, Error> {
        if ctx.meta.item(id).is_none_or(|i| &i.item_type != IOVL) {
            return Ok(None);
        }
        let inputs: Vec<u32> = ctx.meta.refs.iter().filter(|r| r.kind == RefKind::Dimg && r.from == id).flat_map(|r| r.to.iter().copied()).collect();
        if inputs.is_empty() {
            return Err(Error::Malformed("an overlay of no images".into()));
        }
        if inputs.len() > MAX_LAYERS {
            return Err(Error::Limit(format!("an overlay of {} images, over {MAX_LAYERS}", inputs.len())));
        }
        item_visits(ctx, id, 0, &mut 0)?;
        let data = ctx.item_data(id).map_err(err)?;
        let short = || Error::Malformed("the overlay's description is cut short".into());
        let (&[version, flags], rest) = data.split_first_chunk().ok_or_else(short)?;
        if version != 0 {
            return Err(Error::Unsupported("an overlay description of an unknown version"));
        }
        let (fill, rest) = rest.split_first_chunk::<8>().ok_or_else(short)?;
        let fill = [0, 2, 4, 6].map(|i| u16::from_be_bytes([fill[i], fill[i + 1]]));
        // Flag 1: the fields are 32 bits wide instead of 16. The offsets are signed, the sizes not.
        let wide = flags & 1 != 0;
        let mut fields = rest.chunks_exact(if wide { 4 } else { 2 }).map(|f| match *f {
            [a, b, c, d] => u32::from_be_bytes([a, b, c, d]),
            [a, b] => u32::from(u16::from_be_bytes([a, b])),
            _ => 0,
        });
        let mut field = || fields.next().ok_or_else(short);
        let signed = |v: u32| if wide { v as i32 } else { i32::from(v as u16 as i16) };
        let (width, height) = (field()?, field()?);
        let layers = inputs.into_iter().map(|item| Ok(Layer { item, x: signed(field()?), y: signed(field()?) })).collect::<Result<_, Error>>()?;
        Ok(Some(Overlay { id, width, height, fill, layers }))
    }

    /// What [`crate::probe`] says of the file, once every input is known to be readable.
    pub fn probe(&self, ctx: &Context<'_>, reads: &mut PropertyReads<'_, '_>) -> Result<Info, Error> {
        reads.item(self.id)?;
        reads.alpha_search(self.id)?;
        if ctx.alpha_item(self.id).map_err(err)?.is_some() {
            return Err(Error::Unsupported(ALPHA));
        }
        let p = ctx.props(self.id).map_err(err)?;
        check_transforms(&p)?;
        if ctx.coded_size(self.id, &p).map_err(err)? != (self.width, self.height) {
            return Err(Error::Malformed("the overlay's size is not the one its properties declare".into()));
        }
        let (width, height) = heic_rs::transform::transformed_size(self.width, self.height, &p.transforms).map_err(err)?;
        // All the inputs share the visits and the bytes of properties one image may take.
        let mut visits = 0_usize;
        item_visits(ctx, self.id, 0, &mut visits)?;
        let (mut bit_depth, mut opaque) = (8, self.fill[3] == OPAQUE);
        for l in &self.layers {
            let (shape, alpha) = check_image(ctx, l.item, reads, &mut visits, || shape(ctx, l.item))?;
            bit_depth = bit_depth.max(shape.bit_depth);
            opaque |= alpha.is_none() && self.covered_by(l, &shape);
        }
        Ok(Info { width, height, coded_width: self.width, coded_height: self.height, has_alpha: !opaque, bit_depth })
    }

    /// Whether the input hides the whole canvas.
    fn covered_by(&self, l: &Layer, s: &Shape) -> bool {
        let covers = |at: i32, len: u32, canvas: u32| at <= 0 && i64::from(at) + i64::from(len) >= i64::from(canvas);
        covers(l.x, s.width, self.width) && covers(l.y, s.height, self.height)
    }

    /// Decodes the inputs and lays them over one another. `info` is what [`Overlay::probe`] said.
    pub fn decode(&self, ctx: &Context<'_>, info: &Info, options: &Options) -> Result<crate::Decoded, Error> {
        let limit = options.max_pixels;
        heic_rs::image::check_pixels(self.width, self.height, limit).map_err(err)?;
        heic_rs::image::check_pixels(info.width, info.height, limit).map_err(err)?;
        check_alloc(self.width as usize, self.height as usize, info.has_alpha, options)?;
        // Each input is allowed the pixels its declared size may take as coded; together they
        // are held to a grid's budget (over a floor, so that a small limit admits small inputs).
        let mut budget = limit.saturating_mul(GRID_BUDGET).saturating_add(MAX_LAYERS as u64 * CODED_STEP * CODED_STEP);
        let mut allowed = Vec::with_capacity(self.layers.len());
        for l in &self.layers {
            let p = ctx.props(l.item).map_err(err)?;
            let (w, h) = ctx.coded_size(l.item, &p).map_err(err)?;
            let coded = |v: u32| u64::from(v).next_multiple_of(CODED_STEP);
            let most = coded(w).saturating_mul(coded(h)).min(limit);
            budget =
                budget.checked_sub(most).ok_or_else(|| Error::Limit(format!("the overlaid images hold too many pixels for a limit of {limit}")))?;
            allowed.push(most);
        }

        let ch = if info.has_alpha { 4 } else { 3 };
        let (w, h) = (self.width as usize, self.height as usize);
        let mut canvas = orient::Pixels { width: w, height: h, ch, data: self.fill[..ch].repeat(w * h) };
        let mut first: Option<crate::Decoded> = None;
        for (l, max_pixels) in self.layers.iter().zip(allowed) {
            // The input is laid down as its own transforms show it, whatever the caller wants of
            // the overlay's.
            let mut d = decode_item(ctx, l.item, &Options { max_pixels, apply_transforms: true, ..*options }, true)?;
            if let Some(f) = &first
                && (&f.icc, f.colour.primaries, f.colour.transfer) != (&d.icc, d.colour.primaries, d.colour.transfer)
            {
                return Err(Error::Unsupported(COLOURS));
            }
            lay(&mut canvas, &d, l.x, l.y);
            d.data = Vec::new();
            first.get_or_insert(d);
        }
        let Some(first) = first else { return Err(Error::Malformed("an overlay of no images".into())) };

        let p = ctx.props(self.id).map_err(err)?;
        // The inputs are in one colour space; the overlay's own properties name what they leave
        // unspecified.
        let mut colour = first.colour;
        if let Some(n) = p.nclx {
            for (ours, named) in [(&mut colour.primaries, n.primaries), (&mut colour.transfer, n.transfer)] {
                if *ours == UNSPECIFIED {
                    *ours = named;
                }
            }
        }
        if options.apply_transforms {
            canvas = orient::apply(canvas, &p.transforms)?;
        }
        let size = |v: usize| u32::try_from(v).map_err(|_| Error::Limit("image too large".into()));
        Ok(crate::Decoded {
            width: size(canvas.width)?,
            height: size(canvas.height)?,
            has_alpha: info.has_alpha,
            bit_depth: info.bit_depth,
            data: canvas.data,
            colour,
            icc: first.icc.or(p.icc.map(<[u8]>::to_vec)),
            exif: None,
            xmp: None,
        })
    }
}

/// What the input `id` declares. Refuses other derived images: an overlay in an overlay could
/// multiply the work at every level.
fn shape(ctx: &Context<'_>, id: u32) -> Result<Shape, Error> {
    if !ctx.meta.item(id).is_some_and(|i| i.is_hevc() || i.is_grid()) {
        return Err(Error::Unsupported(NESTED));
    }
    let p = ctx.props(id).map_err(err)?;
    check_transforms(&p)?;
    let (w, h) = ctx.coded_size(id, &p).map_err(err)?;
    let (width, height) = heic_rs::transform::transformed_size(w, h, &p.transforms).map_err(err)?;
    let mut depth = p.bit_depth();
    if depth.is_none()
        && let Some((_, tiles)) = ctx.grid(id).map_err(err)?
        && let Some(&tile) = tiles.first()
    {
        depth = ctx.props(tile).map_err(err)?.bit_depth();
    }
    Ok(Shape { width, height, bit_depth: depth.unwrap_or(8) })
}

/// Lays `top` over the canvas with its corner at `(x, y)`; what falls outside is dropped.
fn lay(canvas: &mut orient::Pixels, top: &crate::Decoded, x: i32, y: i32) {
    let (left, first_row) = (x.max(0) as usize, y.max(0) as usize);
    let (skip_x, skip_y) = (x.min(0).unsigned_abs() as usize, y.min(0).unsigned_abs() as usize);
    let (ch, top_ch) = (canvas.ch, if top.has_alpha { 4 } else { 3 });
    let top_width = top.width as usize;
    if left >= canvas.width || skip_x >= top_width {
        return;
    }
    let rows = canvas.data.chunks_exact_mut(canvas.width * ch).skip(first_row);
    for (row, src) in rows.zip(top.data.chunks_exact(top_width * top_ch).skip(skip_y)) {
        let below = row[left * ch..].chunks_exact_mut(ch);
        for (below, src) in below.zip(src[skip_x * top_ch..].chunks_exact(top_ch)) {
            over(below, src);
        }
    }
}

/// `below` = `src` over `below`, both with straight alpha; three channels are opaque.
fn over(below: &mut [u16], src: &[u16]) {
    const ONE: u64 = OPAQUE as u64;
    let a = src.get(3).copied().unwrap_or(OPAQUE);
    if a == 0 {
        return;
    }
    if a == OPAQUE {
        for (b, &s) in below.iter_mut().zip(src.iter().take(3).chain(&[OPAQUE])) {
            *b = s;
        }
        return;
    }
    // How much of the result each of the two is, in units of 1 / ONE².
    let top = u64::from(a) * ONE;
    let under = u64::from(below.get(3).copied().unwrap_or(OPAQUE)) * (ONE - u64::from(a));
    let sum = top + under;
    for (b, &s) in below.iter_mut().zip(&src[..3]) {
        *b = ((u64::from(s) * top + u64::from(*b) * under + sum / 2) / sum) as u16;
    }
    if let Some(b) = below.get_mut(3) {
        *b = ((sum + ONE / 2) / ONE) as u16;
    }
}
