//! The page background: a solid colour, a picture or texture, a gradient or a pattern, as Word
//! writes it in `w:background` and its VML fill (ECMA-376 Part 4 §2.2.1, VML §6.1.2.5; the `o:`
//! attributes are Office's extensions, [MS-ODRAWXML] §2.2). Read back by `read.rs`.
//!
//! A pattern is two colours and Word's 8 × 8 one-bit tile: `v:background/@fillcolor` inks the
//! tile's set bits, `v:fill/@color2` the rest, the tile picture is the fill's relationship and
//! `o:title` names the preset. A gradient carries its two ends as `color`/`color2`, its other
//! stops in `colors` — VML's list holds only the stops between the two (0% and 100%), this
//! crate's every stop — and its transparency as `opacity`/`o:opacity2`, all of which `read.rs`
//! reads again.
//!
//! Beyond the two ends a gradient's stops have no transparency of their own in VML: the interior
//! stops take the opacity of the VML `color` end (the model's first stop for linear, its last/edge
//! stop for radial). A radial gradient has no VML `focus` form here, so a middle stop's own opacity
//! is not representable and is lost on a save.

use craft_wordmodel::fill::{Gradient, GradientKind};
use craft_wordmodel::pattern::PagePattern;
use craft_wordmodel::props::Rgb;
use craft_wordmodel::wordart::GradStop;
use craft_wordmodel::{Document, MAX_FILL_EXTRA_ATTRS, MAX_FILL_EXTRA_CHILDREN, MAX_FILL_EXTRA_VALUE, PageFillExtra, VmlElement};

use super::{PartRels, W, Writer, rt};

/// Write `w:background` (with its VML fill) when the document has a page fill.
pub(super) fn background(w: &mut W, doc: &Document, wr: &mut Writer<'_>, rels: &mut PartRels) {
    let picture = doc.settings.page_picture.as_ref().filter(|p| wr.media_files.contains_key(&p.media) && doc.media.contains_key(&p.media));
    let gradient = doc.settings.page_gradient.as_ref().and_then(Gradient::sanitized);
    // A gradient of one stop is that colour, as the model takes it elsewhere — but a transparent
    // one has no solid page colour to stand for it, so it keeps two stops that can carry opacity.
    let (gradient, solid) = match gradient {
        Some(g) if g.stops.len() > 1 => (Some(g), None),
        Some(g) => match g.stops.first() {
            Some(s) if s.transparency > 0.0 => {
                let stops = vec![GradStop { pos: 0.0, ..*s }, GradStop { pos: 100.0, ..*s }];
                (Some(Gradient { stops, ..g }), None)
            }
            Some(s) => (None, Some(s.color)),
            None => (None, None),
        },
        None => (None, None),
    };
    let mut pattern = doc.settings.page_pattern.as_ref().map(PagePattern::sanitized);
    // The tile the pattern is written with: the file's own picture, else the preset's (a model
    // pattern of a known preset names no picture).
    let tile = pattern.as_ref().and_then(|p| match wr.media_files.get(&p.media).filter(|_| doc.media.contains_key(&p.media)) {
        Some(file) => Some(Tile::Kept(file.clone())),
        None => PagePattern::bits(&p.preset).map(|bits| Tile::Made(bitmap(bits))),
    });
    if pattern.is_some() && tile.is_none() {
        // A pattern with neither a known preset nor a picture this save can carry.
        pattern = None;
    }
    // The page colour older readers show for a gradient or a pattern fill. A one-stop gradient
    // reduced to a solid is the page's fill itself, so it wins over the page colour.
    let color = solid
        .or(doc.settings.page_color)
        .or_else(|| gradient.as_ref().and_then(|g| g.stops.first()).map(|s| s.color))
        .or_else(|| pattern.as_ref().map(|p| p.back));
    if picture.is_none()
        && gradient.is_none()
        && pattern.is_none()
        && solid.is_none()
        && doc.settings.page_color.is_none()
        && doc.settings.page_fill_extra.is_empty()
    {
        return;
    }
    let hex = color.map(|c| c.hex());
    let attrs: Vec<(&str, &str)> = hex.iter().map(|c| ("w:color", c.as_str())).collect();
    w.open("w:background", &attrs);
    if let Some(p) = picture {
        if let Some(file) = wr.media_files.get(&p.media).cloned() {
            let rid = rels.add(rt::IMAGE, &format!("media/{file}"), false);
            wr.used_media.insert(p.media.clone());
            let mut fa: Vec<(&str, String)> = vec![("r:id", rid)];
            // VML has no centred fill (an ODT page background's): stretched to the page.
            let kind = if p.fill_type.eq_ignore_ascii_case("center") { "frame" } else { p.fill_type.as_str() };
            if !kind.is_empty() {
                fa.push(("type", kind.to_string()));
            }
            if !p.title.is_empty() {
                fa.push(("o:title", p.title.clone()));
            }
            if p.transparency > 0.0 {
                fa.push(("opacity", opacity(p.transparency)));
            }
            w.open("v:background", &[("id", "_x0000_s1025"), ("o:bwmode", "white")]);
            write_fill(w, &fa, &doc.settings.page_fill_extra);
            w.close("v:background");
        }
    } else if let Some(g) = &gradient {
        gradient_background(w, g, &doc.settings.page_fill_extra);
    } else if let (Some(p), Some(tile)) = (&pattern, tile) {
        let rid = match tile {
            Tile::Made(bytes) => {
                let file = wr.extra_media_name("page-pattern", "bmp");
                wr.extra_media.push((file.clone(), bytes));
                rels.add(rt::IMAGE, &format!("media/{file}"), false)
            }
            Tile::Kept(file) => {
                wr.used_media.insert(p.media.clone());
                rels.add(rt::IMAGE, &format!("media/{file}"), false)
            }
        };
        let fillcolor = format!("#{}", p.fore.hex());
        w.open("v:background", &[("id", "_x0000_s1025"), ("o:bwmode", "white"), ("fillcolor", &fillcolor)]);
        let label = PagePattern::label(&p.preset).map_or(p.preset.as_str(), |l| l);
        let mut fa: Vec<(&str, String)> =
            vec![("r:id", rid), ("o:title", label.to_string()), ("color2", format!("#{}", p.back.hex())), ("type", "pattern".to_string())];
        if p.transparency > 0.0 {
            fa.push(("opacity", opacity(p.transparency)));
        }
        write_fill(w, &fa, &doc.settings.page_fill_extra);
        w.close("v:background");
    } else if !doc.settings.page_fill_extra.is_empty() {
        // A solid fill that carried Office extras (its other attributes and children): the colour
        // is the page's, and the extras go back on the `v:fill` they came from.
        let fillcolor = hex.as_ref().map(|c| format!("#{c}"));
        let mut vbg: Vec<(&str, &str)> = vec![("id", "_x0000_s1025"), ("o:bwmode", "white")];
        if let Some(c) = fillcolor.as_deref() {
            vbg.push(("fillcolor", c));
        }
        w.open("v:background", &vbg);
        write_fill(w, &[], &doc.settings.page_fill_extra);
        w.close("v:background");
    }
    w.close("w:background");
}

/// Write `v:background` with a gradient fill: its colours and stops, its angle or focus, its
/// rotation, and its ends' transparency.
fn gradient_background(w: &mut W, g: &Gradient, extra: &PageFillExtra) {
    let (first, last) = (g.stops.first(), g.stops.last());
    let radial = matches!(g.kind, GradientKind::Path { .. });
    // A `focus`-bent two-colour gradient — a colour at 0%, the other at the focus, the first
    // again at 100%, both ends at the same transparency — is VML's `focus` form, the only one
    // that keeps the middle stop's own opacity (the `colors` list has no per-stop opacity). The
    // ends must span the whole gradient: any other position belongs in `colors`. A radial fill
    // places `color2` at the centre and `color` at the edge, so only a linear gradient uses it.
    let bent = match g.stops.as_slice() {
        [a, m, b]
            if !radial
                && a.pos == 0.0
                && b.pos == 100.0
                && a.color == b.color
                && a.transparency == b.transparency
                && m.pos > 0.0
                && m.pos < 100.0 =>
        {
            Some((a.color, m.color, m.pos, a.transparency, m.transparency))
        }
        _ => None,
    };
    // VML's `color` is the linear gradient's 0% end and its radial fill's outer edge; `color2` is
    // the linear 100% end and the radial fill's centre.
    let (c1, c2) = match bent {
        Some((end, middle, ..)) => (end, middle),
        None if radial => (last.map_or(Rgb::WHITE, |s| s.color), first.map_or(Rgb::WHITE, |s| s.color)),
        None => (first.map_or(Rgb::WHITE, |s| s.color), last.map_or(Rgb::WHITE, |s| s.color)),
    };
    let fillcolor = format!("#{}", c1.hex());
    w.open("v:background", &[("id", "_x0000_s1025"), ("o:bwmode", "white"), ("fillcolor", &fillcolor)]);
    let mut fa: Vec<(&str, String)> = vec![("color", format!("#{}", c1.hex())), ("color2", format!("#{}", c2.hex()))];
    if let Some((_, _, pos, ..)) = bent {
        fa.push(("focus", format!("{}%", number(pos))));
    } else {
        // `color`/`color2` carry no positions: only a gradient whose ends are 0% and 100% can
        // leave `colors` out.
        let ends_only = matches!(g.stops.as_slice(), [a, b] if a.pos == 0.0 && b.pos == 100.0);
        if !ends_only {
            // Every stop, as `position colour` pairs (1/65536ths, VML §6.1.2.5). VML runs from
            // `color` (0%) to `color2` (100%): for a radial fill that is edge to centre, the
            // reverse of the model's centre-to-edge stops.
            let fraction = |pos: f32| (pos.clamp(0.0, 100.0) / 100.0 * 65_536.0).round() as i64;
            let list: Vec<String> = if radial {
                g.stops.iter().rev().map(|s| format!("{}f #{}", fraction(100.0 - s.pos), s.color.hex())).collect()
            } else {
                g.stops.iter().map(|s| format!("{}f #{}", fraction(s.pos), s.color.hex())).collect()
            };
            // A trailing `;` marks the list as every stop; a VML file's `colors` has only the
            // intermediate stops between `color` and `color2`.
            fa.push(("colors", format!("{};", list.join(";"))));
            // A file's own `method` (kept in the fill's extras) wins over the crate's, when
            // `write_fill` really writes it.
            if !writes_extra(extra, &fa, "method") {
                fa.push(("method", "none".to_string()));
            }
        }
    }
    match g.kind {
        GradientKind::Linear { angle, .. } => {
            // VML's angle is the gradient vector's counter-clockwise rotation from left to right
            // (0 runs bottom to top, this crate's 270°); this crate's angle is clockwise from
            // left to right.
            fa.push(("angle", number((270.0 - angle).rem_euclid(360.0))));
            fa.push(("type", "gradient".to_string()));
        }
        GradientKind::Path { focus, .. } => {
            let [left, top, right, bottom] = focus;
            // `focusposition` is the inner rectangle's centre and `focussize` its width and
            // height, fractions of the page (VML §6.1.2.5): together they keep all four insets.
            // An inset the model admits but a page fraction cannot express (a negative size, a
            // rectangle larger than the page) is clamped.
            let frac = |percent: f32| number((percent / 100.0).clamp(0.0, 1.0));
            fa.push(("focusposition", format!("{},{}", frac((100.0 + left - right) / 2.0), frac((100.0 + top - bottom) / 2.0))));
            fa.push(("focussize", format!("{},{}", frac(100.0 - left - right), frac(100.0 - top - bottom))));
            fa.push(("type", "gradientRadial".to_string()));
        }
    }
    if g.rot_with_shape {
        fa.push(("rotate", "t".to_string()));
    }
    let (t1, t2) = match bent {
        Some((_, _, _, ends, middle)) => (ends, middle),
        None if radial => (last.map_or(0.0, |s| s.transparency), first.map_or(0.0, |s| s.transparency)),
        None => (first.map_or(0.0, |s| s.transparency), last.map_or(0.0, |s| s.transparency)),
    };
    if t1 > 0.0 {
        fa.push(("opacity", opacity(t1)));
    }
    if t2 > 0.0 {
        fa.push(("o:opacity2", opacity(t2)));
    }
    write_fill(w, &fa, extra);
    w.close("v:background");
}

/// A pattern's tile as this save writes it.
enum Tile {
    /// The preset's 8 × 8 one-bit BMP, made for this save.
    Made(Vec<u8>),
    /// The file's own picture, kept in the document's media.
    Kept(String),
}

/// Whether `write_fill` writes the extra attribute `name`: both walk the fill's extras in the same
/// order, skipping a name the modelled `attrs` already set, a duplicate, a name it cannot write,
/// an oversized value or a relationship attribute, and the limit counts only what is written.
fn writes_extra(extra: &PageFillExtra, attrs: &[(&str, String)], name: &str) -> bool {
    let active = !attrs.is_empty();
    let mut seen: Vec<&str> = attrs.iter().map(|(k, _)| *k).collect();
    let mut written = 0usize;
    for (n, v) in &extra.attrs {
        if written >= MAX_FILL_EXTRA_ATTRS {
            break;
        }
        if (active && (crate::page_vml::MODELED_FILL_ATTRS.contains(&n.as_str()) || matches!(n.as_str(), "on" | "filled")))
            || seen.contains(&n.as_str())
            || !PageFillExtra::writable_name(n)
            || v.len() > MAX_FILL_EXTRA_VALUE
            || crate::xml::is_rel_attr("v:fill", n)
        {
            continue;
        }
        seen.push(n.as_str());
        written += 1;
        if n == name {
            return true;
        }
    }
    false
}

/// Write `v:fill` with its modelled `attrs` and what the file said beyond them: its other
/// attributes and child elements (Office's `o:fill` and a producer's own), so they survive a save.
/// Names the model owns are not repeated, and only the VML/Office namespaces' are written.
fn write_fill(w: &mut W, attrs: &[(&str, String)], extra: &PageFillExtra) {
    let mut seen: Vec<&str> = attrs.iter().map(|(k, _)| *k).collect();
    let mut pairs: Vec<(&str, &str)> = attrs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // Refused entries do not use up the write limit: only an attribute actually written counts.
    // Retained disabled-fill markup is only for the extras-only branch (`attrs` empty); a
    // modelled active fill never inherits the old fill's activation flags or modelled attributes.
    let active = !attrs.is_empty();
    let mut extra_attrs = 0usize;
    for (name, value) in &extra.attrs {
        if extra_attrs >= MAX_FILL_EXTRA_ATTRS {
            break;
        }
        if active && (crate::page_vml::MODELED_FILL_ATTRS.contains(&name.as_str()) || matches!(name.as_str(), "on" | "filled")) {
            continue;
        }
        // A relationship attribute is never written: its id names the input's relationships (or a
        // hand-built model's), and this save numbers its own, so a relation the model cannot
        // rebind is left out rather than written dangling.
        if seen.contains(&name.as_str())
            || !PageFillExtra::writable_name(name)
            || value.len() > MAX_FILL_EXTRA_VALUE
            || crate::xml::is_rel_attr("v:fill", name)
        {
            continue;
        }
        seen.push(name.as_str());
        pairs.push((name.as_str(), value.as_str()));
        extra_attrs += 1;
    }
    let children: Vec<&VmlElement> =
        extra.children.iter().filter(|child| PageFillExtra::writable_name(&child.name)).take(MAX_FILL_EXTRA_CHILDREN).collect();
    if children.is_empty() {
        w.empty("v:fill", &pairs);
        return;
    }
    w.open("v:fill", &pairs);
    for child in children {
        let mut seen: Vec<&str> = Vec::new();
        let mut ca: Vec<(&str, &str)> = Vec::new();
        let mut child_attrs = 0usize;
        for (name, value) in &child.attrs {
            if child_attrs >= MAX_FILL_EXTRA_ATTRS {
                break;
            }
            if seen.contains(&name.as_str())
                || !PageFillExtra::writable_name(name)
                || value.len() > MAX_FILL_EXTRA_VALUE
                || crate::xml::is_rel_attr(&child.name, name)
            {
                continue;
            }
            seen.push(name.as_str());
            ca.push((name.as_str(), value.as_str()));
            child_attrs += 1;
        }
        w.empty(&child.name, &ca);
    }
    w.close("v:fill");
}

/// A number for a VML attribute: up to four decimals, no trailing zeros.
fn number(v: f32) -> String {
    let s = format!("{:.4}", if v.is_finite() { v } else { 0.0 });
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// VML `opacity` for a fill that is `transparency` percent transparent: a fraction, 1 = opaque.
fn opacity(transparency: f32) -> String {
    number((100.0 - transparency.clamp(0.0, 100.0)) / 100.0)
}

/// A pattern preset's 8 × 8 one-bit BMP, the format Word stores pattern tiles in: palette index 1
/// (white) where the tile's bit is set, index 0 (black) elsewhere, rows bottom-up and each padded
/// to four bytes. Word inks index 1 with the fill's colour and index 0 with `color2`.
fn bitmap(bits: [u8; 8]) -> Vec<u8> {
    const SIZE: usize = 8;
    const ROW_BYTES: usize = 4;
    let mut b = Vec::with_capacity(62 + ROW_BYTES * SIZE);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(94u32).to_le_bytes());
    b.extend_from_slice(&[0, 0, 0, 0]);
    b.extend_from_slice(&62u32.to_le_bytes());
    for v in [40u32, 8, 8] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    for v in [0u32, 32, 2835, 2835, 2, 2] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    // Palette index 0 black, 1 white.
    b.extend_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]);
    for row in bits.iter().rev() {
        // The leftmost pixel is the high bit.
        let byte = (0..8).fold(0u8, |acc, x| if row >> x & 1 == 1 { acc | 0x80 >> x } else { acc });
        b.extend_from_slice(&[byte, 0, 0, 0]);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_tile_is_the_preset_cell() {
        let Some(bits) = PagePattern::bits("pct50") else { panic!("pct50 is a preset") };
        let b = bitmap(bits);
        assert_eq!((b.len(), &b[..2]), (94, &b"BM"[..]));
        // 8 x 8, 1 bit a pixel, two palette entries.
        assert_eq!((&b[18..26], u16::from_le_bytes([b[26], b[27]]), u16::from_le_bytes([b[28], b[29]])), (&[8, 0, 0, 0, 8, 0, 0, 0][..], 1, 1));
        // Rows bottom-up: the file's first row is the tile's last, its leftmost pixel the high
        // bit (a tile bit `x` is column `x` from the left); a set tile bit is palette index 1,
        // which Word inks with the fill's colour.
        assert_eq!(b[62], bits[7].reverse_bits());
        assert_eq!(b[90], bits[0].reverse_bits());
        assert_eq!(&b[63..66], &[0, 0, 0]);
    }

    #[test]
    fn numbers_and_opacity_are_vml_fractions() {
        assert_eq!(number(90.0), "90");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(f32::NAN), "0");
        assert_eq!(opacity(25.0), "0.75");
        assert_eq!(opacity(0.0), "1");
        assert_eq!(opacity(100.0), "0");
        assert_eq!(opacity(250.0), "0");
    }
}
