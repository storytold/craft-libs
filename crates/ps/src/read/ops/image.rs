//! Sampled images: `image`, `colorimage`, `imagemask`.

use crate::read::gstate::{DevColor, M, Space};
use crate::read::interp::{Interp, PsErr, R, err, matrix_of};
use crate::read::obj::{Obj, PDict};
use crate::read::ops::gfx;
use crate::read::pdf::{Image, ImgSpace, Stencil};

/// The most samples one image may hold.
const MAX_SAMPLES: usize = 400_000_000;

/// Where samples come from: a string (reused), a file, or a procedure (called for more).
fn read_source(ip: &mut Interp, src: &Obj, need: usize) -> R<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    match src {
        Obj::Str(s, _) => {
            let b = s.bytes();
            if b.is_empty() {
                return Ok((vec![0; need], false));
            }
            while out.len() < need {
                out.extend_from_slice(&b);
            }
        }
        Obj::File(id) => {
            if let Some(raw) = ip.srcs.dct(*id) {
                return Ok((raw.to_vec(), true));
            }
            while out.len() < need {
                match ip.srcs.read(*id) {
                    Some(c) => out.push(c),
                    None => break,
                }
            }
            // A filter is read to its end, as printers do: its end marker is part of the data.
            if ip.srcs.is_filter(*id) {
                ip.srcs.drain(*id);
            }
        }
        p @ Obj::Array(_, true) => {
            let mut empty_runs = 0;
            while out.len() < need {
                ip.call(p.clone())?;
                let s = ip.pop_str()?;
                let b = s.bytes();
                if b.is_empty() {
                    empty_runs += 1;
                    if empty_runs > 1 || out.is_empty() {
                        break;
                    }
                    continue;
                }
                out.extend_from_slice(&b);
            }
        }
        _ => return err("typecheck"),
    }
    out.resize(need, 0);
    Ok((out, false))
}

struct Params {
    w: usize,
    h: usize,
    bpc: usize,
    matrix: M,
    sources: Vec<Obj>,
    decode: Option<Vec<f64>>,
    interpolate: bool,
}

fn dict_params(ip: &mut Interp, d: &PDict, comps: usize) -> R<Params> {
    let num = |k: &[u8]| d.get_name(k).and_then(|o| o.num());
    let w = num(b"Width").ok_or(PsErr::Ps("typecheck"))?.max(0.0) as usize;
    let h = num(b"Height").ok_or(PsErr::Ps("typecheck"))?.max(0.0) as usize;
    let bpc = num(b"BitsPerComponent").unwrap_or(8.0) as usize;
    let matrix = match d.get_name(b"ImageMatrix") {
        Some(Obj::Array(a, _)) => matrix_of(&a)?,
        _ => return err("typecheck"),
    };
    let multi = matches!(d.get_name(b"MultipleDataSources"), Some(Obj::Bool(true)));
    // The mask of a masked image has no source of its own when its samples are with the image's.
    let sources = match d.get_name(b"DataSource") {
        Some(Obj::Array(a, false)) if multi => a.items(),
        Some(o) => vec![o],
        None => Vec::new(),
    };
    if multi && sources.len() < comps {
        return err("rangecheck");
    }
    let decode = match d.get_name(b"Decode") {
        Some(Obj::Array(a, _)) => Some(a.items().iter().filter_map(Obj::num).collect()),
        _ => None,
    };
    let interpolate = matches!(d.get_name(b"Interpolate"), Some(Obj::Bool(true)));
    let _ = ip;
    Ok(Params { w, h, bpc, matrix, sources, decode, interpolate })
}

/// Read all samples, pixel-interleaved (`comps` per pixel), rows padded to bytes.
fn samples(ip: &mut Interp, p: &Params, comps: usize) -> R<(Vec<u8>, bool)> {
    let total = p.w.checked_mul(p.h).and_then(|n| n.checked_mul(comps)).ok_or(PsErr::Ps("limitcheck"))?;
    if total > MAX_SAMPLES || !matches!(p.bpc, 1 | 2 | 4 | 8 | 12 | 16) {
        return err("limitcheck");
    }
    ip.alloc(total)?;
    ip.charge_bytes(total)?;
    if p.sources.len() <= 1 {
        let row = (p.w * comps * p.bpc).div_ceil(8);
        let src = p.sources.first().cloned().ok_or(PsErr::Ps("typecheck"))?;
        return read_source(ip, &src, row * p.h);
    }
    // One source per component, read in turn (each call or string gives the next piece of its
    // component, as Photoshop's row-by-row procedures expect), then interleaved (8-bit only).
    if p.bpc != 8 {
        return err("limitcheck");
    }
    let plane = p.w * p.h;
    let mut planes: Vec<Vec<u8>> = vec![Vec::new(); comps];
    let sources: Vec<Obj> = p.sources.iter().take(comps).cloned().collect();
    let mut stalled = 0;
    while planes.iter().any(|pl| pl.len() < plane) && stalled < 2 {
        let mut progress = false;
        for (pl, src) in planes.iter_mut().zip(&sources) {
            if pl.len() >= plane {
                continue;
            }
            let piece = match src {
                p @ Obj::Array(_, true) => {
                    ip.call(p.clone())?;
                    ip.pop_str()?.bytes()
                }
                Obj::Str(s, _) => s.bytes(),
                Obj::File(id) => {
                    let row = p.w.max(1);
                    let mut v = Vec::with_capacity(row);
                    while v.len() < row {
                        match ip.srcs.read(*id) {
                            Some(c) => v.push(c),
                            None => break,
                        }
                    }
                    v
                }
                _ => return err("typecheck"),
            };
            progress |= !piece.is_empty();
            pl.extend_from_slice(&piece);
        }
        stalled = if progress { 0 } else { stalled + 1 };
    }
    for pl in &mut planes {
        pl.resize(plane, 0);
    }
    let mut out = Vec::with_capacity(total);
    for i in 0..plane {
        for pl in &planes {
            out.push(pl.get(i).copied().unwrap_or(0));
        }
    }
    Ok((out, false))
}

/// The unit square → page matrix for an image of w × h samples.
fn placement(ip: &Interp, p: &Params) -> R<M> {
    let inv = p.matrix.inv().ok_or(PsErr::Ps("undefinedresult"))?;
    let s = M([p.w as f64, 0.0, 0.0, -(p.h as f64), 0.0, p.h as f64]);
    Ok(s.then(&inv).then(&ip.gs.ctm))
}

/// 12- and 16-bit samples as 8-bit, for rows of `n` samples padded to bytes.
fn to_8bit(data: Vec<u8>, bpc: usize, n: usize) -> Vec<u8> {
    match bpc {
        16 => data.chunks(2).map(|c| c.first().copied().unwrap_or(0)).collect(),
        12 => data.chunks((n * 12).div_ceil(8).max(1)).flat_map(|line| (0..n).map(|i| (sample(line, i, 12) >> 4) as u8)).collect(),
        _ => data,
    }
}

fn paint(ip: &mut Interp, p: Params, space: Space) -> R {
    let (data, dct) = samples(ip, &p, space.comps())?;
    place(ip, p, space, data, dct, None)
}

/// Paint an image whose samples have been read, except where `mask` leaves the page as it is.
fn place(ip: &mut Interp, p: Params, space: Space, data: Vec<u8>, dct: bool, mask: Option<Stencil>) -> R {
    let comps = space.comps();
    if ip.limits.skip_images {
        ip.warnings.push("image".into());
        return Ok(());
    }
    let cm = placement(ip, &p)?;
    if ip.gs.nulldev {
        return Ok(());
    }
    let (data, bpc) = if !dct && matches!(p.bpc, 12 | 16) { (to_8bit(data, p.bpc, p.w * comps), 8) } else { (data, p.bpc) };
    let decode = p.decode.as_ref().map(|d| d.iter().map(|v| *v as f32).collect::<Vec<_>>());
    let img_space = match &space {
        Space::Gray => Some(ImgSpace::Gray),
        Space::Rgb => Some(ImgSpace::Rgb),
        Space::Cmyk => Some(ImgSpace::Cmyk),
        Space::Indexed { base, hival, lookup } if matches!(**base, Space::Gray | Space::Rgb | Space::Cmyk) => Some(ImgSpace::Indexed {
            base: Box::new(match **base {
                Space::Rgb => ImgSpace::Rgb,
                Space::Cmyk => ImgSpace::Cmyk,
                _ => ImgSpace::Gray,
            }),
            hival: u8::try_from(*hival).unwrap_or(255),
            lookup: lookup.clone(),
        }),
        _ => None,
    };
    if let Some(space) = img_space {
        let img = Image { w: p.w as u32, h: p.h as u32, bpc: bpc as u8, space: Some(space), decode, data, dct, interpolate: p.interpolate, mask };
        return ip.out.image(&ip.gs.clip, &cm, img, None, ip.gs.overprint).map_err(PsErr::Fatal);
    }
    // Other spaces (Separation, DeviceN, Indexed over them, Lab): convert each pixel, through a
    // table of the 256 values when there is one component.
    if dct || bpc != 8 {
        ip.warnings.push("image in an unsupported colour space skipped".into());
        return Ok(());
    }
    // Converting each pixel: work and the converted copy.
    ip.charge(data.len() as u64 / 4 + 1)?;
    ip.alloc(p.w.saturating_mul(p.h).saturating_mul(4))?;
    let mut rgb = Vec::with_capacity(p.w * p.h * 4);
    // The value that sample `s` of component `c` stands for.
    let dmax = match &space {
        Space::Indexed { hival, .. } => *hival as f64,
        _ => 1.0,
    };
    let value = |c: usize, s: u8| {
        let (lo, hi) = match p.decode.as_deref().and_then(|d| d.get(c * 2..c * 2 + 2)) {
            Some([lo, hi]) => (*lo, *hi),
            _ => (0.0, dmax),
        };
        lo + f64::from(s) / 255.0 * (hi - lo)
    };
    if comps == 1 {
        let mut table = Vec::with_capacity(256);
        for s in 0..=u8::MAX {
            table.push(gfx::to_device(ip, &space, &[value(0, s)], 0)?);
        }
        let cmyk = table.iter().any(|c| matches!(c, DevColor::Cmyk(..)));
        for s in &data {
            push_color(&mut rgb, table.get(usize::from(*s)).copied().unwrap_or(DevColor::Gray(0.0)), cmyk);
        }
        let space = if cmyk { ImgSpace::Cmyk } else { ImgSpace::Rgb };
        let img =
            Image { w: p.w as u32, h: p.h as u32, bpc: 8, space: Some(space), decode: None, data: rgb, dct: false, interpolate: p.interpolate, mask };
        return ip.out.image(&ip.gs.clip, &cm, img, None, ip.gs.overprint).map_err(PsErr::Fatal);
    }
    if p.w * p.h > 2_000_000 {
        ip.warnings.push("multi-component image in a special colour space too large to convert".into());
        return Ok(());
    }
    let mut cache: std::collections::HashMap<Vec<u8>, DevColor> = std::collections::HashMap::new();
    let mut colors = Vec::with_capacity(p.w * p.h);
    for px in data.chunks(comps) {
        let c = match cache.get(px) {
            Some(c) => *c,
            None => {
                let v: Vec<f64> = px.iter().enumerate().map(|(c, s)| value(c, *s)).collect();
                let c = gfx::to_device(ip, &space, &v, 0)?;
                if cache.len() < 65536 {
                    cache.insert(px.to_vec(), c);
                }
                c
            }
        };
        colors.push(c);
    }
    let cmyk = colors.iter().any(|c| matches!(c, DevColor::Cmyk(..)));
    for c in colors {
        push_color(&mut rgb, c, cmyk);
    }
    let space = if cmyk { ImgSpace::Cmyk } else { ImgSpace::Rgb };
    let img =
        Image { w: p.w as u32, h: p.h as u32, bpc: 8, space: Some(space), decode: None, data: rgb, dct: false, interpolate: p.interpolate, mask };
    ip.out.image(&ip.gs.clip, &cm, img, None, ip.gs.overprint).map_err(PsErr::Fatal)
}

fn push_color(out: &mut Vec<u8>, c: DevColor, cmyk: bool) {
    let b = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    match (c, cmyk) {
        (DevColor::Cmyk(c, m, y, k), true) => out.extend([b(c), b(m), b(y), b(k)]),
        (DevColor::Gray(g), true) => out.extend([0, 0, 0, b(1.0 - g)]),
        (DevColor::Rgb(r, g, bl), true) => out.extend([b(1.0 - r), b(1.0 - g), b(1.0 - bl), 0]),
        (DevColor::Gray(g), false) => out.extend([b(g); 3]),
        (DevColor::Rgb(r, g, bl), false) => out.extend([b(r), b(g), b(bl)]),
        (DevColor::Cmyk(c, m, y, k), false) => out.extend([b(1.0 - (c + k).min(1.0)), b(1.0 - (m + k).min(1.0)), b(1.0 - (y + k).min(1.0))]),
    }
}

/// Sample `i` of a row, for samples of up to 16 bits.
fn sample(row: &[u8], i: usize, bpc: usize) -> u32 {
    let byte = |k: usize| row.get(k).copied().map_or(0, u32::from);
    let bit = i * bpc;
    let word = byte(bit / 8) << 16 | byte(bit / 8 + 1) << 8 | byte(bit / 8 + 2);
    word >> (24 - bit % 8 - bpc) & ((1 << bpc) - 1)
}

/// The mask that leaves out the pixels of a w × h grid for which `out` is true.
fn stencil(ip: &mut Interp, w: usize, h: usize, mut out: impl FnMut(usize, usize) -> bool) -> R<Stencil> {
    let row = w.div_ceil(8);
    ip.alloc(row.saturating_mul(h))?;
    ip.charge_bytes(w.saturating_mul(h))?;
    let mut bits = vec![0u8; row * h];
    for (y, line) in bits.chunks_mut(row.max(1)).enumerate() {
        for (x, byte) in line.iter_mut().enumerate() {
            *byte = (0..8).fold(0, |b, k| b << 1 | u8::from(x * 8 + k < w && out(x * 8 + k, y)));
        }
    }
    Ok(Stencil { w: w as u32, h: h as u32, bits, interpolate: false })
}

/// The bytes of `h` rows of `n` samples each, and of one of the rows.
fn row_bytes(n: usize, bpc: usize, h: usize) -> R<(usize, usize)> {
    let row = n.checked_mul(bpc).ok_or(PsErr::Ps("limitcheck"))?.div_ceil(8);
    let total = row.checked_mul(h).filter(|t| *t <= MAX_SAMPLES).ok_or(PsErr::Ps("limitcheck"))?;
    Ok((total, row))
}

/// An ImageType 4 image: the pixels whose samples are all in the ranges of `MaskColor`, or are
/// the one colour it gives, are not painted.
fn color_key_image(ip: &mut Interp, d: &PDict, space: Space) -> R {
    let comps = space.comps();
    let p = dict_params(ip, d, comps)?;
    if p.w == 0 || p.h == 0 {
        return Ok(());
    }
    let key: Vec<f64> = match d.get_name(b"MaskColor") {
        Some(Obj::Array(a, _)) => a.items().iter().map(|o| o.num().ok_or(PsErr::Ps("typecheck"))).collect::<R<_>>()?,
        _ => return err("typecheck"),
    };
    let ranges: Vec<(f64, f64)> = if key.len() == comps {
        key.iter().map(|v| (*v, *v)).collect()
    } else if key.len() == comps * 2 {
        key.as_chunks::<2>().0.iter().map(|[lo, hi]| (*lo, *hi)).collect()
    } else {
        return err("rangecheck");
    };
    let (data, dct) = samples(ip, &p, comps)?;
    if ip.limits.skip_images {
        return place(ip, p, space, data, dct, None);
    }
    if dct {
        ip.warnings.push("the mask colour of a JPEG image is not used".into());
        return place(ip, p, space, data, dct, None);
    }
    let (_, row) = row_bytes(p.w * comps, p.bpc, p.h)?;
    let mask = stencil(ip, p.w, p.h, |x, y| {
        let line = data.get(y * row..).unwrap_or_default();
        ranges.iter().enumerate().all(|(c, (lo, hi))| (*lo..=*hi).contains(&f64::from(sample(line, x * comps + c, p.bpc))))
    })?;
    place(ip, p, space, data, dct, Some(mask))
}

/// An ImageType 3 image: `DataDict` is the image and `MaskDict` says which parts are painted.
/// `InterleaveType` tells how their samples come: 1, a mask sample before each pixel; 2, rows of
/// the mask before the rows they cover; 3, from sources of their own.
fn masked_image(ip: &mut Interp, d: &PDict, space: Space) -> R {
    let (Some(Obj::Dict(image)), Some(Obj::Dict(mask))) = (d.get_name(b"DataDict"), d.get_name(b"MaskDict")) else {
        return err("typecheck");
    };
    let comps = space.comps();
    let p = dict_params(ip, &image, comps)?;
    let m = dict_params(ip, &mask, 1)?;
    if [p.w, p.h, m.w, m.h].contains(&0) {
        return Ok(());
    }
    // The samples of the image, whether they are a JPEG, and the samples of the mask with their
    // size, depth and the least one that counts as 1.
    let half = 1 << (m.bpc.clamp(1, 16) - 1);
    let (data, dct, mask, (w, h, bpc, one)) = match d.get_name(b"InterleaveType").and_then(|o| o.num()) {
        Some(1.0) => {
            let (all, false) = samples(ip, &p, comps + 1)? else { return err("rangecheck") };
            let (image, mask) = split_pixels(ip, &all, &p, comps)?;
            (image, false, mask, (p.w, p.h, p.bpc, 1))
        }
        Some(2.0) => {
            let (image, mask) = split_rows(ip, &p, &m, comps)?;
            (image, false, mask, (m.w, m.h, m.bpc, half))
        }
        Some(3.0) => {
            let (mask, false) = samples(ip, &m, 1)? else { return err("rangecheck") };
            let (image, dct) = samples(ip, &p, comps)?;
            (image, dct, mask, (m.w, m.h, m.bpc, half))
        }
        _ => return err("rangecheck"),
    };
    if ip.limits.skip_images {
        return place(ip, p, space, data, dct, None);
    }
    // A sample that decodes to 1 is masked out.
    let flipped = m.decode.as_ref().and_then(|d| d.first()).is_some_and(|v| *v > 0.5);
    let (_, row) = row_bytes(w, bpc, h)?;
    let mask = stencil(ip, w, h, |x, y| (sample(mask.get(y * row..).unwrap_or_default(), x, bpc) >= one) != flipped)?;
    place(ip, p, space, data, dct, Some(Stencil { interpolate: m.interpolate, ..mask }))
}

/// The image and the mask of `data`, which has a mask sample before the samples of each pixel.
fn split_pixels(ip: &mut Interp, data: &[u8], p: &Params, comps: usize) -> R<(Vec<u8>, Vec<u8>)> {
    ip.alloc(data.len())?;
    let (_, row) = row_bytes(p.w * (comps + 1), p.bpc, p.h)?;
    let (_, image_row) = row_bytes(p.w * comps, p.bpc, p.h)?;
    let (_, mask_row) = row_bytes(p.w, p.bpc, p.h)?;
    let (mut image, mut mask) = (vec![0; image_row * p.h], vec![0; mask_row * p.h]);
    let put = |out: &mut [u8], i: usize, v: u32| {
        // Up to 16 bits, placed in the three bytes they can touch.
        let bit = i * p.bpc;
        let word = v << (24 - bit % 8 - p.bpc);
        for (k, shift) in [(0, 16), (1, 8), (2, 0)] {
            if let Some(b) = out.get_mut(bit / 8 + k) {
                *b |= (word >> shift) as u8;
            }
        }
    };
    let lines = data.chunks(row.max(1)).zip(image.chunks_mut(image_row.max(1))).zip(mask.chunks_mut(mask_row.max(1)));
    for ((line, image), mask) in lines {
        for i in 0..p.w * (comps + 1) {
            let v = sample(line, i, p.bpc);
            match (i / (comps + 1), i % (comps + 1)) {
                (x, 0) => put(mask, x, v),
                (x, c) => put(image, x * comps + c - 1, v),
            }
        }
    }
    Ok((image, mask))
}

/// Read an image and its mask from the one source of the image, in turns: the rows of the mask
/// for some rows of the image, then those. One of the heights is a multiple of the other.
fn split_rows(ip: &mut Interp, p: &Params, m: &Params, comps: usize) -> R<(Vec<u8>, Vec<u8>)> {
    let turns = p.h.min(m.h);
    if !p.h.is_multiple_of(turns) || !m.h.is_multiple_of(turns) || !matches!((p.bpc, m.bpc), (1 | 2 | 4 | 8 | 12 | 16, 1 | 2 | 4 | 8)) {
        return err("rangecheck");
    }
    let (image_total, _) = row_bytes(p.w.checked_mul(comps).ok_or(PsErr::Ps("limitcheck"))?, p.bpc, p.h)?;
    let (mask_total, _) = row_bytes(m.w, m.bpc, m.h)?;
    let need = image_total + mask_total;
    ip.alloc(need.saturating_mul(2))?;
    ip.charge_bytes(need)?;
    let source = p.sources.first().cloned().ok_or(PsErr::Ps("typecheck"))?;
    let (data, false) = read_source(ip, &source, need)? else { return err("rangecheck") };
    let (mut image, mut mask) = (Vec::with_capacity(image_total), Vec::with_capacity(mask_total));
    let first = mask_total / turns;
    for turn in data.chunks(((mask_total + image_total) / turns).max(1)) {
        let (a, b) = turn.split_at(first.min(turn.len()));
        mask.extend_from_slice(a);
        image.extend_from_slice(b);
    }
    Ok((image, mask))
}

pub fn image(ip: &mut Interp) -> R {
    if let Obj::Dict(d) = ip.top(0)?.clone() {
        ip.pop()?;
        let space = ip.gs.space.clone();
        let kind = d.get_name(b"ImageType").and_then(|o| o.num());
        if kind == Some(3.0) {
            return masked_image(ip, &d, space);
        }
        if kind == Some(4.0) {
            return color_key_image(ip, &d, space);
        }
        let p = dict_params(ip, &d, space.comps())?;
        return paint(ip, p, space);
    }
    let src = ip.pop()?;
    let matrix = ip.pop_matrix()?;
    let bpc = ip.pop_usize()?;
    let h = ip.pop_usize()?;
    let w = ip.pop_usize()?;
    paint(ip, Params { w, h, bpc, matrix, sources: vec![src], decode: None, interpolate: false }, Space::Gray)
}

pub fn colorimage(ip: &mut Interp) -> R {
    let ncomp = ip.pop_usize()?;
    let multi = ip.pop_bool()?;
    let space = match ncomp {
        1 => Space::Gray,
        3 => Space::Rgb,
        4 => Space::Cmyk,
        _ => return err("rangecheck"),
    };
    let mut sources = Vec::new();
    for _ in 0..if multi { ncomp } else { 1 } {
        sources.push(ip.pop()?);
    }
    sources.reverse();
    let matrix = ip.pop_matrix()?;
    let bpc = ip.pop_usize()?;
    let h = ip.pop_usize()?;
    let w = ip.pop_usize()?;
    paint(ip, Params { w, h, bpc, matrix, sources, decode: None, interpolate: false }, space)
}

pub fn imagemask(ip: &mut Interp) -> R {
    let (p, polarity) = if let Obj::Dict(d) = ip.top(0)?.clone() {
        ip.pop()?;
        let mut p = dict_params(ip, &d, 1)?;
        let inverted = p.decode.as_ref().and_then(|d| d.first()).is_some_and(|v| *v > 0.5);
        p.decode = None;
        (p, inverted)
    } else {
        let src = ip.pop()?;
        let matrix = ip.pop_matrix()?;
        let polarity = ip.pop_bool()?;
        let h = ip.pop_usize()?;
        let w = ip.pop_usize()?;
        (Params { w, h, bpc: 1, matrix, sources: vec![src], decode: None, interpolate: false }, polarity)
    };
    let p = Params { bpc: 1, ..p };
    let (data, _) = samples(ip, &p, 1)?;
    if ip.limits.skip_images {
        ip.warnings.push("image".into());
        return Ok(());
    }
    let cm = placement(ip, &p)?;
    if ip.gs.nulldev {
        return Ok(());
    }
    let paint = gfx::current_paint(ip)?;
    // PDF stencil masks paint 0 bits; polarity true paints the 1 bits.
    let decode = if polarity { Some(vec![1.0, 0.0]) } else { None };
    let img = Image { w: p.w as u32, h: p.h as u32, bpc: 1, space: None, decode, data, dct: false, interpolate: false, mask: None };
    ip.out.image(&ip.gs.clip, &cm, img, Some(&paint.ink), paint.overprint).map_err(PsErr::Fatal)
}
