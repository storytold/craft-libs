//! QR code shapes (`SpQR`). The shape stores its content as a payload object (`payl`), never its
//! modules: the content is turned into the text the code carries, encoded at error correction
//! level L (raised to the highest level that fits the same version, with the mask chosen by
//! penalty score), and the modules fill the node box edge to edge with no quiet zone, stretched
//! when the box is not square.

use std::rc::Rc;

use qrcodegen::{QrCode, QrCodeEcc};

use crate::model::{Path, Point, Reader, SubPath};
use crate::stream::{ObjId, Tag, Value};

/// The most bytes of text encoded; longer text is cut at the last character boundary before it.
/// It is the byte capacity of the largest code at level L, so every cut text fits.
const MAX_TEXT_BYTES: usize = 2953;

/// Slots of a contact's telephone numbers, one per telephone type.
const PHONE_SLOTS: usize = 13;

/// Address types, by slot (`ADR` parameter values).
const ADDRESS_TYPES: [&str; 6] = ["DOM", "INT", "POSTAL", "PARCEL", "HOME", "WORK"];

/// Address parts in `ADR` order: post office box, extended address, street, locality, region,
/// postal code, country.
const ADDRESS_PARTS: [&[u8; 4]; 7] = [b"poad", b"exad", b"adds", b"cits", b"regs", b"poss", b"cous"];

/// A code's size in modules and its closed module outlines in module units (x, y from the top
/// left), kept for every further shape with the same content.
pub(crate) type Traced = (u32, Rc<Vec<Vec<(u32, u32)>>>);

/// Outline of the QR code shape `shape` in the node box `b` = (x0, y0, x1, y1): one closed
/// subpath per edge loop of the dark modules (outer edges and holes), to be filled even-odd.
pub(crate) fn outline(r: &mut Reader, shape: ObjId, [x0, y0, x1, y1]: [f64; 4]) -> Option<Path> {
    // Keyed by the object that holds the content, so shapes that share one payload object build
    // its text and encode it once.
    let key = source(r, shape)?;
    let (size, loops): Traced = match r.qr_loops.get(&key) {
        Some(cached) => cached.clone(),
        None => {
            let text = content(r, shape)?;
            let code = QrCode::encode_text(cut(&text), QrCodeEcc::Low).ok()?;
            let size = u32::try_from(code.size()).ok()?;
            let entry = (size, Rc::new(trace(&code, size)));
            r.qr_loops.insert(key, entry.clone());
            entry
        }
    };
    let (sx, sy) = ((x1 - x0) / f64::from(size), (y1 - y0) / f64::from(size));
    let at = |(x, y): (u32, u32)| Point { x: x0 + sx * f64::from(x), y: y0 + sy * f64::from(y) };
    let subpaths = loops
        .iter()
        .filter_map(|lp| {
            let (first, rest) = lp.split_first()?;
            Some(SubPath { start: at(*first), segments: rest.iter().map(|&p| [at(p); 3]).collect(), closed: true })
        })
        .collect();
    Some(Path { subpaths })
}

/// `text`, or its longest start of at most [`MAX_TEXT_BYTES`] bytes that ends on a character.
fn cut(text: &str) -> &str {
    let mut end = text.len().min(MAX_TEXT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The shape's last value of a field: a shape changed from one kind to another keeps a stale
/// first block.
fn last<'a>(r: &'a Reader, shape: ObjId, tag: &[u8; 4]) -> Option<&'a Value> {
    r.s.object(shape)?.get_last(Tag::of(tag))
}

/// The object that holds a QR code shape's content: the shape itself for the plain text older
/// documents store in `Payl`, otherwise its payload object (`payl`).
fn source(r: &Reader, shape: ObjId) -> Option<ObjId> {
    match (last(r, shape, b"Payl"), last(r, shape, b"payl")) {
        (Some(Value::Str(_)), _) => Some(shape),
        (_, Some(Value::Obj(Some(p)))) => Some(*p),
        _ => None,
    }
}

/// The text a QR code shape carries, built from its payload object; `None` without a payload or
/// for a payload of a kind this reader does not know.
fn content(r: &Reader, shape: ObjId) -> Option<String> {
    let s = r.s;
    let p = source(r, shape)?;
    if p == shape {
        let Some(Value::Str(text)) = last(r, shape, b"Payl") else { return None };
        return Some(text.clone());
    }
    let f = |tag: &[u8; 4]| s.str(p, tag).unwrap_or_default();
    let class = s.class(p)?;
    Some(match &class.0.to_be_bytes() {
        b"QRTX" => f(b"text").to_owned(),
        b"QRUR" => escape_url(trim(f(b"url "))),
        b"QRPH" => format!("TEL:{}", trim(f(b"numb"))),
        b"QRSM" => {
            let mut out = format!("SMSTO:{}", trim(f(b"numb")));
            if !f(b"mesg").is_empty() {
                out.push(':');
                out.push_str(f(b"mesg"));
            }
            out
        }
        b"QREM" => {
            let mut out = format!("mailto:{}", f(b"addr"));
            let (subject, body) = (f(b"subj"), f(b"body"));
            if !subject.is_empty() {
                out.push_str("?subject=");
                out.push_str(&encode_query(subject));
            }
            if !body.is_empty() {
                out.push_str(if subject.is_empty() { "?body=" } else { "&body=" });
                out.push_str(&encode_query(body));
            }
            out
        }
        b"QRWA" => {
            let mut out = format!("https://wa.me/{}", f(b"numb"));
            if !f(b"mesg").is_empty() {
                out.push_str("?text=");
                out.push_str(&encode_query(f(b"mesg")));
            }
            out
        }
        b"QRFT" => format!("FACETIME:{}", trim(f(b"reci"))),
        b"QRLO" => {
            fn unsigned(v: &str) -> &str {
                v.strip_prefix('+').unwrap_or(v)
            }
            let mut out = format!("GEO:{},{}", unsigned(f(b"lat ")), unsigned(f(b"long")));
            if !f(b"hite").is_empty() {
                out.push(',');
                out.push_str(f(b"hite"));
            }
            out
        }
        b"QRWF" => {
            // Encryption: 0 none, 1 WEP, 2 WPA (the default); any other value writes no type.
            let security = match s.enumeration(p, b"encr").map_or(2, |(id, _)| id) {
                0 => ";",
                1 => "WEP;",
                2 => "WPA;",
                _ => "",
            };
            let mut out = format!("WIFI:S:{};T:{security}", backslash(f(b"ssid"), b";,.\\"));
            if !f(b"pass").is_empty() {
                out.push_str(&format!("P:{};", backslash(f(b"pass"), b";,.\\")));
            }
            out.push_str(if s.bool(p, b"hddn") == Some(true) { "H:true;;" } else { "H:false;;" });
            out
        }
        // An event's code carries this fixed start line, whatever times the payload stores.
        b"QREV" => format!(
            "BEGIN:VEVENT\r\nSUMMARY:{}\r\nLOCATION:{}\r\nURL:{}\r\nDESCRIPTION:{}\r\nDTSTART;TZID=Africa/Abidjan:20240424T204211Z\r\nEND:VEVENT",
            f(b"name"),
            f(b"loca"),
            f(b"url "),
            f(b"desc")
        ),
        b"QRCA" => vcard(r, p),
        b"QRDM" => {
            // A data merge field shows its preview value; without one, the field's name.
            let preview = f(b"pvvl");
            if preview.is_empty() {
                f(b"dfld").to_owned()
            } else {
                let value = trim(preview);
                let starts = |prefix: &[u8]| value.as_bytes().get(..prefix.len()).is_some_and(|b| b.eq_ignore_ascii_case(prefix));
                if starts(b"http://") || starts(b"https://") { escape_url(value) } else { value.to_owned() }
            }
        }
        _ => return None,
    })
}

/// A contact card (vCard 3.0) from a `QRCA` payload.
fn vcard(r: &Reader, p: ObjId) -> String {
    let s = r.s;
    let f = |tag: &[u8; 4]| s.str(p, tag).unwrap_or_default();
    let slot = |tag: &[u8; 4], i: usize| match s.field(p, tag) {
        Some(Value::Array(a)) => match a.get(i) {
            Some(Value::Str(v)) => v.as_str(),
            _ => "",
        },
        _ => "",
    };
    let mut out = String::from("BEGIN:VCARD\r\nVERSION:3.0\r\n");
    let mut line = |key: &str, value: &str| {
        out.push_str(key);
        out.push_str(value);
        out.push_str("\r\n");
    };

    let first = backslash(f(b"fnam"), b";,.\\");
    let last = backslash(f(b"lnam"), b";,.\\");
    let names = [trim(f(b"pref")), trim(&first), trim(&last), trim(f(b"suff"))];
    line("FN:", &names.iter().filter(|n| !n.is_empty()).copied().collect::<Vec<_>>().join(" "));
    let n = format!("{last};{first};;{};{}", backslash(f(b"pref"), b";,.\\"), backslash(f(b"suff"), b";,.\\"));
    line("N:", &n);

    // A number goes in only when it is the one number, in the voice slot; a card with numbers in
    // other slots carries none.
    if (0..PHONE_SLOTS).all(|i| (i == 3) != slot(b"fons", i).is_empty()) {
        let number = trim(slot(b"fons", 3));
        if !number.is_empty() {
            line("TEL:", number);
        }
    }
    for (key, tag) in [("EMAIL:", b"mail"), ("URL:", b"webs"), ("ORG:", b"comp"), ("TITLE:", b"jobt")] {
        let value = trim(f(tag));
        if !value.is_empty() {
            line(key, &if key == "URL:" { escape_url(value) } else { value.to_owned() });
        }
    }

    let has = |i: usize| ADDRESS_PARTS.iter().any(|tag| !slot(tag, i).is_empty());
    let address = |i: usize| ADDRESS_PARTS.iter().map(|tag| backslash(slot(tag, i), b";\\")).collect::<Vec<_>>().join(";");
    if (0..5).all(|i| !has(i)) && has(5) {
        line("ADR:", &address(5));
    } else {
        for (i, kind) in ADDRESS_TYPES.iter().enumerate() {
            if has(i) {
                // The shape's own code writes the type after a colon, not as a `;` parameter.
                line(&format!("ADR:TYPE={kind}:"), &address(i));
            }
        }
    }

    for (key, tag) in [("TZ:", b"tzon"), ("REV:", b"revn"), ("LANG:", b"lang"), ("UID:", b"uid0"), ("BDAY:", b"bday"), ("GEO:", b"geo0")] {
        if !f(tag).is_empty() {
            line(key, f(tag));
        }
    }
    if !f(b"note").is_empty() {
        line("NOTE:", &f(b"note").replace("\r\n", "\\n").replace('\n', "\\n"));
    }
    out.push_str("END:VCARD");
    out
}

/// `v` without leading or trailing spaces, tabs and line feeds (other white space stays).
fn trim(v: &str) -> &str {
    v.trim_matches([' ', '\t', '\n'])
}

/// `v` with a backslash before each of `special`.
fn backslash(v: &str, special: &[u8]) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        if c.is_ascii() && special.contains(&(c as u8)) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A query parameter value: bytes other than letters, digits and `!$&'()*+,-./:;=?@_~` become
/// `%XX`. A `&` stays as it is, as in the shape's own code.
fn encode_query(v: &str) -> String {
    percent(v.as_bytes(), |b| b.is_ascii_alphanumeric() || b"!$&'()*+,-./:;=?@_~".contains(&b))
}

/// A URL as the code carries it: a backslash becomes `/`; letters, digits, `!#$&'()*+,-./:;=?@[]_~`
/// and a `%` that starts a two-digit hex escape stay; every other byte becomes `%XX`. Escaping
/// stops once the output holds [`MAX_TEXT_BYTES`] bytes, so the cut text is the same.
fn escape_url(v: &str) -> String {
    let b = v.as_bytes();
    let mut out = String::with_capacity(b.len().min(MAX_TEXT_BYTES + 2));
    for (i, &c) in b.iter().enumerate() {
        if out.len() >= MAX_TEXT_BYTES {
            break;
        }
        let escape_start = c == b'%' && b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
        if c == b'\\' {
            out.push('/');
        } else if c.is_ascii_alphanumeric() || b"!#$&'()*+,-./:;=?@[]_~".contains(&c) || escape_start {
            out.push(char::from(c));
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

/// `b` with each byte that `keep` rejects written as `%XX`, up to [`MAX_TEXT_BYTES`] bytes of
/// output.
fn percent(b: &[u8], keep: impl Fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(b.len().min(MAX_TEXT_BYTES + 2));
    for &c in b {
        if out.len() >= MAX_TEXT_BYTES {
            break;
        }
        if keep(c) {
            out.push(char::from(c));
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

/// The closed loops along the edges between dark and light modules (the code's border counts as
/// light), each a list of its corners. Every edge runs with its dark module on the right, so outer
/// edges go clockwise and holes counter-clockwise.
fn trace(code: &QrCode, size: u32) -> Vec<Vec<(u32, u32)>> {
    let n = size as i32;
    let dark = |x: i32, y: i32| x >= 0 && y >= 0 && x < n && y < n && code.get_module(x, y);
    let stride = size as usize + 1;
    let vertex = |x: u32, y: u32| y as usize * stride + x as usize;
    // Up to two edges leave a corner (two where dark modules meet only at that corner).
    let mut out_edges: Vec<[Option<(u32, u32)>; 2]> = vec![[None, None]; stride * stride];
    let mut add = |from: (u32, u32), to: (u32, u32)| {
        let slots = &mut out_edges[vertex(from.0, from.1)];
        if slots[0].is_none() {
            slots[0] = Some(to);
        } else {
            slots[1] = Some(to);
        }
    };
    for y in 0..n {
        for x in 0..n {
            if !dark(x, y) {
                continue;
            }
            let (ux, uy) = (x as u32, y as u32);
            if !dark(x, y - 1) {
                add((ux, uy), (ux + 1, uy));
            }
            if !dark(x + 1, y) {
                add((ux + 1, uy), (ux + 1, uy + 1));
            }
            if !dark(x, y + 1) {
                add((ux + 1, uy + 1), (ux, uy + 1));
            }
            if !dark(x - 1, y) {
                add((ux, uy + 1), (ux, uy));
            }
        }
    }
    let mut loops = Vec::new();
    for start in 0..out_edges.len() {
        while let Some(first) = take(&mut out_edges[start]) {
            let origin = ((start % stride) as u32, (start / stride) as u32);
            let mut corners = vec![origin];
            let (mut prev, mut at) = (origin, first);
            while at != origin {
                let Some(next) = take(&mut out_edges[vertex(at.0, at.1)]) else { break };
                // Keep only the corners, where a horizontal edge meets a vertical one.
                if (prev.1 == at.1) != (at.1 == next.1) {
                    corners.push(at);
                }
                (prev, at) = (at, next);
            }
            loops.push(corners);
        }
    }
    loops
}

fn take(slots: &mut [Option<(u32, u32)>; 2]) -> Option<(u32, u32)> {
    slots[0].take().or_else(|| slots[1].take())
}
