//! The ICC binary parser: header, tag table, curves, lookup tables and text.

use super::{Clut, CmsError, ColorSpace, Curve, Intent, Lut, LutKind, Pcs, Profile, ProfileClass, Stage, math};
use std::ops::Range;

// ---------------------------------------------------------------- reader

pub(crate) struct Reader<'a> {
    pub(crate) b: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn slice(&self, off: usize, len: usize) -> Result<&'a [u8], CmsError> {
        off.checked_add(len).and_then(|end| self.b.get(off..end)).ok_or(CmsError::Truncated)
    }
    fn u8(&self, off: usize) -> Result<u8, CmsError> {
        self.b.get(off).copied().ok_or(CmsError::Truncated)
    }
    pub(crate) fn u16(&self, off: usize) -> Result<u16, CmsError> {
        let s = self.slice(off, 2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
    pub(crate) fn u32(&self, off: usize) -> Result<u32, CmsError> {
        let s = self.slice(off, 4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn s15f16(&self, off: usize) -> Result<f64, CmsError> {
        Ok(self.u32(off)? as i32 as f64 / 65536.0)
    }
    fn xyz(&self, off: usize) -> Result<[f64; 3], CmsError> {
        let r = Reader { b: self.slice(off, 12)? };
        Ok([r.s15f16(0)?, r.s15f16(4)?, r.s15f16(8)?])
    }
}

/// `base + n * size` for a count or offset read from the file, or `Truncated` when it does not
/// fit a `usize`. Such fields reach `u32::MAX`, which overflows on 32-bit targets (wasm32):
/// a panic with overflow checks on, a wrapped offset that reads the wrong bytes without (#4976).
fn extent(base: usize, n: usize, size: usize) -> Result<usize, CmsError> {
    n.checked_mul(size).and_then(|len| base.checked_add(len)).ok_or(CmsError::Truncated)
}

fn sig(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

/// Upper bound on CLUT nodes × outputs we accept, to reject hostile files.
const MAX_CLUT_VALUES: usize = crate::clut::MAX_VALUES;

pub(super) fn parse_profile(bytes: &[u8]) -> Result<Profile, CmsError> {
    let r = Reader { b: bytes };
    if bytes.len() < 132 {
        return Err(CmsError::Truncated);
    }
    if r.slice(36, 4)? != b"acsp" {
        return Err(CmsError::BadSignature);
    }
    let declared = r.u32(0)? as usize;
    // Some writers pad or truncate; trust the smaller of the two.
    let end = if declared >= 132 && declared <= bytes.len() { declared } else { bytes.len() };
    let r = Reader { b: &bytes[..end] };
    let version = (r.u8(8)?, r.u8(9)?);
    let class = ProfileClass::from_sig(r.u32(12)?);
    let color_space = ColorSpace::from_sig(r.u32(16)?);
    let pcs_sig = r.u32(20)?;
    let pcs = match &pcs_sig.to_be_bytes() {
        b"Lab " => Pcs::Lab,
        _ => Pcs::Xyz,
    };
    let rendering_intent = Intent::from_u32(r.u32(64)? & 0xFFFF).unwrap_or(Intent::Perceptual);
    let count = r.u32(128)? as usize;
    if count > 1024 {
        return Err(CmsError::Invalid(format!("{count} tags")));
    }
    let mut tags: Vec<(u32, usize, usize)> = Vec::with_capacity(count);
    for i in 0..count {
        let o = 132 + i * 12;
        let (s, off, len) = (r.u32(o)?, r.u32(o + 4)? as usize, r.u32(o + 8)? as usize);
        tags.push((s, off, len));
    }
    let find = |s: &[u8; 4]| tags.iter().find(|t| t.0 == sig(s)).map(|t| (t.1, t.2));
    let tag_data = |s: &[u8; 4]| -> Result<Option<&[u8]>, CmsError> {
        match find(s) {
            Some((off, len)) => Ok(Some(r.slice(off, len)?)),
            None => Ok(None),
        }
    };

    let xyz_tag = |s: &[u8; 4]| -> Result<Option<[f64; 3]>, CmsError> {
        match tag_data(s)? {
            Some(d) if d.len() >= 20 && &d[..4] == b"XYZ " => Ok(Some(Reader { b: d }.xyz(8)?)),
            Some(_) => Err(CmsError::Invalid(format!("tag {} is not XYZType", String::from_utf8_lossy(s)))),
            None => Ok(None),
        }
    };
    let curve_tag = |s: &[u8; 4]| -> Result<Option<Curve>, CmsError> {
        match tag_data(s)? {
            Some(d) => Ok(Some(parse_curve(d)?.0)),
            None => Ok(None),
        }
    };

    let white_point = xyz_tag(b"wtpt")?.unwrap_or(math::D50);
    let black_point = xyz_tag(b"bkpt").ok().flatten();
    let chad = match tag_data(b"chad")? {
        Some(d) if d.len() >= 44 && &d[..4] == b"sf32" => {
            let rd = Reader { b: d };
            let mut m = [[0.0; 3]; 3];
            for (i, row) in m.iter_mut().enumerate() {
                for (j, v) in row.iter_mut().enumerate() {
                    *v = rd.s15f16(8 + (i * 3 + j) * 4)?;
                }
            }
            Some(m)
        }
        _ => None,
    };
    let matrix = match (xyz_tag(b"rXYZ")?, xyz_tag(b"gXYZ")?, xyz_tag(b"bXYZ")?) {
        (Some(rr), Some(g), Some(b)) => Some([[rr[0], g[0], b[0]], [rr[1], g[1], b[1]], [rr[2], g[2], b[2]]]),
        _ => None,
    };
    let trc = match (curve_tag(b"rTRC")?, curve_tag(b"gTRC")?, curve_tag(b"bTRC")?) {
        (Some(a), Some(b), Some(c)) => Some([a, b, c]),
        _ => None,
    };
    let gray_trc = curve_tag(b"kTRC")?.map(|k| [k]);
    let lut = |s: &[u8; 4], a2b: bool| -> Result<Option<Lut>, CmsError> {
        match tag_data(s)? {
            // An abstract profile's AToB table can start in XYZ too.
            Some(d) => parse_lut(d, a2b && color_space != ColorSpace::Xyz).map(Some),
            None => Ok(None),
        }
    };
    let a2b = [lut(b"A2B0", true)?, lut(b"A2B1", true)?, lut(b"A2B2", true)?];
    let b2a = [lut(b"B2A0", false)?, lut(b"B2A1", false)?, lut(b"B2A2", false)?];
    // Every intent falls back to the first table before the tone curves: with it in both
    // directions, the curves are never used. Nor are RGB ones without the matrix.
    let tables = a2b[0].is_some() && b2a[0].is_some();
    let trc = usable_curves(trc, color_space == ColorSpace::Rgb && matrix.is_some() && !tables)?;
    let gray_trc = usable_curves(gray_trc, color_space == ColorSpace::Gray && !tables)?.map(|[k]| k);
    // ICC.1 stores `gamt` as lut8, lut16 or lutBToA only, mapping the PCS to one channel. The
    // header is checked before the table is decoded.
    let gamut = match tag_data(b"gamt") {
        Ok(Some(d)) if !d.starts_with(b"mAB ") && d.get(8..10) == Some(&[3, 1]) => parse_lut(d, false).ok(),
        _ => None,
    };
    let description = tag_data(b"desc")?.map(parse_text).unwrap_or_default();
    let copyright = tag_data(b"cprt")?.map(parse_text).unwrap_or_default();

    let p = Profile {
        version,
        class,
        color_space,
        pcs,
        rendering_intent,
        description,
        copyright,
        white_point,
        black_point,
        chad,
        matrix,
        trc,
        gray_trc,
        a2b,
        b2a,
        gamut,
        bytes: None,
        hash: Default::default(),
    };
    // Validate channel counts of LUTs against the header. A DeviceLink connects two device
    // spaces: its header PCS field holds the output colour space (ICC.1:2010 §7.2.7), so a
    // CMYK→CMYK link has a 4→4 AToB0.
    let dev = p.color_space.channels();
    let conn = if p.class == ProfileClass::DeviceLink { ColorSpace::from_sig(pcs_sig).channels() } else { 3 };
    for l in p.a2b.iter().flatten() {
        if dev != 0 && l.inputs != dev || conn != 0 && l.outputs != conn {
            return Err(CmsError::Invalid(format!("AToB tag has {}→{} channels for a {:?} profile", l.inputs, l.outputs, p.color_space)));
        }
    }
    for l in p.b2a.iter().flatten() {
        if conn != 0 && l.inputs != conn || dev != 0 && l.outputs != dev {
            return Err(CmsError::Invalid(format!("BToA tag has {}→{} channels for a {:?} profile", l.inputs, l.outputs, p.color_space)));
        }
    }
    Ok(p)
}

/// Sampled-curve entries one profile may decode in all (64 MB of `f32`). Tags and curve groups can
/// point at the same encoded bytes, and each reference decodes its own table.
const MAX_CURVE_SAMPLES: usize = 16 << 20;

/// CLUT values one profile may decode in all (128 MB of `f32`): the twelve LUT tags can alias
/// one table, and each reference decodes its own copy.
const MAX_PROFILE_CLUT_VALUES: usize = 32 << 20;

thread_local! {
    /// What is left of [`MAX_CURVE_SAMPLES`] for the profile being parsed on this thread.
    static CURVE_SAMPLES_LEFT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_CURVE_SAMPLES) };
    /// What is left of [`MAX_PROFILE_CLUT_VALUES`] for the profile being parsed on this thread.
    static CLUT_VALUES_LEFT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_PROFILE_CLUT_VALUES) };
}

/// Gives the profile about to be parsed on this thread the full decode budgets.
pub(super) fn reset_budgets() {
    CURVE_SAMPLES_LEFT.with(|left| left.set(MAX_CURVE_SAMPLES));
    CLUT_VALUES_LEFT.with(|left| left.set(MAX_PROFILE_CLUT_VALUES));
}

/// Charges `n` decoded curve samples to the profile being parsed.
fn charge_curve_samples(n: usize) -> Result<(), CmsError> {
    CURVE_SAMPLES_LEFT.with(|left| {
        let rest = left.get().checked_sub(n).ok_or_else(|| CmsError::Invalid("the profile's curves hold too many samples".into()))?;
        left.set(rest);
        Ok(())
    })
}

/// Charges `n` decoded CLUT values to the profile being parsed.
fn charge_clut_values(n: usize) -> Result<(), CmsError> {
    CLUT_VALUES_LEFT.with(|left| {
        let rest = left.get().checked_sub(n).ok_or_else(|| CmsError::Invalid("the profile's lookup tables hold too many values".into()))?;
        left.set(rest);
        Ok(())
    })
}

/// Parses a `curv` or `para` element; returns the curve and the element's byte length
/// (unpadded).
fn parse_curve(d: &[u8]) -> Result<(Curve, usize), CmsError> {
    let r = Reader { b: d };
    match r.slice(0, 4)? {
        b"curv" => {
            let n = r.u32(8)? as usize;
            // Bounded before it is used: `n * 2` is computed next, and a count straight from the
            // file overflows a 32-bit `usize` (wasm32) with overflow checks on, panicking before
            // this guard could reject it.
            if n > 1 << 20 {
                return Err(CmsError::Invalid("curve too long".into()));
            }
            let len = 12 + n * 2;
            match n {
                0 => Ok((Curve::Identity, len)),
                1 => Ok((Curve::Gamma(r.u16(12)? as f64 / 256.0), len)),
                _ => {
                    let s = r.slice(12, n * 2)?;
                    charge_curve_samples(n)?;
                    let t = s.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]]) as f32 / 65535.0).collect();
                    Ok((Curve::Table(t), len))
                }
            }
        }
        b"para" => {
            let kind = r.u16(8)?;
            if kind > 4 {
                return Err(CmsError::Unsupported(format!("parametric curve type {kind}")));
            }
            let n = Curve::param_count(kind);
            let mut p = [0.0f64; 7];
            for (i, v) in p.iter_mut().enumerate().take(n) {
                *v = r.s15f16(12 + i * 4)?;
            }
            let len = 12 + n * 4;
            let c = if kind == 0 { Curve::Gamma(p[0]) } else { Curve::Parametric { kind, p } };
            Ok((c, len))
        }
        other => Err(CmsError::Unsupported(format!("curve type {:?}", String::from_utf8_lossy(other)))),
    }
}

/// Holds a curve read from a file to the rule of [`Curve::gamma`], that its gamma is positive.
/// Every parametric type has one: at 0 or less, black can have no value.
fn check_gamma(curve: &Curve) -> Result<(), CmsError> {
    match curve {
        Curve::Gamma(g) | Curve::Parametric { p: [g, ..], .. } if *g <= 0.0 => Err(CmsError::Invalid(format!("curve with gamma {g}"))),
        _ => Ok(()),
    }
}

/// The tone curves of a profile. Ones [`check_gamma`] refuses are left out when they aren't
/// `used`, so that they don't stop a profile that converts through its tables.
fn usable_curves<const N: usize>(curves: Option<[Curve; N]>, used: bool) -> Result<Option<[Curve; N]>, CmsError> {
    match curves.iter().flatten().try_for_each(check_gamma) {
        Err(refused) if used => Err(refused),
        Err(_) => Ok(None),
        Ok(()) => Ok(curves),
    }
}

/// Where `n` curves from `off` on end, by their headers alone: they aren't decoded, so neither a
/// damaged one nor the decode budgets shorten the answer. One of no known type counts as a byte.
fn curves_end(d: &[u8], off: usize, n: usize) -> usize {
    let (mut o, mut end) = (off, off);
    for _ in 0..n {
        let r = Reader { b: d.get(o..).unwrap_or_default() };
        let len = match r.slice(0, 4) {
            Ok(b"curv") => r.u32(8).ok().map(|n| (n as usize).saturating_mul(2).saturating_add(12)),
            Ok(b"para") => r.u16(8).ok().map(|kind| 12 + Curve::param_count(kind) * 4),
            _ => None,
        };
        end = o.saturating_add(len.unwrap_or(1));
        match len {
            // As `parse_curves_at` steps, also from an offset that isn't a multiple of 4.
            Some(len) => o = o.saturating_add(len.saturating_add(3) & !3),
            None => break,
        }
    }
    end
}

/// `n` curves from `off` on, and where the last ends.
fn parse_curves_at(d: &[u8], off: usize, n: usize) -> Result<(Vec<Curve>, usize), CmsError> {
    let mut out = Vec::with_capacity(n);
    let (mut o, mut end) = (off, off);
    for _ in 0..n {
        let sub = d.get(o..).ok_or(CmsError::Truncated)?;
        let (c, len) = parse_curve(sub)?;
        check_gamma(&c)?;
        out.push(c);
        end = o + len;
        o += (len + 3) & !3;
    }
    Ok((out, end))
}

/// Parses a LUT element. `from_device` says that its input is device values, not XYZ or Lab: a
/// lut8 or lut16 matrix has no meaning there and is left out.
pub(crate) fn parse_lut(d: &[u8], from_device: bool) -> Result<Lut, CmsError> {
    let r = Reader { b: d };
    let ty = r.slice(0, 4)?;
    match ty {
        b"mft1" | b"mft2" => {
            let wide = ty == b"mft2";
            let (i, o, g) = (r.u8(8)? as usize, r.u8(9)? as usize, r.u8(10)? as usize);
            if !(1..=15).contains(&i) || !(1..=15).contains(&o) || g < 2 {
                return Err(CmsError::Invalid("bad lut dimensions".into()));
            }
            let mut m = [[0.0; 3]; 3];
            for (a, row) in m.iter_mut().enumerate() {
                for (b, v) in row.iter_mut().enumerate() {
                    *v = r.s15f16(12 + (a * 3 + b) * 4)?;
                }
            }
            let (n_in, n_out, mut off) = if wide { (r.u16(48)? as usize, r.u16(50)? as usize, 52) } else { (256, 256, 48) };
            if wide && (!(2..=4096).contains(&n_in) || !(2..=4096).contains(&n_out)) {
                return Err(CmsError::Invalid("bad lut16 table size".into()));
            }
            let bps = if wide { 2 } else { 1 };
            let read_tables = |off: &mut usize, count: usize, len: usize| -> Result<Vec<Curve>, CmsError> {
                let mut v = Vec::with_capacity(count);
                for _ in 0..count {
                    let s = r.slice(*off, len * bps)?;
                    let t: Vec<f32> = if wide {
                        s.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]]) as f32 / 65535.0).collect()
                    } else {
                        s.iter().map(|b| *b as f32 / 255.0).collect()
                    };
                    *off += len * bps;
                    v.push(Curve::Table(t));
                }
                Ok(v)
            };
            let in_curves = read_tables(&mut off, i, n_in)?;
            let nodes = (g as u64).checked_pow(i as u32).unwrap_or(u64::MAX);
            if nodes as u128 * o as u128 > MAX_CLUT_VALUES as u128 {
                return Err(CmsError::Invalid("CLUT too large".into()));
            }
            let total = nodes as usize * o;
            charge_clut_values(total)?;
            let s = r.slice(off, total * bps)?;
            let data: Vec<f32> = if wide {
                s.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]]) as f32 / 65535.0).collect()
            } else {
                s.iter().map(|b| *b as f32 / 255.0).collect()
            };
            off += total * bps;
            let out_curves = read_tables(&mut off, o, n_out)?;
            let mut stages = Vec::new();
            // The matrix only applies when the input is XYZ (BToA with an XYZ PCS, AToB from XYZ).
            let ident = m.iter().enumerate().all(|(a, row)| row.iter().enumerate().all(|(b, v)| (v - if a == b { 1.0 } else { 0.0 }).abs() < 1e-6));
            if !from_device && i == 3 && !ident {
                // Only meaningful for an XYZ PCS; the caller decides (we cannot know the PCS here),
                // so keep it: for Lab PCS writers are required to store the identity.
                stages.push(Stage::matrix3(&m));
            }
            stages.push(Stage::Curves(in_curves));
            stages.push(Stage::Clut(Clut::new(vec![g; i], o, data)?));
            stages.push(Stage::Curves(out_curves));
            Ok(Lut { kind: if wide { LutKind::Lut16 } else { LutKind::Lut8 }, inputs: i, outputs: o, stages })
        }
        b"mAB " | b"mBA " => {
            let (i, o) = (r.u8(8)? as usize, r.u8(9)? as usize);
            if !(1..=15).contains(&i) || !(1..=15).contains(&o) {
                return Err(CmsError::Invalid("bad lutAB dimensions".into()));
            }
            let (ob, om, omc, oc, oa) = (r.u32(12)? as usize, r.u32(16)? as usize, r.u32(20)? as usize, r.u32(24)? as usize, r.u32(28)? as usize);
            // The matrix and its M curves sit on the side of the B curves, and it takes three channels.
            let side = if ty == b"mAB " { o } else { i };
            if om != 0 && side != 3 {
                return Err(CmsError::Invalid(format!("lutAB matrix on {side} channels")));
            }
            // Where the header with these offsets and the curves lie, and the CLUT with its header.
            let mut parts: Vec<Range<usize>> = Vec::with_capacity(4);
            parts.push(0..32);
            let mut table = None;
            let mut curves = |off: usize, n: usize| {
                let (curves, end) = parse_curves_at(d, off, n)?;
                parts.push(off..end);
                Ok::<_, CmsError>(Stage::Curves(curves))
            };
            let mut clut = |off: usize| {
                let (stage, end) = lut_ab_clut(&r, off, i, o)?;
                table = Some(off..end);
                Ok::<_, CmsError>(stage)
            };
            let mut stages = Vec::new();
            if ty == b"mAB " {
                // A curves → CLUT → M curves → matrix → B curves.
                if oc != 0 {
                    if oa == 0 {
                        return Err(CmsError::Invalid("lutAtoB with CLUT but no A curves".into()));
                    }
                    stages.push(curves(oa, i)?);
                    stages.push(clut(oc)?);
                } else if i != o {
                    return Err(CmsError::Invalid("lutAtoB without CLUT changes channel count".into()));
                }
                if om != 0 {
                    stages.push(curves(omc, o)?);
                    stages.push(lut_ab_matrix(&r, om)?);
                }
                if ob == 0 {
                    return Err(CmsError::Invalid("lutAtoB without B curves".into()));
                }
                stages.push(curves(ob, o)?);
            } else {
                // B curves → matrix → M curves → CLUT → A curves.
                if ob == 0 {
                    return Err(CmsError::Invalid("lutBtoA without B curves".into()));
                }
                stages.push(curves(ob, i)?);
                if om != 0 {
                    stages.push(lut_ab_matrix(&r, om)?);
                    stages.push(curves(omc, i)?);
                }
                if oc != 0 {
                    if oa == 0 {
                        return Err(CmsError::Invalid("lutBtoA with CLUT but no A curves".into()));
                    }
                    stages.push(clut(oc)?);
                    stages.push(curves(oa, o)?);
                } else if i != o {
                    return Err(CmsError::Invalid("lutBtoA without CLUT changes channel count".into()));
                }
            }
            // Without a matrix the M curves aren't used, nor the A curves without a CLUT (when there
            // are as many as B curves), but their bytes are still theirs.
            for (off, used) in [(omc, om != 0), (oa, oc != 0)] {
                if off != 0 && !used {
                    parts.push(off..curves_end(d, off, side));
                }
            }
            let matrix = (om != 0).then(|| om..om + 48);
            // Curves may share bytes. Bytes of the table or the matrix that are also another part's
            // aren't its own values.
            let overlap = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
            if [&table, &matrix].into_iter().flatten().any(|own| parts.iter().any(|part| overlap(own, part)))
                || table.zip(matrix).is_some_and(|(table, matrix)| overlap(&table, &matrix))
            {
                return Err(CmsError::Invalid("a lutAB CLUT or matrix overlaps another part".into()));
            }
            Ok(Lut { kind: LutKind::Ab, inputs: i, outputs: o, stages })
        }
        other => Err(CmsError::Unsupported(format!("LUT type {:?}", String::from_utf8_lossy(other)))),
    }
}

/// The 3×3 matrix and offset of a `mAB `/`mBA ` element at `off`, an offset stored in the file.
fn lut_ab_matrix(r: &Reader, off: usize) -> Result<Stage, CmsError> {
    // One bounds-checked slice, then offsets inside it: `off + 44` need not fit a `usize`.
    let e = Reader { b: r.slice(off, 48)? };
    let mut m = vec![0.0; 9];
    for (k, v) in m.iter_mut().enumerate() {
        *v = e.s15f16(k * 4)?;
    }
    let offset = vec![e.s15f16(36)?, e.s15f16(40)?, e.s15f16(44)?];
    Ok(Stage::Matrix { rows: 3, cols: 3, m, offset })
}

/// The CLUT of a `mAB `/`mBA ` element at `off`, an offset stored in the file, and where its
/// samples end.
fn lut_ab_clut(r: &Reader, off: usize, cin: usize, cout: usize) -> Result<(Stage, usize), CmsError> {
    // Grid points (16 bytes), precision and padding; the samples follow.
    let head = Reader { b: r.slice(off, 20)? };
    let mut grid = Vec::with_capacity(cin);
    for k in 0..cin {
        let g = head.u8(k)? as usize;
        // One point would leave the channel without effect.
        if g < 2 {
            return Err(CmsError::Invalid(format!("CLUT with {g} grid points in dimension {k}")));
        }
        grid.push(g);
    }
    let prec = head.u8(16)? as usize;
    let nodes: u128 = grid.iter().map(|g| *g as u128).product();
    if nodes * cout as u128 > MAX_CLUT_VALUES as u128 {
        return Err(CmsError::Invalid("CLUT too large".into()));
    }
    let total = nodes as usize * cout;
    charge_clut_values(total)?;
    let samples = extent(off, 20, 1)?;
    let end = extent(samples, total, prec)?;
    let data: Vec<f32> = match prec {
        1 => r.slice(samples, total)?.iter().map(|b| *b as f32 / 255.0).collect(),
        2 => r.slice(samples, total * 2)?.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]]) as f32 / 65535.0).collect(),
        _ => return Err(CmsError::Invalid(format!("CLUT precision {prec}"))),
    };
    Ok((Stage::Clut(Clut::new(grid, cout, data)?), end))
}

/// Text from `desc` (textDescriptionType), `mluc` (English or first record) or `text`.
fn parse_text(d: &[u8]) -> String {
    let r = Reader { b: d };
    let Ok(ty) = r.slice(0, 4) else { return String::new() };
    let ascii = |s: &[u8]| String::from_utf8_lossy(s.split(|b| *b == 0).next().unwrap_or(&[])).trim().to_string();
    match ty {
        b"desc" => {
            let n = r.u32(8).unwrap_or(0) as usize;
            r.slice(12, n).map(ascii).unwrap_or_default()
        }
        b"text" => ascii(d.get(8..).unwrap_or(&[])),
        b"mluc" => {
            let (Ok(n), Ok(size)) = (r.u32(8), r.u32(12)) else { return String::new() };
            let mut best: Option<(usize, usize)> = None;
            for k in 0..(n as usize).min(256) {
                // Checked: the record size comes from the file, and `16 + k * size` overflows a
                // 32-bit `usize` at k = 1 for a size near u32::MAX (wrapping would read another
                // record's bytes as the language, length and offset).
                let Some(o) = k.checked_mul(size as usize).and_then(|k| 16usize.checked_add(k)) else { break };
                // Complete record read: `slice` does its own checked math, and the fields come
                // from local offsets inside the 12-byte record, so no `o + 4` / `o + 8` is ever
                // computed on a file-derived offset. Reading the fields eagerly at `o`, `o + 4`,
                // `o + 8` evaluates every addition first: with `o` fitting but `o + 8` overflowing
                // a 32-bit `usize` (wasm32, overflow checks on), the addition panics before the
                // failed read could break the loop.
                let Ok(rec) = r.slice(o, 12) else { break };
                let rr = Reader { b: rec };
                let (Ok(lang), Ok(len), Ok(off)) = (rr.u16(0), rr.u32(4), rr.u32(8)) else { break };
                if best.is_none() || lang == u16::from_be_bytes(*b"en") {
                    best = Some((off as usize, len as usize));
                    if lang == u16::from_be_bytes(*b"en") {
                        break;
                    }
                }
            }
            let Some((off, len)) = best else { return String::new() };
            let Ok(s) = r.slice(off, len) else { return String::new() };
            let units: Vec<u16> = s.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units).trim_end_matches('\0').trim().to_string()
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be(v: u32) -> [u8; 4] {
        v.to_be_bytes()
    }

    /// #4976: offsets and counts stored in a profile reach `u32::MAX`, which is `usize::MAX` on
    /// 32-bit targets. The arithmetic on them must report a truncated profile, not overflow.
    #[test]
    fn offsets_at_the_top_of_the_address_space_are_truncated_not_overflowed() {
        let bytes = [0u8; 64];
        let r = Reader { b: &bytes };
        for off in [usize::MAX, usize::MAX - 3, usize::MAX - 11, usize::MAX - 19, usize::MAX - 47] {
            assert_eq!(r.xyz(off), Err(CmsError::Truncated), "xyz at {off}");
            assert!(matches!(lut_ab_matrix(&r, off), Err(CmsError::Truncated)), "matrix at {off}");
            assert!(matches!(lut_ab_clut(&r, off, 3, 3), Err(CmsError::Truncated)), "clut at {off}");
        }
        assert_eq!(extent(16, usize::MAX, 12), Err(CmsError::Truncated));
        assert_eq!(extent(usize::MAX, 1, 1), Err(CmsError::Truncated));
        assert_eq!(extent(16, 3, 12), Ok(52));
    }

    #[test]
    fn a_curve_count_is_checked_before_its_length_is_computed() {
        let mut d = b"curv\0\0\0\0".to_vec();
        d.extend(be(u32::MAX));
        assert_eq!(parse_curve(&d).map(|c| c.1), Err(CmsError::Invalid("curve too long".into())));
        // Controls: the identity and a two-point table still parse with their lengths.
        let mut d = b"curv\0\0\0\0".to_vec();
        d.extend(be(0));
        assert_eq!(parse_curve(&d).map(|c| c.1), Ok(12));
        let mut d = b"curv\0\0\0\0".to_vec();
        d.extend(be(2));
        d.extend([0, 0, 0xFF, 0xFF]);
        assert_eq!(parse_curve(&d).map(|c| c.1), Ok(16));
    }

    #[test]
    fn lut_ab_elements_at_hostile_offsets_are_rejected() {
        // A 3→3 lutAtoB with identity B curves at byte 32; then its B-curve, matrix and CLUT
        // offsets in turn point at the end of a 32-bit file.
        let lut = |b: u32, matrix: u32, m: u32, clut: u32, a: u32| {
            let mut d = b"mAB \0\0\0\0".to_vec();
            d.extend([3, 3, 0, 0]);
            for v in [b, matrix, m, clut, a] {
                d.extend(be(v));
            }
            for _ in 0..3 {
                d.extend(b"curv\0\0\0\0");
                d.extend(be(0));
            }
            d
        };
        assert!(parse_lut(&lut(32, 0, 0, 0, 0), true).is_ok(), "the control parses");
        let top = u32::MAX - 8;
        assert!(parse_lut(&lut(top, 0, 0, 0, 0), true).is_err(), "B curves offset");
        assert!(parse_lut(&lut(32, top, 32, 0, 0), true).is_err(), "matrix offset");
        assert!(parse_lut(&lut(32, 0, 0, top, 32), true).is_err(), "CLUT offset");
    }

    #[test]
    fn multilingual_records_with_a_huge_record_size_give_the_first_record() {
        let record = |lang: &[u8; 2], len: u32, off: u32| {
            let mut r = lang.to_vec();
            r.extend(b"US");
            r.extend(be(len));
            r.extend(be(off));
            r
        };
        // Two records of the standard 12 bytes: the English one wins.
        let mut d = b"mluc\0\0\0\0".to_vec();
        d.extend(be(2));
        d.extend(be(12));
        d.extend(record(b"de", 4, 40));
        d.extend(record(b"en", 4, 44));
        d.extend([0, b'D', 0, b'E', 0, b'E', 0, b'N']);
        assert_eq!(parse_text(&d), "EN");
        // A record size of u32::MAX: the second record lies past any file, so the first is used.
        d[12..16].copy_from_slice(&be(u32::MAX));
        assert_eq!(parse_text(&d), "DE");
        // No records at all.
        let mut d = b"mluc\0\0\0\0".to_vec();
        d.extend(be(u32::MAX));
        d.extend(be(u32::MAX));
        assert_eq!(parse_text(&d), "");
    }

    #[test]
    fn mab_offsets_near_the_end_of_the_address_space_are_errors() {
        // Offsets are file-controlled u32s: element reads must be checked slices, never `off + k`.
        for tag in [b"mAB ", b"mBA "] {
            for off in [u32::MAX, u32::MAX - 3, u32::MAX - 19, u32::MAX - 47] {
                for (ob, om, omc, oc, oa) in [(off, 0, 0, 0, 0), (32, off, 32, 0, 0), (32, 32, 32, off, 32), (32, 0, 0, 32, off)] {
                    let mut e = tag.to_vec();
                    e.extend([0u8; 4]);
                    e.extend([3, 3, 0, 0]);
                    for v in [ob, om, omc, oc, oa] {
                        e.extend(v.to_be_bytes());
                    }
                    e.resize(256, 0);
                    assert!(parse_lut(&e, true).is_err() || parse_lut(&e, false).is_err());
                }
            }
        }
    }

    #[test]
    fn aliased_curves_are_charged_for_each_decoded_table() {
        // One 1M-sample `curv` element referenced seventeen times decodes 17M samples.
        let mut element = b"curv\0\0\0\0".to_vec();
        element.extend((1u32 << 20).to_be_bytes());
        element.extend(std::iter::repeat_n(0u8, 2 << 20));
        reset_budgets();
        let failed_at = (0..17).find(|_| parse_curve(&element).is_err());
        assert_eq!(failed_at, Some(16), "sixteen tables fit the budget, the seventeenth does not");
        // Each profile parse starts with a fresh budget.
        reset_budgets();
        assert!(parse_curve(&element).is_ok());
    }

    /// A 4→3 lutBToA element: B curves at 32, a matrix (when `matrix`) with its M curves, a CLUT
    /// at 176 with samples for 2 points a channel that says it has `last` along the last, and A
    /// curves at 244.
    fn four_channel_lut(matrix: bool, last: u8) -> Vec<u8> {
        let identity = b"curv\0\0\0\0\0\0\0\0";
        let (om, omc) = if matrix { (80, 128) } else { (0, 0) };
        let mut d = b"mBA \0\0\0\0\x04\x03\0\0".to_vec();
        d.extend([32, om, omc, 176, 244].map(be).concat());
        d.extend(identity.repeat(4));
        d.extend([1u32, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0].map(|v| be(v << 15)).concat());
        d.extend(identity.repeat(4));
        d.extend([2, 2, 2, last, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
        d.extend([255, 128, 128, 0, 128, 128].repeat(8));
        d.extend(identity.repeat(3));
        d
    }

    /// #10801: each of these parsed, and then took the last channel for 0 or read other samples.
    #[test]
    fn a_lut_ab_element_whose_parts_do_not_fit_is_refused() {
        reset_budgets();
        let invalid = |matrix, last| match parse_lut(&four_channel_lut(matrix, last), true) {
            Err(CmsError::Invalid(why)) => why,
            other => panic!("matrix {matrix}, {last} points: {other:?}"),
        };
        assert!(parse_lut(&four_channel_lut(false, 2), true).is_ok(), "the control parses");
        assert!(invalid(true, 2).contains("matrix on 4 channels"));
        assert!(invalid(false, 1).contains("1 grid points"));
        assert!(invalid(false, 3).contains("overlaps"));
        // The A curves start before the table, at 128, and the last one's 12 samples run on into it.
        let mut d = four_channel_lut(false, 2);
        d[28..32].copy_from_slice(&be(128));
        d[152 + 11] = 6;
        assert!(parse_lut(&d, true).is_ok(), "they end where the table starts");
        d[152 + 11] = 12;
        assert!(matches!(parse_lut(&d, true), Err(CmsError::Invalid(why)) if why.contains("overlaps")));
        // A table that starts in the header: the type's `B` is 66 points, and byte 18 the precision.
        let mut d = b"mAB \0\0\0\0\x01\x03\0\0".to_vec();
        d.extend([220, 256, 304, 2, 340].map(be).concat());
        d.resize(220, 0);
        d.extend(b"curv\0\0\0\0\0\0\0\0".repeat(3));
        d.extend([1u32, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0].map(|v| be(v << 16)).concat());
        d.extend(b"curv\0\0\0\0\0\0\0\0".repeat(4));
        assert!(matches!(parse_lut(&d, false), Err(CmsError::Invalid(why)) if why.contains("overlaps")));
    }

    /// #10801: curves that aren't used, for want of a matrix, still say which bytes are theirs.
    #[test]
    fn a_lut_ab_table_that_overlaps_unused_curves_is_refused() {
        reset_budgets();
        // M curves inside the samples, without a matrix.
        let mut d = four_channel_lut(false, 2);
        d[20..24].copy_from_slice(&be(208));
        assert!(matches!(parse_lut(&d, true), Err(CmsError::Invalid(why)) if why.contains("overlaps")));
        // Such curves that start before the table, at 128, and run on into it.
        let mut d = four_channel_lut(false, 2);
        d[20..24].copy_from_slice(&be(128));
        assert!(parse_lut(&d, true).is_ok(), "the four curves end where the table starts");
        d[164 + 11] = 2;
        assert!(matches!(parse_lut(&d, true), Err(CmsError::Invalid(why)) if why.contains("overlaps")));
        // The first one runs into it, so where the next starts is one of the table's samples.
        d[164 + 11] = 0;
        d[128 + 11] = 40;
        assert!(matches!(parse_lut(&d, true), Err(CmsError::Invalid(why)) if why.contains("overlaps")));
        // One that the budget has no samples left for is as long.
        d[128 + 11] = 0;
        d[164 + 11] = 2;
        CURVE_SAMPLES_LEFT.with(|left| left.set(0));
        assert!(matches!(parse_lut(&d, true), Err(CmsError::Invalid(why)) if why.contains("overlaps")));
        reset_budgets();
        // The second of two unused curves, at 125 and 141, runs into a table at 160.
        let mut d = b"mAB \0\0\0\0\x02\x02\0\0".to_vec();
        d.extend([100, 0, 124, 160, 64].map(be).concat());
        d.resize(190, 0);
        for at in [64, 76, 100, 112] {
            d[at..at + 4].copy_from_slice(b"curv");
        }
        d[160..162].copy_from_slice(&[2, 2]);
        d[176] = 1;
        for (at, entries) in [(125, 1), (141, 3)] {
            d[at..at + 4].copy_from_slice(b"curv");
            d[at + 11] = entries;
        }
        d[20..24].copy_from_slice(&be(125));
        assert!(parse_lut(&d, true).is_ok(), "the curves end at 159");
        d[141 + 11] = 4;
        assert!(matches!(parse_lut(&d, true), Err(CmsError::Invalid(why)) if why.contains("overlaps")));
        let mut d = four_channel_lut(false, 2);
        // An offset past the end of any file is no overlap, and doesn't overflow.
        d[20..24].copy_from_slice(&[0xff; 4]);
        assert!(parse_lut(&d, true).is_ok());
    }

    /// #10801: one point along each channel, where ICC asks for two, gives every color the same.
    #[test]
    fn a_lut8_or_lut16_table_with_one_point_a_channel_is_refused() {
        let lut = |wide: bool, points: u8| {
            let mut d = if wide { b"mft2\0\0\0\0\x03\x03".to_vec() } else { b"mft1\0\0\0\0\x03\x03".to_vec() };
            d.extend([points, 0]);
            d.extend([0; 36]);
            let samples = 3 * usize::from(points).pow(3);
            let (tables, size) = if wide { (2 * 3 * 2, 2) } else { (2 * 3 * 256, 1) };
            if wide {
                d.extend([0, 2, 0, 2]);
            }
            d.resize(d.len() + (tables + samples) * size, 0);
            parse_lut(&d, true)
        };
        for wide in [false, true] {
            reset_budgets();
            assert!(lut(wide, 2).is_ok(), "the control parses");
            assert!(matches!(lut(wide, 1), Err(CmsError::Invalid(_))));
        }
    }

    /// #10801: a matrix whose bytes are also its curves' took their type names for coefficients.
    #[test]
    fn a_lut_ab_matrix_that_overlaps_another_part_is_refused() {
        reset_budgets();
        // Zeros from 32 on, the B and M curves at 100 and the A curves, not used, at 136.
        let lut = |matrix: u32, a: u32| {
            let mut d = b"mAB \0\0\0\0\x03\x03\0\0".to_vec();
            d.extend([100, matrix, 100, 0, a].map(be).concat());
            d.resize(100, 0);
            d.extend(b"curv\0\0\0\0\0\0\0\0".repeat(6));
            d.resize(d.len() + 48, 0);
            parse_lut(&d, true)
        };
        for (matrix, a) in [(32, 0), (52, 136), (136, 0), (172, 136)] {
            assert!(lut(matrix, a).is_ok(), "matrix at {matrix}, A curves at {a}");
        }
        // The header, then the B and M curves, then the A curves.
        for (matrix, a) in [(16, 0), (56, 0), (100, 0), (132, 0), (136, 136), (168, 136)] {
            assert!(matches!(lut(matrix, a), Err(CmsError::Invalid(why)) if why.contains("overlaps")), "matrix at {matrix}, A curves at {a}");
        }
    }

    /// #10801: a gamma of 0 or less can leave black without a value.
    #[test]
    fn a_gamma_that_is_not_positive_is_refused() {
        reset_budgets();
        let para = |kind: u8, gamma: i32| {
            let mut d = b"para\0\0\0\0\0".to_vec();
            d.extend([kind, 0, 0]);
            d.extend((gamma << 16).to_be_bytes());
            d.extend([0; 24]);
            d
        };
        let curv = |gamma: u8| [b"curv\0\0\0\0\0\0\0\x01".as_slice(), &[gamma, 0]].concat();
        assert!(parse_curves_at(&curv(2), 0, 1).is_ok());
        assert!(matches!(parse_curves_at(&curv(0), 0, 1), Err(CmsError::Invalid(_))));
        for kind in 0..=4 {
            assert!(parse_curves_at(&para(kind, 2), 0, 1).is_ok(), "type {kind}");
            for gamma in [0, -1] {
                assert!(matches!(parse_curves_at(&para(kind, gamma), 0, 1), Err(CmsError::Invalid(_))), "type {kind}, gamma {gamma}");
            }
            // Nor can one be made in code, or one that a file would round to 0.
            for gamma in [0.0, -1.0, 1e-6] {
                assert!(Curve::parametric(kind.into(), [gamma, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0]).is_err(), "type {kind}, gamma {gamma}");
            }
        }
    }

    /// #10801: such a tone curve stops the profile only when a conversion would use it.
    #[test]
    fn a_tone_curve_without_a_positive_gamma_stops_only_a_profile_that_uses_it() {
        let flat = || Curve::Gamma(0.0);
        let read = |p: Profile| Profile::parse(&p.with_encoded_bytes().to_bytes());
        let with_tables = |a2b: bool, b2a: bool, at: usize| {
            let mut p = crate::Builtin::Srgb.profile().clone();
            let table = || {
                let table = Clut::sample(vec![2; 3], 3, |i, o| o.copy_from_slice(i)).unwrap();
                let curves = || Stage::Curves(vec![Curve::Identity; 3]);
                Some(Lut { kind: LutKind::Lut16, inputs: 3, outputs: 3, stages: vec![curves(), Stage::Clut(table), curves()] })
            };
            p.a2b[at] = table().filter(|_| a2b);
            p.b2a[at] = table().filter(|_| b2a);
            p.trc = Some([flat(), flat(), flat()]);
            read(p)
        };
        // The perceptual intent doesn't use a table for another one.
        for (a2b, b2a, at) in [(false, false, 0), (true, false, 0), (false, true, 0), (true, true, 1)] {
            assert!(matches!(with_tables(a2b, b2a, at), Err(CmsError::Invalid(_))), "tables {at}: {a2b}, {b2a}");
        }
        let p = with_tables(true, true, 0).unwrap();
        assert!(p.trc.is_none() && p.a2b[0].is_some() && p.b2a[0].is_some());
        // Nor does an RGB profile without a matrix use them: this one converts from its table.
        let mut p = with_tables(true, true, 0).unwrap();
        (p.matrix, p.b2a[0], p.trc) = (None, None, Some([flat(), flat(), flat()]));
        let p = read(p).unwrap();
        assert!(p.trc.is_none() && p.device_to_pcs(Intent::Perceptual).is_ok());
        // An RGB profile never uses a gray curve; a gray one does.
        let mut p = crate::Builtin::Srgb.profile().clone();
        p.gray_trc = Some(flat());
        let p = read(p).unwrap();
        assert!(p.gray_trc.is_none() && p.trc.is_some());
        let mut p = crate::Builtin::GrayGamma22.profile().clone();
        p.gray_trc = Some(flat());
        assert!(matches!(read(p), Err(CmsError::Invalid(_))));
    }

    /// #9250: the matrix of a lut8 or lut16 AToB table applies when the table starts in XYZ, as in
    /// an abstract profile, and not when it starts in RGB.
    #[test]
    fn an_a2b_matrix_applies_to_xyz_input_only() {
        // Every entry is exact in the file.
        let matrix = [[0.5, 0.25, 0.0], [0.0, 0.75, 0.0], [0.125, 0.0, 0.5]];
        let input = [0.4, 0.8, 0.2];
        let read = |kind, class, color_space| {
            let curves = || Stage::Curves(vec![Curve::Identity; 3]);
            let clut = Clut::sample(vec![2; 3], 3, |i, o| o.copy_from_slice(i)).unwrap();
            let stages = vec![Stage::matrix3(&matrix), curves(), Stage::Clut(clut), curves()];
            let mut p = crate::Builtin::Srgb.profile().clone();
            (p.class, p.color_space, p.pcs, p.matrix, p.trc) = (class, color_space, Pcs::Xyz, None, None);
            p.a2b[0] = Some(Lut { kind, inputs: 3, outputs: 3, stages });
            Profile::parse(&p.with_encoded_bytes().to_bytes()).unwrap()
        };
        let run = |stages: Vec<Stage>, at: [f32; 3]| {
            let mut out = [0.0f32; 3];
            crate::pipeline::Pipeline::new(3, stages).unwrap().eval(&at, &mut out).unwrap();
            out
        };
        for kind in [LutKind::Lut8, LutKind::Lut16] {
            for (class, color_space, expected) in [
                (ProfileClass::Abstract, ColorSpace::Xyz, [0.4, 0.6, 0.15]),
                (ProfileClass::DeviceLink, ColorSpace::Rgb, input),
                (ProfileClass::Display, ColorSpace::Rgb, input),
            ] {
                let (stages, pcs) = read(kind, class, color_space).device_to_pcs(Intent::Perceptual).unwrap();
                assert_eq!(pcs, Pcs::Xyz);
                let (got, want) = (run(stages, input), run(vec![Stage::DecodeXyz], expected));
                assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-4), "{kind:?} {class:?}: {got:?}, not {want:?}");
            }
        }
    }
}
