//! Fonts: dictionaries, scaling, and showing text. Type 3 fonts draw through their BuildGlyph
//! or BuildChar procedures; other font types advance by their widths (or an estimate) without
//! drawing until their glyph programs are read.

use crate::read::gstate::{M, MissingFont, MissingFonts};
use crate::read::interp::{Interp, PsErr, R, err, matrix_obj};
use crate::read::obj::{Key, Obj, PArr, PDict, PStr, StandIn, name};

fn font_matrix(d: &PDict) -> M {
    match d.get_name(b"FontMatrix") {
        Some(Obj::Array(a, _)) => crate::read::interp::matrix_of(&a).unwrap_or(M([0.001, 0.0, 0.0, 0.001, 0.0, 0.0])),
        _ => M([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]),
    }
}

/// Maximum raw bytes of a font name copied into a missing-font warning.
const MAX_WARNING_NAME_BYTES: usize = 256;
/// Maximum distinct missing-font names tracked per conversion, and the bytes their raw names may take in all.
const MAX_SUBSTITUTE_TRACKING: usize = 1024;
const MAX_SUBSTITUTE_NAME_BYTES: usize = 1 << 20;
/// Maximum missing-font warnings recorded per conversion, and outcomes staged on one path.
pub(crate) const MAX_MISSING_FONT_WARNINGS: usize = 256;

/// Formats a raw PostScript font name for diagnostics: bounded in length and free of raw control characters.
fn sanitize_font_name(raw: &[u8]) -> String {
    let mut end = raw.len().min(MAX_WARNING_NAME_BYTES);
    let truncated = end < raw.len();
    if truncated {
        let mut back = 0;
        while back < 3 && end > 0 && raw.get(end).is_some_and(|b| (b & 0xC0) == 0x80) {
            end -= 1;
            back += 1;
        }
    }
    let text = String::from_utf8_lossy(raw.get(..end).unwrap_or_default());
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            out.extend(ch.escape_default());
        } else {
            out.push(ch);
        }
    }
    if truncated {
        out.push('…');
    }
    out
}

/// Marks a stand-in font and its `CharStrings` with the name they stand in for, sharing the bytes of its `FontName`.
fn mark_stand_in(font: &PDict) {
    let Some(Obj::Name(font_name, _)) = font.get_name(b"FontName") else { return };
    let stand_in = std::rc::Rc::new(StandIn { name: font_name, id: std::cell::OnceCell::new() });
    if let Some(Obj::Dict(cs)) = font.get_name(b"CharStrings") {
        cs.set_stand_in(stand_in.clone());
    }
    font.set_stand_in(stand_in);
}

/// The id a missing font's warnings are tracked by: one per font name (its raw bytes, not the label a warning shows).
/// Given when text is first shown in the font, so names that are only looked up take no room. `None` when the bounds on
/// tracking are reached.
fn substitute_id(ip: &mut Interp, stand_in: &StandIn) -> Option<std::num::NonZeroUsize> {
    *stand_in.id.get_or_init(|| {
        if let Some(&id) = ip.substitute_ids.get(&stand_in.name) {
            return Some(id);
        }
        let name_bytes = ip.substitute_ids.keys().map(|n| n.len()).sum::<usize>().saturating_add(stand_in.name.len());
        if ip.substitutes.len() >= MAX_SUBSTITUTE_TRACKING || name_bytes > MAX_SUBSTITUTE_NAME_BYTES {
            return None;
        }
        let label = sanitize_font_name(&stand_in.name);
        let same_label = ip.substitutes.iter().filter(|s| s.label == label).count();
        ip.substitutes.push(crate::read::interp::SubstituteFont { label, same_label, warned_drawn: false, warned_undrawn: false });
        let id = std::num::NonZeroUsize::new(ip.substitutes.len())?;
        ip.substitute_ids.insert(stand_in.name.clone(), id);
        Some(id)
    })
}

/// Interpreter-owned stand-in provenance for `font`: follows re-encoded copies through their shared `CharStrings`
/// dictionary while falling back to the font dictionary itself if `CharStrings` was removed.
fn stand_in(font: &PDict) -> Option<std::rc::Rc<StandIn>> {
    if let Some(Obj::Dict(cs)) = font.get_name(b"CharStrings")
        && let Some(stand_in) = cs.stand_in()
    {
        return Some(stand_in);
    }
    font.stand_in()
}

/// What painting `code` in `font` will have to warn about, given whether the glyph has an outline to paint. Taken before
/// painting, which can run procedures that change the font. Returns `None` in O(1) when the font is embedded or this
/// outcome was already warned.
fn missing_font_outcome(ip: &mut Interp, font: &PDict, code: u8, has_outline: bool) -> Option<MissingFont> {
    let stand_in = stand_in(font)?;
    let (warned_drawn, warned_undrawn) = match stand_in.id.get() {
        Some(Some(id)) => ip.substitutes.get(id.get() - 1).map(|s| (s.warned_drawn, s.warned_undrawn))?,
        Some(None) => (ip.missing_fonts_omitted, ip.missing_fonts_omitted),
        None => (false, false),
    };
    if warned_undrawn && (warned_drawn || !has_outline) {
        return None;
    }
    let glyph = glyph_name_ref(font, code);
    if glyph.as_deref() == Some(b"space") {
        return None;
    }
    let drawn = has_outline && glyph.as_deref().is_some_and(|g| crate::read::type42::glyph_index(font, g) != 0);
    if if drawn { warned_drawn } else { warned_undrawn } {
        return None;
    }
    Some(substitute_id(ip, &stand_in).map_or(MissingFont::Untracked, |id| MissingFont::Tracked { id, drawn }))
}

/// Records a missing-font warning once per `(substitute, drawn)` outcome. The warnings are bounded by their own caps and
/// not charged to `Limits::memory`, so they can't end a conversion; past a cap, one warning says that some are left out.
fn record_missing_font(ip: &mut Interp, missing: MissingFont) {
    if let MissingFont::Tracked { id, drawn } = missing {
        let Some(sub) = ip.substitutes.get_mut(id.get() - 1) else { return };
        let flag = if drawn { &mut sub.warned_drawn } else { &mut sub.warned_undrawn };
        if std::mem::replace(flag, true) {
            return;
        }
        if ip.missing_font_warnings < MAX_MISSING_FONT_WARNINGS {
            ip.missing_font_warnings += 1;
            // Two names can have the same label (cut at the same length): number them, so their warnings differ.
            let number = if sub.same_label > 0 { format!(" ({})", sub.same_label + 1) } else { String::new() };
            let outcome = if drawn { "text is drawn in a stand-in font" } else { "text is not drawn" };
            ip.warnings.push(format!("the font {}{number} is not embedded: {outcome}", sub.label));
            return;
        }
    }
    if !std::mem::replace(&mut ip.missing_fonts_omitted, true) {
        ip.warnings.push("text is shown in more fonts that are not embedded: their warnings are left out".into());
    }
}

/// Records the missing-font outcomes staged on a path that was painted or clipped to.
pub(crate) fn record_missing_fonts(ip: &mut Interp, pending: &MissingFonts) {
    for missing in pending.oldest_first() {
        record_missing_font(ip, missing);
    }
}

/// A stand-in for a font the file doesn't carry: a Type 1 shell with StandardEncoding.
fn substitute(ip: &mut Interp, font_name: &[u8]) -> R<PDict> {
    if let Some(bytes) = ip.limits.fallback_font.and_then(|provider| provider(font_name))
        && let Some(d) = substitute_type42(ip, font_name, bytes)?
    {
        mark_stand_in(&d);
        add_fid(ip, &d);
        return Ok(d);
    }
    let d = PDict::new(12);
    d.put_name(b"FontName", Obj::lit(font_name));
    d.put_name(b"FontType", Obj::Int(1));
    d.put_name(b"FontMatrix", matrix_obj(&M([0.001, 0.0, 0.0, 0.001, 0.0, 0.0])));
    d.put_name(b"FontBBox", Obj::Array(PArr::new(vec![Obj::Int(0), Obj::Int(-200), Obj::Int(1000), Obj::Int(900)]), false));
    d.put_name(b"PaintType", Obj::Int(0));
    if let Some(enc) = ip.systemdict.get_name(b"StandardEncoding") {
        d.put_name(b"Encoding", enc);
    }
    d.put_name(b"CharStrings", Obj::Dict(PDict::new(1)));
    d.put_name(b"Private", Obj::Dict(PDict::new(1)));
    d.put_name(b"CraftPsSubstitute", Obj::Bool(true));
    mark_stand_in(&d);
    add_fid(ip, &d);
    Ok(d)
}

fn substitute_type42(ip: &mut Interp, font_name: &[u8], bytes: &[u8]) -> R<Option<PDict>> {
    use skrifa::MetadataProvider;

    let Ok(font) = skrifa::FontRef::new(bytes) else { return Ok(None) };
    let cmap = font.charmap();
    let charstrings = PDict::new(256);
    // A reencoded font may name any glyph in its bundled substitute, not only
    // StandardEncoding. Prefer the font's own names; cmap aliases also support
    // fonts whose post table deliberately omits glyph names.
    for (gid, glyph_name) in font.glyph_names().iter() {
        ip.charge(1)?;
        if glyph_name.is_synthesized() {
            continue;
        }
        let bytes = glyph_name.as_str().as_bytes();
        ip.alloc(bytes.len().saturating_add(128))?;
        charstrings.put(Obj::lit(bytes), Obj::Int(i64::from(gid.to_u32())));
    }
    for glyph_name in crate::read::encodings::standard().into_iter().chain(crate::read::encodings::iso_latin1()) {
        ip.charge(1)?;
        let key = Key::Name(name(glyph_name.as_bytes()));
        if charstrings.known(&key) {
            continue;
        }
        let Some(ch) = standard_glyph_char(glyph_name.as_bytes()) else { continue };
        let Some(gid) = cmap.map(ch) else { continue };
        ip.alloc(glyph_name.len().saturating_add(128))?;
        charstrings.put(Obj::lit(glyph_name.as_bytes()), Obj::Int(i64::from(gid.to_u32())));
    }
    ip.alloc(bytes.len().saturating_add(bytes.len() % 2))?;
    let mut sfnt = bytes.to_vec();
    if sfnt.len() % 2 == 1 {
        sfnt.push(0);
    }
    let d = PDict::new(12);
    d.put_name(b"FontName", Obj::lit(font_name));
    d.put_name(b"FontType", Obj::Int(42));
    // Type 42 outlines are emitted in normalized em units by `type42::glyph`, unlike the
    // 1000-unit CharStrings convention used by Type 1 fonts.
    d.put_name(b"FontMatrix", matrix_obj(&M([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])));
    d.put_name(b"FontBBox", Obj::Array(PArr::new(vec![Obj::Int(0), Obj::Int(-200), Obj::Int(1000), Obj::Int(900)]), false));
    d.put_name(b"PaintType", Obj::Int(0));
    if let Some(enc) = ip.systemdict.get_name(b"StandardEncoding") {
        d.put_name(b"Encoding", enc);
    }
    d.put_name(b"CharStrings", Obj::Dict(charstrings));
    d.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(PStr::new(sfnt), false)]), false));
    Ok(Some(d))
}

fn standard_glyph_char(name: &[u8]) -> Option<char> {
    if name.len() == 1 && name[0].is_ascii() {
        return Some(char::from(name[0]));
    }
    Some(match name {
        b"space" => ' ',
        b"exclam" => '!',
        b"quotedbl" => '"',
        b"numbersign" => '#',
        b"dollar" => '$',
        b"percent" => '%',
        b"ampersand" => '&',
        b"quoteright" => '’',
        b"parenleft" => '(',
        b"parenright" => ')',
        b"asterisk" => '*',
        b"plus" => '+',
        b"comma" => ',',
        b"hyphen" => '-',
        b"period" => '.',
        b"slash" => '/',
        b"colon" => ':',
        b"semicolon" => ';',
        b"less" => '<',
        b"equal" => '=',
        b"greater" => '>',
        b"question" => '?',
        b"at" => '@',
        b"bracketleft" => '[',
        b"backslash" => '\\',
        b"bracketright" => ']',
        b"asciicircum" => '^',
        b"underscore" => '_',
        b"quoteleft" => '‘',
        b"braceleft" => '{',
        b"bar" => '|',
        b"braceright" => '}',
        b"asciitilde" => '~',
        b"zero" => '0',
        b"one" => '1',
        b"two" => '2',
        b"three" => '3',
        b"four" => '4',
        b"five" => '5',
        b"six" => '6',
        b"seven" => '7',
        b"eight" => '8',
        b"nine" => '9',
        b"exclamdown" => '¡',
        b"cent" => '¢',
        b"sterling" => '£',
        b"fraction" => '⁄',
        b"yen" => '¥',
        b"florin" => 'ƒ',
        b"section" => '§',
        b"currency" => '¤',
        b"quotesingle" => '\'',
        b"quotedblleft" => '“',
        b"guillemotleft" => '«',
        b"guilsinglleft" => '‹',
        b"guilsinglright" => '›',
        b"fi" => '\u{fb01}',
        b"fl" => '\u{fb02}',
        b"endash" => '–',
        b"dagger" => '†',
        b"daggerdbl" => '‡',
        b"periodcentered" => '·',
        b"paragraph" => '¶',
        b"bullet" => '•',
        b"quotesinglbase" => '‚',
        b"quotedblbase" => '„',
        b"quotedblright" => '”',
        b"guillemotright" => '»',
        b"ellipsis" => '…',
        b"perthousand" => '‰',
        b"questiondown" => '¿',
        b"grave" => '`',
        b"acute" => '´',
        b"circumflex" => 'ˆ',
        b"tilde" => '˜',
        b"macron" => '¯',
        b"breve" => '˘',
        b"dotaccent" => '˙',
        b"dieresis" => '¨',
        b"ring" => '˚',
        b"cedilla" => '¸',
        b"hungarumlaut" => '˝',
        b"ogonek" => '˛',
        b"caron" => 'ˇ',
        b"emdash" => '—',
        b"AE" => 'Æ',
        b"ordfeminine" => 'ª',
        b"Lslash" => 'Ł',
        b"Oslash" => 'Ø',
        b"OE" => 'Œ',
        b"ordmasculine" => 'º',
        b"ae" => 'æ',
        b"dotlessi" => 'ı',
        b"lslash" => 'ł',
        b"oslash" => 'ø',
        b"oe" => 'œ',
        b"germandbls" => 'ß',
        _ => {
            return crate::read::encodings::iso_latin1()
                .iter()
                .enumerate()
                .skip(160)
                .find(|(_, glyph)| glyph.as_bytes() == name)
                .and_then(|(code, _)| char::from_u32(code as u32));
        }
    })
}

pub(crate) fn add_fid(ip: &mut Interp, d: &PDict) {
    if !d.known(&Key::Name(name(b"FID"))) {
        d.put_name(b"FID", Obj::FontId(ip.next_fid));
        ip.next_fid += 1;
    }
}

pub fn find_font(ip: &mut Interp, key: &Obj) -> R<PDict> {
    if let Some(Obj::Dict(d)) = ip.fontdir.get(&key.key()) {
        return Ok(d);
    }
    if let Some(Obj::Dict(fonts)) = ip.resources.get_name(b"Font")
        && let Some(Obj::Dict(d)) = fonts.get(&key.key())
    {
        return Ok(d);
    }
    // An embedded Type 1 program can leave its FontName dictionary active after eexec without
    // issuing definefont. Resolve that in-scope font before substituting a stand-in.
    let active =
        ip.d.iter()
            .rev()
            .find(|font| font.get_name(b"FontName").is_some_and(|n| n.key() == key.key()) && font.get_name(b"CharStrings").is_some())
            .cloned();
    if let Some(d) = active {
        add_fid(ip, &d);
        return Ok(d);
    }
    let n = crate::read::ops::basic::text_of(key);
    if let Some(d) = crate::read::composite::compose_by_name(ip, &n) {
        return Ok(d);
    }
    let d = substitute(ip, &n)?;
    ip.fontdir.put(key.clone(), Obj::Dict(d.clone()));
    Ok(d)
}

pub fn findfont(ip: &mut Interp) -> R {
    let k = ip.pop()?;
    let d = find_font(ip, &k)?;
    ip.push(Obj::Dict(d))
}

pub fn definefont(ip: &mut Interp) -> R {
    let d = ip.pop_dict()?;
    let k = ip.pop()?;
    add_fid(ip, &d);
    ip.fontdir.put(k, Obj::Dict(d.clone()));
    ip.push(Obj::Dict(d))
}

pub fn undefinefont(ip: &mut Interp) -> R {
    let k = ip.pop()?;
    ip.fontdir.remove(&k.key());
    Ok(())
}

/// A copy of a font dictionary with its FontMatrix replaced (and a new FID).
fn transformed(ip: &mut Interp, d: &PDict, m: &M) -> PDict {
    let copy = PDict::new(d.len() + 2);
    for (k, v) in d.entries() {
        copy.put(k, v);
    }
    if let Some(stand_in) = d.stand_in() {
        copy.set_stand_in(stand_in);
    }
    copy.put_name(b"FontMatrix", matrix_obj(&font_matrix(d).then(m)));
    copy.put_name(b"FID", Obj::FontId(ip.next_fid));
    ip.next_fid += 1;
    copy
}

pub fn scalefont(ip: &mut Interp) -> R {
    let s = ip.pop_num()?;
    let d = ip.pop_dict()?;
    let f = transformed(ip, &d, &M([s, 0.0, 0.0, s, 0.0, 0.0]));
    ip.push(Obj::Dict(f))
}

pub fn makefont(ip: &mut Interp) -> R {
    let m = ip.pop_matrix()?;
    let d = ip.pop_dict()?;
    let f = transformed(ip, &d, &m);
    ip.push(Obj::Dict(f))
}

pub fn setfont(ip: &mut Interp) -> R {
    let d = ip.pop_dict()?;
    ip.gs.font = Some(d);
    Ok(())
}

pub fn currentfont(ip: &mut Interp) -> R {
    let f = match ip.gs.font.clone() {
        Some(f) => f,
        None => find_font(ip, &Obj::lit(b"Courier"))?,
    };
    ip.push(Obj::Dict(f))
}

pub fn selectfont(ip: &mut Interp) -> R {
    let m = match ip.pop()? {
        Obj::Array(a, _) => crate::read::interp::matrix_of(&a)?,
        o => {
            let s = o.num().ok_or(PsErr::Ps("typecheck"))?;
            M([s, 0.0, 0.0, s, 0.0, 0.0])
        }
    };
    let k = ip.pop()?;
    let d = match k {
        Obj::Dict(d) => d,
        k => find_font(ip, &k)?,
    };
    let f = transformed(ip, &d, &m);
    ip.gs.font = Some(f);
    Ok(())
}

/// The glyph name for a character code through the font's Encoding, sharing its underlying bytes.
fn glyph_name_ref(font: &PDict, code: u8) -> Option<crate::read::obj::Name> {
    match font.get_name(b"Encoding") {
        Some(Obj::Array(a, _)) => match a.get(usize::from(code)) {
            Some(Obj::Name(n, _)) => Some(n),
            _ => None,
        },
        _ => None,
    }
}

/// The glyph name for a character code through the font's Encoding.
fn glyph_name(font: &PDict, code: u8) -> Vec<u8> {
    glyph_name_ref(font, code).map_or_else(|| b".notdef".to_vec(), |n| n.to_vec())
}

/// Unicode text represented by the simple font's selected glyph names. Unknown names have no
/// honest replacement text, so callers must omit ActualText rather than infer from input bytes.
fn actual_text(font: &PDict, bytes: &[u8]) -> Option<String> {
    bytes.iter().map(|code| standard_glyph_char(&glyph_name(font, *code)).map(|c| c.to_string())).collect()
}

/// A glyph's advance from the font's Metrics or CharStrings-free estimate, in glyph space.
fn estimated_width(font: &PDict, code: u8) -> (f64, f64) {
    let g = glyph_name(font, code);
    if let Some(Obj::Dict(m)) = font.get_name(b"Metrics")
        && let Some(v) = m.get(&Key::Name(name(&g)))
    {
        match v {
            Obj::Array(a, _) if a.len >= 2 => {
                let n: Vec<f64> = a.items().iter().filter_map(Obj::num).collect();
                // The last two numbers are the width (an entry without two numbers gives none).
                let w = n.len().checked_sub(2).and_then(|i| n.get(i)).copied().unwrap_or(0.0);
                return (w, n.last().copied().unwrap_or(0.0));
            }
            o => return (o.num().unwrap_or(0.0), 0.0),
        }
    }
    // An average glyph: half the em, as glyph space usually has 1000 units to it.
    let em = 1.0 / font_matrix(font).0[0].abs().max(1e-6);
    (if code == b' ' { 0.25 } else { 0.5 } * em, 0.0)
}

/// A Type 1 glyph of `font` (cached), None for fonts without charstrings.
fn outline(ip: &mut Interp, font: &PDict, code: u8) -> Option<std::rc::Rc<crate::read::type1::Glyph>> {
    if font.get_name(b"CraftPsSubstitute").is_some() {
        return None;
    }
    let fid = match font.get_name(b"FID") {
        Some(Obj::FontId(f)) => f,
        _ => 0,
    };
    let g = glyph_name(font, code);
    if let Some(hit) = ip.glyphs.get(&(fid, g.clone())) {
        return Some(hit.clone());
    }
    let glyph = if let Some((set, k)) = crate::read::composite::cff_of(ip, font) {
        let gid = match font.get_name(b"CharStrings") {
            Some(Obj::Dict(cs)) => cs.get(&Key::Name(name(&g))).and_then(|o| o.num()).map_or(0, |v| v as u32),
            _ => 0,
        };
        ip.made(set.glyph(k, gid)?)
    } else if font.get_name(b"FontType").and_then(|o| o.num()) == Some(42.0) {
        let face = crate::read::type42::face_by_fid(ip, font, fid)?;
        crate::read::type42::glyph(ip, &face, crate::read::type42::glyph_index(font, &g))?
    } else {
        let std = crate::read::encodings::standard();
        ip.made(crate::read::type1::glyph(font, &g, &std)?)
    };
    if ip.glyphs.len() < 100_000 {
        ip.glyphs.insert((fid, g), glyph.clone());
    }
    Some(glyph)
}

/// A CID's glyph in a CIDFont (cached by font and CID).
fn cid_outline(ip: &mut Interp, font: &PDict, cid: u32) -> Option<std::rc::Rc<crate::read::type1::Glyph>> {
    let fid = match font.get_name(b"FID") {
        Some(Obj::FontId(f)) => f,
        _ => 0,
    };
    let key = (fid, format!("\0cid{cid}").into_bytes());
    if let Some(hit) = ip.glyphs.get(&key) {
        return Some(hit.clone());
    }
    let g = crate::read::composite::cid_glyph(ip, font, cid)?;
    if ip.glyphs.len() < 100_000 {
        ip.glyphs.insert(key, g.clone());
    }
    Some(g)
}

/// Where a glyph at the current point lands: glyph space (through `fm`) → device space. `v`
/// moves the glyph's origin (vertical writing hangs a glyph from its vertical origin).
fn glyph_to_device(ip: &Interp, fm: &M, v: (f64, f64)) -> R<M> {
    let (x, y) = ip.gs.cur.ok_or(PsErr::Ps("nocurrentpoint"))?;
    let (ux, uy) = ip.gs.ctm.inv().ok_or(PsErr::Ps("undefinedresult"))?.apply(x, y);
    Ok(M([1.0, 0.0, 0.0, 1.0, -v.0, -v.1]).then(fm).then(&M([1.0, 0.0, 0.0, 1.0, ux, uy])).then(&ip.gs.ctm))
}

/// Run one Type 3 glyph at the current point: its advance in glyph space.
fn type3_glyph(ip: &mut Interp, font: &PDict, code: u8) -> R<(f64, f64)> {
    let (x, y) = ip.gs.cur.ok_or(PsErr::Ps("nocurrentpoint"))?;
    let fm = font_matrix(font);
    ip.gsave()?;
    let r = (|| -> R<(f64, f64)> {
        let (ux, uy) = ip.gs.ctm.inv().ok_or(PsErr::Ps("undefinedresult"))?.apply(x, y);
        ip.gs.ctm = fm.then(&M([1.0, 0.0, 0.0, 1.0, ux, uy]).then(&ip.gs.ctm));
        ip.gs.path.clear();
        ip.gs.path_missing_fonts.clear();
        ip.gs.cur = None;
        ip.gs.char_width = None;
        if let Some(bg) = font.get_name(b"BuildGlyph") {
            ip.push(Obj::Dict(font.clone()))?;
            ip.push(Obj::lit(&glyph_name(font, code)))?;
            ip.call(bg)?;
        } else if let Some(bc) = font.get_name(b"BuildChar") {
            ip.push(Obj::Dict(font.clone()))?;
            ip.push(Obj::Int(i64::from(code)))?;
            ip.call(bc)?;
        }
        Ok(ip.gs.char_width.unwrap_or((0.0, 0.0)))
    })();
    ip.grestore();
    r
}

/// What a glyph adds to (or, for `xshow`, replaces) its advance: given the code and its index.
type PerGlyph<'a> = dyn FnMut(&mut Interp, u32, usize) -> R<(f64, f64)> + 'a;

/// Fill a glyph's staged outline, then record the missing-font warning it calls for.
fn fill_glyph(ip: &mut Interp, path: &[crate::read::gstate::Seg], color: &crate::read::pdf::Paint, missing: Option<MissingFont>) -> R {
    ip.out.fill(&ip.gs.clip, path, false, color).map_err(PsErr::Fatal)?;
    if let Some(missing) = missing {
        record_missing_font(ip, missing);
    }
    Ok(())
}

/// Show (or, with `draw` false, measure) a string: the total advance in user space.
/// `per_char` gives each glyph's extra displacement (or, with `replace`, its whole advance).
fn show_glyphs(ip: &mut Interp, s: &[u8], draw: bool, replace: bool, per_char: &mut PerGlyph<'_>, text: Option<&str>) -> R<(f64, f64)> {
    let font = match ip.gs.font.clone() {
        Some(f) => f,
        None => return err("invalidfont"),
    };
    let vertical = crate::read::composite::vertical(ip, &font);
    // The list of glyphs is made first: at most one per byte.
    ip.alloc(s.len().saturating_mul(GLYPH_JOB_BYTES))?;
    let jobs: Vec<(u32, PDict, M, crate::read::composite::Key2)> = if font.get_name(b"FontType").and_then(|o| o.num()) == Some(0.0) {
        crate::read::composite::decode(ip, &font, s)?
    } else {
        let fm = font_matrix(&font);
        s.iter().map(|c| (u32::from(*c), font.clone(), fm, crate::read::composite::Key2::Code(*c))).collect()
    };
    // Glyph procedures can issue arbitrary paint and clip operations. The selected jobs, not
    // the composite font's family, determine whether this show can have a synthetic wrapper.
    let marked = text.filter(|_| !jobs.iter().any(|(_, leaf, _, _)| leaf.get_name(b"FontType").and_then(|v| v.num()) == Some(3.0)));
    if let Some(text) = marked {
        ip.out.begin_actual_text(text, &ip.gs.clip).map_err(PsErr::Fatal)?;
    }
    let mut total = (0.0, 0.0);
    let mut text_paths: Vec<(Vec<crate::read::gstate::Seg>, crate::read::pdf::Paint, Option<MissingFont>)> = Vec::new();
    let mut text_segments = 0usize;
    let result = (|| -> R<(f64, f64)> {
        for (i, (code, leaf, fm, key)) in jobs.into_iter().enumerate() {
            let type3 = leaf.get_name(b"FontType").and_then(|o| o.num()) == Some(3.0);
            let w = match key {
                crate::read::composite::Key2::Code(c) if type3 => {
                    // Type 3 glyph procedures paint immediately. Commit any earlier staged
                    // outlines first so their paint order remains the same as the input string.
                    let pending = std::mem::take(&mut text_paths);
                    if !ip.gs.nulldev {
                        for (path, color, missing) in pending {
                            fill_glyph(ip, &path, &color, missing)?;
                        }
                    }
                    ip.charge(GLYPH_STEPS)?;
                    if draw && ip.gs.cur.is_some() {
                        type3_glyph(ip, &leaf, c)?
                    } else {
                        let saved = ip.gs.nulldev;
                        ip.gs.nulldev = true;
                        if ip.gs.cur.is_none() {
                            ip.gs.cur = Some((0.0, 0.0));
                        }
                        let w = type3_glyph(ip, &leaf, c);
                        ip.gs.nulldev = saved;
                        w?
                    }
                }
                key => {
                    let cid = match key {
                        crate::read::composite::Key2::Cid(cid) => Some(cid),
                        crate::read::composite::Key2::Code(_) => None,
                    };
                    let g = match key {
                        crate::read::composite::Key2::Code(c) => outline(ip, &leaf, c),
                        crate::read::composite::Key2::Cid(cid) => cid_outline(ip, &leaf, cid),
                    };
                    // A font or glyph over the memory limit ends the run here; the font is not without the glyph.
                    ip.alloc(0)?;
                    // Empty outlines (usually spaces) still advance but need little work; their
                    // outline cache/decoder has already charged what it actually did.
                    ip.charge(if g.as_ref().is_some_and(|g| g.path.is_empty()) { 1 } else { GLYPH_STEPS })?;
                    // Vertical writing: the glyph hangs from its vertical origin and advances down.
                    let em = 1.0 / font_matrix(&leaf).0[3].abs().max(1e-9);
                    let vmetrics = match (vertical, &g) {
                        (true, Some(g)) => Some(crate::read::composite::vertical_metrics(&leaf, cid.unwrap_or(0), g.width.0, em)),
                        (true, None) => Some(crate::read::composite::vertical_metrics(&leaf, cid.unwrap_or(0), em, em)),
                        _ => None,
                    };
                    let origin = vmetrics.map_or((0.0, 0.0), |(_, v)| v);
                    let mut missing = key_code(code)
                        .filter(|_| draw && ip.gs.cur.is_some() && !ip.gs.nulldev)
                        .and_then(|c| missing_font_outcome(ip, &leaf, c, g.as_ref().is_some_and(|g| !g.path.is_empty())));
                    let w = match g {
                        Some(g) => {
                            if draw && !g.path.is_empty() && ip.gs.cur.is_some() {
                                ip.charge_path(g.path.len())?;
                                let m = glyph_to_device(ip, &fm, origin)?;
                                let path: Vec<crate::read::gstate::Seg> = g.path.iter().map(|s| s.map(&m)).collect();
                                if ip.charpath {
                                    if ip.gs.path.len().saturating_add(path.len()) > crate::read::gstate::MAX_PATH {
                                        return Err(PsErr::Fatal("PostScript (path limit)".into()));
                                    }
                                    ip.gs.path.extend(path);
                                } else {
                                    if text_segments.saturating_add(path.len()) > crate::read::gstate::MAX_PATH {
                                        return Err(PsErr::Fatal("PostScript (path limit)".into()));
                                    }
                                    text_segments += path.len();
                                    if matches!(ip.gs.space, crate::read::gstate::Space::Pattern) {
                                        // Pattern fills execute a cell program. Keep them on the normal
                                        // path until their deferred representation is prepared.
                                        crate::read::ops::gfx::fill_path(ip, &path, false)?;
                                    } else {
                                        let color = crate::read::ops::gfx::current_paint(ip)?;
                                        // Charge the fill work before staging it so completed glyphs
                                        // can still be committed if a later glyph hits the budget.
                                        ip.charge(path.len() as u64 / 4 + 1)?;
                                        text_paths.push((path, color, missing.take()));
                                    }
                                }
                            }
                            match (vmetrics, leaf.get_name(b"Metrics"), key_code(code)) {
                                (Some((w1, _)), _, _) => w1,
                                (None, Some(_), Some(c)) => estimated_width(&leaf, c),
                                _ => g.width,
                            }
                        }
                        None => match vmetrics {
                            Some((w1, _)) => w1,
                            None => estimated_width(&leaf, key_code(code).unwrap_or(0)),
                        },
                    };
                    if let Some(missing) = missing {
                        if ip.charpath {
                            ip.gs.path_missing_fonts.add(missing);
                        } else {
                            record_missing_font(ip, missing);
                        }
                    }
                    w
                }
            };
            let (wx, wy) = fm.delta(w.0, w.1);
            let (ex, ey) = per_char(ip, code, i)?;
            let (dx, dy) = if replace { (ex, ey) } else { (wx + ex, wy + ey) };
            total = (total.0 + dx, total.1 + dy);
            if draw && let Some((cx, cy)) = ip.gs.cur {
                let (ddx, ddy) = ip.gs.ctm.delta(dx, dy);
                ip.gs.cur = Some((cx + ddx, cy + ddy));
            }
        }
        Ok(total)
    })();
    let path_limit = matches!(&result, Err(PsErr::Fatal(message)) if message == "PostScript (path limit)");
    let paint_result = (|| {
        if (result.is_ok() || !path_limit) && !ip.gs.nulldev {
            for (path, color, missing) in text_paths {
                fill_glyph(ip, &path, &color, missing)?;
            }
        }
        Ok(())
    })();
    if marked.is_some() {
        ip.out.end_actual_text();
    }
    paint_result?;
    result
}

/// What showing one glyph costs, in steps (it takes about ten times a plain operator), and the
/// memory its place in the list of glyphs takes.
const GLYPH_STEPS: u64 = 10;
const GLYPH_JOB_BYTES: usize = 96;

fn key_code(code: u32) -> Option<u8> {
    u8::try_from(code).ok()
}

fn show_string(ip: &mut Interp, s: &[u8], draw: bool, per_char: &mut PerGlyph<'_>) -> R<(f64, f64)> {
    // Whitespace-only shows advance the text position but emit no painted glyphs; avoid bloating
    // the content stream with an empty semantic marked-content wrapper for them.
    let text = ip.gs.font.as_ref().and_then(|font| actual_text(font, s));
    let text = text.filter(|text| draw && !ip.charpath && text.chars().any(|c| !c.is_whitespace()));
    show_glyphs(ip, s, draw, false, per_char, text.as_deref())
}

pub fn show(ip: &mut Interp) -> R {
    let s = ip.pop_str()?.bytes();
    if ip.gs.cur.is_none() {
        return err("nocurrentpoint");
    }
    show_string(ip, &s, true, &mut |_, _, _| Ok((0.0, 0.0))).map(|_| ())
}

pub fn ashow(ip: &mut Interp) -> R {
    let s = ip.pop_str()?.bytes();
    let ay = ip.pop_num()?;
    let ax = ip.pop_num()?;
    show_string(ip, &s, true, &mut |_, _, _| Ok((ax, ay))).map(|_| ())
}

pub fn widthshow(ip: &mut Interp) -> R {
    let s = ip.pop_str()?.bytes();
    let ch = ip.pop_int()?;
    let cy = ip.pop_num()?;
    let cx = ip.pop_num()?;
    show_string(ip, &s, true, &mut |_, c, _| Ok(if i64::from(c) == ch { (cx, cy) } else { (0.0, 0.0) })).map(|_| ())
}

pub fn awidthshow(ip: &mut Interp) -> R {
    let s = ip.pop_str()?.bytes();
    let ay = ip.pop_num()?;
    let ax = ip.pop_num()?;
    let ch = ip.pop_int()?;
    let cy = ip.pop_num()?;
    let cx = ip.pop_num()?;
    show_string(ip, &s, true, &mut |_, c, _| Ok(if i64::from(c) == ch { (cx + ax, cy + ay) } else { (ax, ay) })).map(|_| ())
}

/// `xshow`, `yshow`, `xyshow`: explicit displacements replace the widths.
fn explicit_show(ip: &mut Interp, xs: bool, ys: bool) -> R {
    let disp: Vec<f64> = match ip.pop()? {
        Obj::Array(a, _) => a.items().iter().filter_map(Obj::num).collect(),
        // An encoded number string is rare in EPS: the glyphs' own widths then.
        Obj::Str(_, _) => Vec::new(),
        _ => return err("typecheck"),
    };
    let s = ip.pop_str()?.bytes();
    if ip.gs.cur.is_none() {
        return err("nocurrentpoint");
    }
    let step = if xs && ys { 2 } else { 1 };
    show_glyphs(
        ip,
        &s,
        true,
        true,
        &mut |_, _, i| {
            let d = |k: usize| disp.get(i * step + k).copied().unwrap_or(0.0);
            Ok(match (xs, ys) {
                (true, true) => (d(0), d(1)),
                (true, false) => (d(0), 0.0),
                _ => (0.0, d(0)),
            })
        },
        None,
    )
    .map(|_| ())
}

pub fn xshow(ip: &mut Interp) -> R {
    explicit_show(ip, true, false)
}

pub fn yshow(ip: &mut Interp) -> R {
    explicit_show(ip, false, true)
}

pub fn xyshow(ip: &mut Interp) -> R {
    explicit_show(ip, true, true)
}

pub fn kshow(ip: &mut Interp) -> R {
    let s = ip.pop_str()?.bytes();
    let proc = ip.pop()?;
    for (i, c) in s.iter().enumerate() {
        show_string(ip, &[*c], true, &mut |_, _, _| Ok((0.0, 0.0)))?;
        if let Some(next) = s.get(i + 1) {
            ip.push(Obj::Int(i64::from(*c)))?;
            ip.push(Obj::Int(i64::from(*next)))?;
            ip.call(proc.clone())?;
        }
    }
    Ok(())
}

pub fn cshow(ip: &mut Interp) -> R {
    let s = ip.pop_str()?.bytes();
    let proc = ip.pop()?;
    for c in s {
        let (wx, wy) = show_string(ip, &[c], false, &mut |_, _, _| Ok((0.0, 0.0)))?;
        ip.push(Obj::Int(i64::from(c)))?;
        ip.push(Obj::Real(wx))?;
        ip.push(Obj::Real(wy))?;
        ip.call(proc.clone())?;
    }
    Ok(())
}

pub fn glyphshow(ip: &mut Interp) -> R {
    let _ = ip.pop()?;
    // Advance by an average glyph.
    let font = ip.gs.font.clone().ok_or(PsErr::Ps("invalidfont"))?;
    let (wx, wy) = font_matrix(&font).delta(500.0, 0.0);
    if let Some((cx, cy)) = ip.gs.cur {
        let (dx, dy) = ip.gs.ctm.delta(wx, wy);
        ip.gs.cur = Some((cx + dx, cy + dy));
    }
    Ok(())
}

pub fn stringwidth(ip: &mut Interp) -> R {
    let s = ip.pop_str()?.bytes();
    let (wx, wy) = show_string(ip, &s, false, &mut |_, _, _| Ok((0.0, 0.0)))?;
    ip.push(Obj::Real(wx))?;
    ip.push(Obj::Real(wy))
}

pub fn charpath(ip: &mut Interp) -> R {
    let _stroke = ip.pop_bool()?;
    let s = ip.pop_str()?.bytes();
    let saved = ip.charpath;
    ip.charpath = true;
    let cur = ip.gs.cur;
    let r = show_string(ip, &s, true, &mut |_, _, _| Ok((0.0, 0.0)));
    ip.charpath = saved;
    // The path ends at the advanced point.
    if let (Some(p), Ok(_)) = (ip.gs.cur, &r) {
        ip.gs.path.push(crate::read::gstate::Seg::Move(p.0, p.1));
        ip.gs.start = Some(p);
    }
    let _ = cur;
    r.map(|_| ())
}

pub fn setcharwidth(ip: &mut Interp) -> R {
    let wy = ip.pop_num()?;
    let wx = ip.pop_num()?;
    ip.gs.char_width = Some((wx, wy));
    Ok(())
}

pub fn setcachedevice(ip: &mut Interp) -> R {
    for _ in 0..4 {
        ip.pop_num()?;
    }
    setcharwidth(ip)
}

/// `w0x w0y llx lly urx ury w1x w1y vx vy setcachedevice2`: the mode-0 width counts.
pub fn setcachedevice2(ip: &mut Interp) -> R {
    for _ in 0..8 {
        ip.pop_num()?;
    }
    setcharwidth(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_encoding_glyph_names_have_unicode_text() {
        assert_eq!(standard_glyph_char(b"emdash"), Some('—'));
        assert_eq!(standard_glyph_char(b"fi"), Some('\u{fb01}'));
        assert_eq!(standard_glyph_char(b"sterling"), Some('£'));
        assert_eq!(standard_glyph_char(b"quoteleft"), Some('‘'));
        assert_eq!(standard_glyph_char(b"quoteright"), Some('’'));
        assert_eq!(standard_glyph_char(b"unmapped.custom"), None);
        assert_eq!(standard_glyph_char(b"eacute"), Some('é'));
        assert_eq!(standard_glyph_char(b"Adieresis"), Some('Ä'));
        assert_eq!(standard_glyph_char(b"space"), Some(' '));
    }
    /// A tiny generated SFNT directory with named glyphs, not a copied font asset.
    fn named_font() -> Vec<u8> {
        let maxp = [0, 0, 0x50, 0, 0, 3];
        let mut post = vec![0u8; 32];
        post[..4].copy_from_slice(&[0, 2, 0, 0]);
        post.extend_from_slice(&[0, 3, 0, 0, 1, 2, 1, 3]);
        for n in [b"eacute".as_slice(), b"custom.accent"] {
            post.push(n.len() as u8);
            post.extend_from_slice(n);
        }
        let mut data = vec![0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0];
        for (tag, offset, len) in [(b"maxp", 44u32, maxp.len()), (b"post", 52u32, post.len())] {
            data.extend_from_slice(tag);
            data.extend_from_slice(&0u32.to_be_bytes());
            data.extend_from_slice(&offset.to_be_bytes());
            data.extend_from_slice(&(len as u32).to_be_bytes());
        }
        data.extend_from_slice(&maxp);
        data.resize(52, 0);
        data.extend_from_slice(&post);
        data
    }

    /// A simple font and a CIDFont with the same TrueType data, and other sizes of them, draw one glyph.
    #[test]
    fn a_truetype_glyph_that_fonts_share_is_paid_for_once() {
        use craft_font_instructions::test_support::{INSTRUCTED_FAMILY, MOVED_GLYPH, stroke_font};
        let mut ip = Interp::new(vec![], (0.0, 0.0), Default::default());
        let data = stroke_font(INSTRUCTED_FAMILY);
        let mut draw = |cid: bool| {
            let font = PDict::new(6);
            font.put_name(b"FontType", Obj::Int(42));
            font.put_name(b"CIDFontType", Obj::Int(2));
            font.put_name(b"sfnts", Obj::Array(PArr::new(vec![Obj::Str(PStr::new(data.clone()), false)]), false));
            font.put_name(b"Encoding", Obj::Array(PArr::new(vec![Obj::lit(b"A")]), false));
            let names = PDict::new(1);
            names.put_name(b"A", Obj::Int(i64::from(MOVED_GLYPH)));
            font.put_name(b"CharStrings", Obj::Dict(names));
            add_fid(&mut ip, &font);
            let memory = ip.memory;
            let glyph = if cid { cid_outline(&mut ip, &font, MOVED_GLYPH) } else { outline(&mut ip, &font, 0) };
            (glyph.expect("the font has the glyph"), ip.memory - memory)
        };
        let (first, memory) = draw(false);
        assert!(memory >= data.len() + first.path.len() * crate::read::interp::SEG_BYTES, "the font and the path: {memory}");
        for (cid, kept) in [(false, crate::read::type42::KEPT_FID_BYTES), (true, 0)] {
            let (glyph, memory) = draw(cid);
            assert!(std::rc::Rc::ptr_eq(&glyph, &first));
            assert_eq!(memory, kept, "at most the FID was kept, CIDFont: {cid}");
        }
    }

    #[test]
    fn substitute_resolves_reencoded_names_and_charges_budget() -> Result<(), String> {
        let bytes = named_font();
        let mut ip = Interp::new(vec![], (0.0, 0.0), Default::default());
        let font = substitute_type42(&mut ip, b"Fallback", &bytes).map_err(|e| format!("{e:?}"))?.ok_or("fixture font rejected")?;
        assert_eq!(crate::read::type42::glyph_index(&font, b"eacute"), 1);
        assert_eq!(crate::read::type42::glyph_index(&font, b"custom.accent"), 2);
        assert_eq!(crate::read::type42::glyph_index(&font, b"unknown"), 0);
        let mut limited = Interp::new(vec![], (0.0, 0.0), crate::read::Limits { steps: 0, ..Default::default() });
        assert!(substitute_type42(&mut limited, b"Fallback", &bytes).is_err());
        Ok(())
    }
}
