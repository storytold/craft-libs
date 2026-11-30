//! QR code shapes (`SpQR`). The shape stores its content as a payload object (`payl`), never its
//! modules: the content is turned into the text the code carries, encoded at error correction
//! level L (raised to the highest level that fits the same version, with the mask chosen by
//! penalty score), and the modules fill the node box edge to edge with no quiet zone, stretched
//! when the box is not square.

use std::rc::Rc;

use chrono::{NaiveDate, NaiveTime};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment};

use crate::model::{Path, Point, Reader, SubPath};
use crate::stream::{ObjId, Tag, Value};

/// The most bytes of content read: the digit capacity of the largest code at level L. Content
/// the encoder cannot fit is drawn as the shape's bounding ellipse with a warning.
const MAX_TEXT_BYTES: usize = 7089;

/// The most outline points kept in the QR cache of one read.
pub(crate) const MAX_CACHED_POINTS: usize = 1 << 22;

/// The most outline points traced on QR cache misses in one import, embedded documents included.
pub(crate) const MAX_TRACE_POINTS: usize = 1 << 24;

/// Slots of a contact's telephone numbers, one per telephone type.
const PHONE_SLOTS: usize = 13;

/// Slots of a contact's addresses, one per address type.
const ADDRESS_SLOTS: usize = 6;

/// The slot of a contact's home address.
const ADDRESS_HOME: usize = 4;

/// The slot of a contact's work address.
const ADDRESS_WORK: usize = 5;

/// Address parts in `ADR` order (RFC 6350, section 6.3.1): post office box, extended address,
/// street, locality, region, postal code, country.
const ADDRESS_PARTS: [&[u8; 4]; 7] = [b"poad", b"exad", b"adds", b"cits", b"regs", b"poss", b"cous"];

/// A code's size in modules and its closed module outlines in module units (x, y from the top
/// left), the number of their points, and an optional warning for each shape with that content.
pub(crate) type Traced = (u32, Rc<Vec<Vec<(u32, u32)>>>, usize, Option<&'static str>);

/// Outline of the QR code shape `shape` in the node box `b` = (x0, y0, x1, y1): one closed
/// subpath per edge loop of the dark modules (outer edges and holes), to be filled even-odd.
pub(crate) fn outline(r: &mut Reader, shape: ObjId, [x0, y0, x1, y1]: [f64; 4]) -> Result<Path, &'static str> {
    const UNREADABLE: &str = "a QR code whose content could not be read (imported as its bounding ellipse)";
    const TRACE_LIMIT: &str = "QR codes past the outline trace limit (imported as their bounding ellipses)";
    // Keyed by the object that holds the content, so shapes that share one payload object build
    // its text and encode it once.
    let key = source(r, shape).ok_or(UNREADABLE)?;
    let (size, loops, points, warning): Traced = match r.qr_loops.get(&key) {
        Some(cached) => cached.clone().ok_or(UNREADABLE)?,
        None => {
            if r.budget.qr_trace_points == 0 {
                return Err(TRACE_LIMIT);
            }
            let entry = content(r, shape).and_then(|(text, warning)| {
                let code = if text.is_ascii() {
                    QrCode::encode_text(&text, QrCodeEcc::Low)
                } else {
                    QrCode::encode_segments(&[QrSegment::make_eci(26), QrSegment::make_bytes(text.as_bytes())], QrCodeEcc::Low)
                }
                .ok()?;
                let size = u32::try_from(code.size()).ok()?;
                let loops = trace(&code, size);
                let points = loops.iter().map(Vec::len).sum();
                Some((size, Rc::new(loops), points, warning))
            });
            let points = entry.as_ref().map_or(0, |&(_, _, points, _)| points);
            let remaining = r.budget.qr_trace_points;
            r.budget.qr_trace_points = remaining.saturating_sub(points);
            if points > remaining {
                return Err(TRACE_LIMIT);
            }
            // An outline that does not fit under the cache limit empties the cache first, so
            // outlines that no layer keeps cannot pile up and the newest content is still reused.
            if points > MAX_CACHED_POINTS.saturating_sub(r.qr_cached_points) {
                r.qr_loops.clear();
                r.qr_cached_points = 0;
            }
            if points <= MAX_CACHED_POINTS {
                r.qr_cached_points += points;
                r.qr_loops.insert(key, entry.clone());
            }
            entry.ok_or(UNREADABLE)?
        }
    };
    let (sx, sy) = ((x1 - x0) / f64::from(size), (y1 - y0) / f64::from(size));
    let at = |(x, y): (u32, u32)| Point { x: x0 + sx * f64::from(x), y: y0 + sy * f64::from(y) };
    let far = at((size, size));
    if !far.x.is_finite() || !far.y.is_finite() {
        r.warn("a parametric shape too large to compute (imported as its box)");
        return Ok(Path { subpaths: vec![crate::shapes::rectangle(x0, y0, x1, y1)] });
    }
    if r.budget.spend(points).is_err() {
        if let Some(charge) = r.mask_charge.as_mut() {
            charge.refused = true;
            charge.refused_points += points;
        }
        return Ok(Path::default());
    }
    if let Some(charge) = r.mask_charge.as_mut() {
        charge.paid += points;
    }
    if let Some(warning) = warning {
        r.warn(warning);
    }
    #[cfg(test)]
    {
        r.qr_paths_built += 1;
    }
    let subpaths = loops
        .iter()
        .filter_map(|lp| {
            let (first, rest) = lp.split_first()?;
            Some(SubPath { start: at(*first), segments: rest.iter().map(|&p| [at(p); 3]).collect(), closed: true })
        })
        .collect();
    Ok(Path { subpaths })
}

/// Text built up to [`MAX_TEXT_BYTES`] bytes; a push that would pass the limit returns `None`.
struct Bounded(String);

impl Bounded {
    fn push_str(&mut self, value: &str) -> Option<()> {
        if value.len() > MAX_TEXT_BYTES.saturating_sub(self.0.len()) {
            return None;
        }
        self.0.push_str(value);
        Some(())
    }

    fn push(&mut self, value: char) -> Option<()> {
        self.push_str(value.encode_utf8(&mut [0; 4]))
    }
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

/// The text a QR code shape carries and its optional omission warning, built from its payload
/// object; `None` without a payload or for a payload of a kind this reader does not know.
fn content(r: &Reader, shape: ObjId) -> Option<(String, Option<&'static str>)> {
    let s = r.s;
    let p = source(r, shape)?;
    if p == shape {
        let Some(Value::Str(text)) = last(r, shape, b"Payl") else { return None };
        return (text.len() <= MAX_TEXT_BYTES).then(|| (text.clone(), None));
    }
    let f = |tag: &[u8; 4]| s.str(p, tag).unwrap_or_default();
    let class = s.class(p)?;
    let bounded = |value: &str| (value.len() <= MAX_TEXT_BYTES).then(|| value.to_owned());
    let mut warning = None;
    let out = match &class.0.to_be_bytes() {
        b"QRTX" => bounded(f(b"text"))?,
        b"QRUR" => escape_url(trim(f(b"url ")))?,
        // A `tel` URI (RFC 3966, section 3).
        b"QRPH" => format!("tel:{}", tel(f(b"numb"))?),
        // An `sms` URI with an optional `body` field (RFC 5724, section 2.2).
        // Local numbers use the ZXing barcode contents form, which includes `sms:12345`:
        // https://github.com/zxing/zxing/wiki/Barcode-Contents#smsmmsfacetime .
        b"QRSM" => {
            let mut out = format!("sms:{}", tel(f(b"numb"))?);
            if !f(b"mesg").is_empty() {
                encode_sms(&mut out, f(b"mesg"))?;
            }
            out
        }
        b"QREM" => mailto(f)?,
        // A click-to-chat link: the number in digits only and the message in `text`
        // (https://faq.whatsapp.com/5913398998672934).
        b"QRWA" => {
            let mut out = Bounded(String::from("https://wa.me/"));
            for digit in f(b"numb")
                .chars()
                .take_while(|c| c.is_ascii_digit() || matches!(*c, ' ' | '\t' | '+' | '-' | '.' | '(' | ')'))
                .filter(char::is_ascii_digit)
            {
                out.push(digit)?;
            }
            if !f(b"mesg").is_empty() {
                encode_query(&mut out.0, "?text=", f(b"mesg"))?;
            }
            out.0
        }
        // A `facetime` URL with a phone number or an email address
        // (https://developer.apple.com/library/archive/featuredarticles/iPhoneURLScheme_Reference/FacetimeLinks/FacetimeLinks.html).
        b"QRFT" => {
            let mut out = Bounded(String::from("facetime:"));
            out.push_str(trim(f(b"reci")))?;
            out.0
        }
        // A `geo` URI (RFC 5870, section 3.3): latitude, longitude and an optional altitude. Its
        // numbers take no `+` sign.
        b"QRLO" => {
            fn unsigned(v: &str) -> &str {
                let v = trim(v);
                v.strip_prefix('+').unwrap_or(v)
            }
            coordinates(f(b"lat "), f(b"long"), (!trim(f(b"hite")).is_empty()).then(|| f(b"hite")))?;
            let mut out = Bounded(String::from("geo:"));
            out.push_str(unsigned(f(b"lat ")))?;
            out.push(',')?;
            out.push_str(unsigned(f(b"long")))?;
            if !trim(f(b"hite")).is_empty() {
                out.push(',')?;
                out.push_str(unsigned(f(b"hite")))?;
            }
            out.0
        }
        // The `WIFI:` network form of the ZXing barcode contents conventions
        // (https://github.com/zxing/zxing/wiki/Barcode-Contents#wi-fi-network-config-android-ios-11):
        // `\`, `;`, `,`, `"` and `:` are escaped with a backslash, and `T` and `H` are left out
        // when there is no encryption type or the network is not hidden.
        b"QRWF" => {
            // Encryption: 0 none, 1 WEP, 2 WPA (the default).
            let security = match s.enumeration(p, b"encr").map_or(2, |(id, _)| id) {
                0 => "",
                1 => "T:WEP;",
                2 => "T:WPA;",
                _ => return None,
            };
            let mut out = Bounded(String::new());
            out.push_str(&format!("WIFI:{security}S:{};", backslash(f(b"ssid"), b"\\;,\":")?))?;
            if !f(b"pass").is_empty() {
                out.push_str(&format!("P:{};", backslash(f(b"pass"), b"\\;,\":")?))?;
            }
            if s.bool(p, b"hddn") == Some(true) {
                out.push_str("H:true;")?;
            }
            out.push(';')?;
            out.0
        }
        b"QREV" => event(r, p, &mut warning)?,
        b"QRCA" => vcard(r, p, &mut warning)?,
        b"QRDM" => {
            // A data merge field shows its preview value; without one, the field's name.
            let preview = f(b"pvvl");
            if preview.is_empty() {
                bounded(f(b"dfld"))?
            } else {
                let value = trim(preview);
                let starts = |prefix: &[u8]| value.as_bytes().get(..prefix.len()).is_some_and(|b| b.eq_ignore_ascii_case(prefix));
                if starts(b"http://") || starts(b"https://") { escape_url(value)? } else { bounded(value)? }
            }
        }
        _ => return None,
    };
    (out.len() <= MAX_TEXT_BYTES).then_some((out, warning))
}

/// Serializes a `mailto` URI with `subject` and `body` header fields (RFC 6068, section 2).
fn mailto<'a>(f: impl Fn(&[u8; 4]) -> &'a str) -> Option<String> {
    let mut out = String::from("mailto:");
    let (mut quoted, mut escaped) = (false, false);
    let addresses = trim(f(b"addr")).split(|c| {
        if escaped {
            escaped = false;
        } else if quoted && c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else {
            return c == ',' && !quoted;
        }
        false
    });
    for (i, address) in addresses.enumerate() {
        let address = trim(address);
        let (local, domain) = address.rsplit_once('@').map_or((address, None), |(local, domain)| (local, Some(domain)));
        percent(&mut out, if i == 0 { "" } else { "," }, local, |b| b.is_ascii_alphanumeric() || b"-._~!$'()*+:".contains(&b))?;
        if let Some(domain) = domain {
            percent(&mut out, "@", domain, |b| b.is_ascii_alphanumeric() || b"-._~!$'()*+:".contains(&b))?;
        }
    }
    let (subject, body) = (f(b"subj"), f(b"body"));
    if !subject.is_empty() {
        encode_query(&mut out, "?subject=", subject)?;
    }
    if !body.is_empty() {
        let mut normalized = Bounded(String::new());
        let mut chars = body.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\r' if chars.peek() == Some(&'\n') => {}
                '\r' | '\n' => normalized.push_str("\r\n")?,
                _ => normalized.push(c)?,
            }
        }
        encode_query(&mut out, if subject.is_empty() { "?body=" } else { "&body=" }, &normalized.0)?;
    }
    Some(out)
}

/// An event (`VEVENT`, RFC 5545, section 3.6.1) from a `QREV` payload, with CR LF line ends
/// (section 3.1). The crate writes the component alone, without the `VCALENDAR` object around it,
/// and only the properties that have a value: `SUMMARY` (section 3.8.1.12), `LOCATION` (3.8.1.7),
/// `URL` (3.8.4.6) and `DESCRIPTION` (3.8.1.5), then `DTSTART` (3.8.2.4) and `DTEND` (3.8.2.2)
/// from the stored start and end. A `VEVENT` outside a calendar with a `METHOD` needs `DTSTART`
/// (section 3.6.1), so an event whose start is not an RFC 5545 date or date-time is `None`; an end
/// in another form or not later than the start is left out with a warning.
fn event(r: &Reader, p: ObjId, warning: &mut Option<&'static str>) -> Option<String> {
    let s = r.s;
    let f = |tag: &[u8; 4]| s.str(p, tag).unwrap_or_default();
    let start = ical_time(trim(f(b"stim")))?;
    let mut out = Bounded(String::new());
    out.push_str("BEGIN:VEVENT\r\n")?;
    for (key, tag) in [("SUMMARY:", b"name"), ("LOCATION:", b"loca"), ("URL:", b"url ")] {
        let value = trim(f(tag));
        if !value.is_empty() {
            out.push_str(key)?;
            if key == "URL:" {
                out.push_str(&escape_url(value)?)?;
            } else {
                event_text_into(&mut out, value)?;
            }
            out.push_str("\r\n")?;
        }
    }
    if !f(b"desc").is_empty() {
        out.push_str("DESCRIPTION:")?;
        event_text_into(&mut out, f(b"desc"))?;
        out.push_str("\r\n")?;
    }
    // RFC 5545, section 3.8.2.2 requires the same value type and a later end. The crate
    // also requires matching UTC or floating forms (section 3.3.5).
    let end =
        ical_time(trim(f(b"etim"))).filter(|&(value, date)| date == start.1 && value.ends_with('Z') == start.0.ends_with('Z') && value > start.0);
    if !f(b"etim").is_empty() && end.is_none() {
        *warning = Some("event QR codes with an invalid end (imported without the end)");
    }
    for (key, (value, date)) in [("DTSTART", Some(start)), ("DTEND", end)].into_iter().filter_map(|(k, t)| Some((k, t?))) {
        out.push_str(key)?;
        out.push_str(if date { ";VALUE=DATE:" } else { ":" })?;
        out.push_str(value)?;
        out.push_str("\r\n")?;
    }
    out.push_str("END:VEVENT\r\n")?;
    Some(out.0)
}

/// `Some` when the stored contact fields together fit in [`MAX_TEXT_BYTES`], checked before any
/// of them is trimmed, escaped or copied, and the name parts that make up the required `FN` hold
/// no control characters other than tabs, carriage returns and line feeds.
fn vcard_fields_fit(r: &Reader, p: ObjId) -> Option<()> {
    let s = r.s;
    for tag in [b"pref", b"fnam", b"lnam", b"suff"] {
        if s.str(p, tag).unwrap_or_default().bytes().any(|b| b.is_ascii_control() && !matches!(b, b'\t' | b'\r' | b'\n')) {
            return None;
        }
    }
    let mut remaining = MAX_TEXT_BYTES;
    for tag in [b"pref", b"fnam", b"lnam", b"suff", b"mail", b"webs", b"comp", b"jobt", b"tzon", b"revn", b"lang", b"bday", b"uid0", b"geo0", b"note"]
    {
        remaining = remaining.checked_sub(s.str(p, tag).unwrap_or_default().len())?;
    }
    for (tag, slots) in std::iter::once((b"fons", PHONE_SLOTS)).chain(ADDRESS_PARTS.iter().map(|tag| (*tag, ADDRESS_SLOTS))) {
        if let Some(Value::Array(values)) = s.field(p, tag) {
            for value in values.iter().take(slots) {
                if let Value::Str(value) = value {
                    remaining = remaining.checked_sub(value.len())?;
                }
            }
        }
    }
    Some(())
}

/// A contact card (vCard 4.0, RFC 6350) from a `QRCA` payload, with CR LF line ends (section 3.2).
/// The crate does not fold long lines, which section 3.2 recommends but does not require.
fn vcard(r: &Reader, p: ObjId, warning: &mut Option<&'static str>) -> Option<String> {
    const OMITTED: &str = "contact QR codes with properties that could not be written (imported without them)";
    let s = r.s;
    vcard_fields_fit(r, p)?;
    let f = |tag: &[u8; 4]| trim(s.str(p, tag).unwrap_or_default());
    let slot = |tag: &[u8; 4], i: usize| match s.field(p, tag) {
        Some(Value::Array(a)) => match a.get(i) {
            Some(Value::Str(v)) => trim(v),
            _ => "",
        },
        _ => "",
    };
    // BEGIN and END (section 6.1.1) and VERSION (section 6.7.9).
    let mut out = Bounded(String::new());
    out.push_str("BEGIN:VCARD\r\nVERSION:4.0\r\n")?;
    let mut line = |key: &str, value: &str| {
        if value.bytes().any(|b| b.is_ascii_control() && b != b'\t') || (key == "REV:" && !vcard_timestamp(value)) {
            *warning = Some(OMITTED);
            return Some(());
        }
        out.push_str(key)?;
        out.push_str(value)?;
        out.push_str("\r\n")
    };

    // FN (section 6.2.1) is the name parts joined with spaces; N (section 6.2.2) is family name,
    // given name, additional names, prefix and suffix.
    let names = [f(b"pref"), f(b"fnam"), f(b"lnam"), f(b"suff")].map(|name| name.trim_matches([' ', '\t', '\r', '\n']));
    let [prefix, given, family, suffix] = names;
    line("FN:", &text(&names.iter().filter(|n| !n.is_empty()).copied().collect::<Vec<_>>().join(" "))?)?;
    line("N:", &format!("{};{};;{};{}", text(family)?, text(given)?, text(prefix)?, text(suffix)?))?;

    // TEL (section 6.4.1), as a text value, one line for each number.
    for i in 0..PHONE_SLOTS {
        if !slot(b"fons", i).is_empty() {
            line("TEL:", &text(slot(b"fons", i))?)?;
        }
    }
    // EMAIL (6.4.2), URL (6.7.8), ORG (6.6.4) and TITLE (6.6.1).
    for (key, tag) in [("EMAIL:", b"mail"), ("URL:", b"webs"), ("ORG:", b"comp"), ("TITLE:", b"jobt")] {
        if !f(tag).is_empty() {
            line(key, &if key == "URL:" { escape_url(f(tag))? } else { text(f(tag))? })?;
        }
    }

    // ADR (section 6.3.1), one line for each address. RFC 6350 defines the TYPE parameter values
    // `home` and `work` (section 5.6); the addresses in the other slots carry no type.
    for i in 0..ADDRESS_SLOTS {
        if ADDRESS_PARTS.iter().all(|tag| slot(tag, i).is_empty()) {
            continue;
        }
        let key = match i {
            ADDRESS_HOME => "ADR;TYPE=home:",
            ADDRESS_WORK => "ADR;TYPE=work:",
            _ => "ADR:",
        };
        line(key, &ADDRESS_PARTS.iter().map(|tag| text(slot(tag, i))).collect::<Option<Vec<_>>>()?.join(";"))?;
    }

    // TZ (6.5.1) and LANG (6.4.4) use the stored values; REV (6.7.4) uses basic date and time forms.
    for (key, tag) in [("TZ:", b"tzon"), ("REV:", b"revn"), ("LANG:", b"lang")] {
        if !f(tag).is_empty() {
            let value = f(tag);
            let value = if key == "REV:" { vcard_time(value) } else { value.to_owned() };
            line(key, &value)?;
        }
    }
    // BDAY (6.2.5) uses basic date and time forms.
    let bday = f(b"bday");
    if !bday.is_empty() {
        line("BDAY:", &vcard_time(bday))?;
    }
    // UID (section 6.7.6) is a URI by default; the crate writes the stored identifier as text.
    if !f(b"uid0").is_empty() {
        line("UID;VALUE=text:", &text(f(b"uid0"))?)?;
    }
    // GEO (section 6.5.2) is a `geo` URI; a stored `latitude;longitude` pair becomes one, its
    // numbers without a `+` (RFC 5870, section 3.3).
    let geo = f(b"geo0");
    if !geo.is_empty() && !vcard_geo(&mut out, geo)? {
        *warning = Some(OMITTED);
    }
    // NOTE (section 6.7.2), with its line breaks at the start and end kept.
    let note = s.str(p, b"note").unwrap_or_default();
    if !note.is_empty() {
        if note.bytes().any(|b| b.is_ascii_control() && !matches!(b, b'\t' | b'\r' | b'\n')) {
            *warning = Some(OMITTED);
        } else {
            out.push_str("NOTE:")?;
            text_into(&mut out, note)?;
            out.push_str("\r\n")?;
        }
    }
    out.push_str("END:VCARD\r\n")?;
    Some(out.0)
}

fn vcard_geo(out: &mut Bounded, geo: &str) -> Option<bool> {
    if geo.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
        return Some(false);
    }
    let prefixed = geo.as_bytes().get(..4).is_some_and(|b| b.eq_ignore_ascii_case(b"geo:"));
    let value = if prefixed { geo[4..].split(';').next()? } else { geo };
    let mut numbers = value.split(if prefixed { &[','][..] } else { &[';', ','][..] });
    let latitude = numbers.next().unwrap_or_default();
    let longitude = numbers.next().unwrap_or_default();
    let altitude = numbers.next();
    if numbers.next().is_some() {
        return Some(false);
    }
    if coordinates(latitude, longitude, altitude).is_none() {
        return Some(false);
    }
    out.push_str("GEO:")?;
    if prefixed {
        out.push_str(geo)?;
    } else {
        out.push_str("geo:")?;
        let mut numbers = geo.split([';', ',']);
        for i in 0..3 {
            let Some(number) = numbers.next() else { break };
            if i > 0 {
                out.push(',')?;
            }
            let number = trim(number);
            out.push_str(number.strip_prefix('+').unwrap_or(number))?;
        }
    }
    out.push_str("\r\n")?;
    Some(true)
}

fn coordinates(latitude: &str, longitude: &str, altitude: Option<&str>) -> Option<()> {
    let (latitude, longitude, altitude) = (trim(latitude), trim(longitude), altitude.map(trim));
    if [Some(latitude), Some(longitude), altitude].into_iter().flatten().any(|value| value.len() > MAX_TEXT_BYTES || value.contains(['e', 'E'])) {
        return None;
    }
    let latitude: f64 = latitude.parse().ok()?;
    let longitude: f64 = longitude.parse().ok()?;
    if !latitude.is_finite() || !(-90.0..=90.0).contains(&latitude) || !longitude.is_finite() || !(-180.0..=180.0).contains(&longitude) {
        return None;
    }
    if let Some(altitude) = altitude {
        let altitude: f64 = altitude.parse().ok()?;
        if !altitude.is_finite() {
            return None;
        }
    }
    Some(())
}

/// A vCard 4.0 date or timestamp in basic form (RFC 6350, sections 4.3.1, 4.3.4 and 4.3.5): a
/// stored `YYYY-MM-DD`, or `YYYY-MM-DDTHH:MM:SS` with no zone, `Z` or a numeric offset, without
/// its `-` and `:` separators and any fractional seconds. The `--MM-DD` form becomes `--MMDD`.
/// Any other value is written as stored.
fn vcard_time(value: &str) -> String {
    let b = value.as_bytes();
    if let [b'-', b'-', m1, m2, b'-', d1, d2] = b
        && [m1, m2, d1, d2].iter().all(|c| c.is_ascii_digit())
    {
        return format!("--{}{}", &value[2..4], &value[5..7]);
    }
    let date = b.get(..10).is_some_and(|date| {
        date.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
    });
    let time = b.get(10..19).is_some_and(|time| {
        time.iter().enumerate().all(|(i, c)| match i {
            0 => *c == b'T',
            3 | 6 => *c == b':',
            _ => c.is_ascii_digit(),
        })
    });
    let zone = b.get(19..).map_or(19, |suffix| {
        if matches!(suffix.first(), Some(b'.' | b',')) { 20 + suffix[1..].iter().take_while(|c| c.is_ascii_digit()).count() } else { 19 }
    });
    let suffix = (zone == 19 || zone > 20)
        && b.get(zone..).is_some_and(|suffix| match suffix {
            [] | [b'Z'] => true,
            [b'+' | b'-', h1, h2] => h1.is_ascii_digit() && h2.is_ascii_digit(),
            [b'+' | b'-', h1, h2, m1, m2] | [b'+' | b'-', h1, h2, b':', m1, m2] => [h1, h2, m1, m2].iter().all(|c| c.is_ascii_digit()),
            _ => false,
        });
    if date && (b.len() == 10 || (time && suffix)) {
        value.chars().enumerate().filter_map(|(i, c)| (!(c == ':' || (c == '-' && i < 10) || (19..zone).contains(&i))).then_some(c)).collect()
    } else {
        value.to_owned()
    }
}

/// Whether `value` is a basic vCard 4.0 timestamp (RFC 6350, section 4.3.5): a valid date, `T`, a
/// valid time, then no zone, `Z` or a numeric offset.
fn vcard_timestamp(value: &str) -> bool {
    let b = value.as_bytes();
    if !b.get(..15).is_some_and(|stamp| stamp.iter().enumerate().all(|(i, c)| if i == 8 { *c == b'T' } else { c.is_ascii_digit() })) {
        return false;
    }
    if NaiveDate::parse_from_str(&value[..8], "%Y%m%d").is_err() || &b[9..11] > b"23" || &b[11..13] > b"59" || &b[13..15] > b"60" {
        return false;
    }
    match &b[15..] {
        [] | [b'Z'] => true,
        [b'+' | b'-', h1, h2] => h1.is_ascii_digit() && h2.is_ascii_digit() && [*h1, *h2] <= *b"23",
        [b'+' | b'-', h1, h2, m1, m2] => [h1, h2, m1, m2].iter().all(|c| c.is_ascii_digit()) && [*h1, *h2] <= *b"23" && [*m1, *m2] <= *b"59",
        _ => false,
    }
}

/// A text value as RFC 5545 (section 3.3.11) and RFC 6350 (section 3.4) write it: a backslash
/// before each `\`, `;` and `,`, and each line break (CR LF, LF or CR) as `\n`.
fn text(v: &str) -> Option<String> {
    let mut out = Bounded(String::new());
    text_into(&mut out, v)?;
    Some(out.0)
}

fn text_into(out: &mut Bounded, v: &str) -> Option<()> {
    text_chars_into(out, v.chars(), false)
}

fn event_text_into(out: &mut Bounded, v: &str) -> Option<()> {
    if v.len() > MAX_TEXT_BYTES {
        return None;
    }
    text_chars_into(out, v.chars(), true)
}

fn text_chars_into(out: &mut Bounded, chars: impl Iterator<Item = char>, remove_controls: bool) -> Option<()> {
    let mut chars = chars.peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' | ';' | ',' => {
                out.push('\\')?;
                out.push(c)?;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' | '\n' => out.push_str("\\n")?,
            c if remove_controls && c.is_ascii_control() && c != '\t' => {}
            _ => out.push(c)?,
        }
    }
    Some(())
}

/// A telephone number for a `tel` or `sms` URI: the number without its spaces and tabs, which the
/// `tel` URI syntax (RFC 3966, section 3) does not allow. Everything else stays, parameters such as
/// `;ext=` included.
fn tel(v: &str) -> Option<String> {
    let mut out = Bounded(String::new());
    for c in trim(v).chars().filter(|c| !matches!(c, ' ' | '\t')) {
        out.push(c)?;
    }
    Some(out.0)
}

/// An `sms` URI field value (RFC 5724, section 2.2): bytes other than the unreserved characters
/// (letters, digits and `-._~`) become `%XX`.
fn encode_sms(out: &mut String, v: &str) -> Option<()> {
    percent(out, "?body=", v, |b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

/// A date or date-time value as RFC 5545 writes it: `YYYYMMDD` (DATE, section 3.3.4), or
/// `YYYYMMDDTHHMMSS` with an optional `Z` (DATE-TIME, section 3.3.5).
fn ical_time(v: &str) -> Option<(&str, bool)> {
    let b = v.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let date = match b.len() {
        8 if digits(0..8) => true,
        15 | 16 if digits(0..8) && b[8] == b'T' && digits(9..15) && (b.len() == 15 || b[15] == b'Z') => false,
        _ => return None,
    };
    // RFC 5545, sections 3.3.4 and 3.3.5 require valid calendar dates and clock fields;
    // section 3.3.12 allows second 60 for a leap second.
    let number = |range: std::ops::Range<usize>| b[range].iter().fold(0u32, |n, &digit| n * 10 + u32::from(digit - b'0'));
    NaiveDate::from_ymd_opt(i32::try_from(number(0..4)).ok()?, number(4..6), number(6..8))?;
    if !date {
        let (hour, minute, second) = (number(9..11), number(11..13), number(13..15));
        if second == 60 && v.ends_with('Z') && (hour != 23 || minute != 59) {
            return None;
        }
        NaiveTime::from_hms_opt(hour, minute, if second == 60 { 59 } else { second })?;
    }
    Some((v, date))
}

/// `v` without leading or trailing spaces, tabs and line feeds (other white space stays).
fn trim(v: &str) -> &str {
    v.trim_matches([' ', '\t', '\n'])
}

/// `v` with a backslash before each of `special`.
fn backslash(v: &str, special: &[u8]) -> Option<String> {
    let mut out = Bounded(String::new());
    for c in v.chars() {
        if c.is_ascii() && special.contains(&(c as u8)) {
            out.push('\\')?;
        }
        out.push(c)?;
    }
    Some(out.0)
}

/// A query field value as RFC 6068 (section 2) writes `hfvalue`: bytes other than the unreserved
/// characters (letters, digits and `-._~`) and `!$'()*+,;:@` become `%XX`.
fn encode_query(out: &mut String, prefix: &str, v: &str) -> Option<()> {
    percent(out, prefix, v, |b| b.is_ascii_alphanumeric() || b"-._~!$'()*+,;:@".contains(&b))
}

/// A URL as the code carries it: a backslash becomes `/`; letters, digits, `!#$&'()*+,-./:;=?@[]_~`
/// and a `%` that starts a two-digit hex escape stay; every other byte becomes `%XX`.
fn escape_url(v: &str) -> Option<String> {
    let b = v.as_bytes();
    let mut out = Bounded(String::new());
    for (i, &c) in b.iter().enumerate() {
        let escape_start = c == b'%' && b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
        if c == b'\\' {
            out.push('/')?;
        } else if c.is_ascii_alphanumeric() || b"!#$&'()*+,-./:;=?@[]_~".contains(&c) || escape_start {
            out.push(char::from(c))?;
        } else {
            out.push_str(&format!("%{c:02X}"))?;
        }
    }
    Some(out.0)
}

/// Appends a query field within [`MAX_TEXT_BYTES`], including the existing output and prefix.
/// RFC 3986, section 2.1 defines `%XX` escapes; section 2.5 describes UTF-8 encoding.
/// Each character's bytes are appended together. `None` means the entire field did not fit.
fn percent(out: &mut String, prefix: &str, v: &str, keep: impl Fn(u8) -> bool) -> Option<()> {
    if prefix.len() > MAX_TEXT_BYTES.saturating_sub(out.len()) {
        return None;
    }
    out.push_str(prefix);
    for c in v.chars() {
        let mut buf = [0; 4];
        let bytes = c.encode_utf8(&mut buf).as_bytes();
        let len: usize = bytes.iter().map(|&b| if keep(b) { 1 } else { 3 }).sum();
        if len > MAX_TEXT_BYTES.saturating_sub(out.len()) {
            return None;
        }
        for &b in bytes {
            if keep(b) {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    Some(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Affine;
    use crate::synth::{self, F, Method, tag};
    use crate::{Archive, Error, Limits, stream};

    #[test]
    fn coordinates_reject_oversized_text_before_parsing() {
        let oversized = "0".repeat(MAX_TEXT_BYTES + 1);
        for (latitude, longitude, altitude) in
            [(oversized.as_str(), "0", None), ("0", oversized.as_str(), None), ("0", "0", Some(oversized.as_str()))]
        {
            assert_eq!(coordinates(latitude, longitude, altitude), None);
        }
        let at_limit = "0".repeat(MAX_TEXT_BYTES);
        assert_eq!(coordinates(&at_limit, &at_limit, Some(&at_limit)), Some(()));
        let padded = format!("{}0{}", " ".repeat(MAX_TEXT_BYTES), "\t".repeat(MAX_TEXT_BYTES));
        assert_eq!(coordinates(&padded, &padded, Some(&padded)), Some(()));
    }

    #[test]
    fn refused_mask_outlines_do_not_warn_about_omitted_properties() -> Result<(), Error> {
        for (class, fields, warning) in [
            (
                b"QRCA",
                vec![(tag(b"geo0"), F::Str("91;0".to_owned()))],
                "contact QR codes with properties that could not be written (imported without them)",
            ),
            (
                b"QREV",
                vec![(tag(b"stim"), F::Str("20300102".to_owned())), (tag(b"etim"), F::Str("20300101".to_owned()))],
                "event QR codes with an invalid end (imported without the end)",
            ),
        ] {
            let data = synth::stream(&[(
                tag(b"DocR"),
                F::Def(1, vec![tag(b"SpQR")], vec![(tag(b"payl"), F::Def(2, vec![tag(class), tag(b"QRPL")], fields))]),
            )]);
            let bytes = synth::container(&[("doc.dat", &data, Method::Zlib)], None);
            let mut archive = Archive::open(&bytes, Limits::default())?;
            let s = stream::parse(&data)?;
            let shape = s.objects.iter().position(|object| object.class == tag(b"SpQR")).ok_or(Error::Malformed("test QR shape"))?;
            let mut r = Reader::new(&s, &mut archive, Affine::IDENTITY, 0);
            let work = r.budget.work;
            r.mask_charge = Some(Default::default());
            r.budget.work = 0;
            let path = outline(&mut r, shape, [0.0, 0.0, 10.0, 20.0]).map_err(Error::Malformed)?;
            assert!(path.subpaths.is_empty());
            assert_eq!(r.qr_paths_built, 0);
            assert!(r.warnings.is_empty(), "{:?}", r.warnings);
            r.mask_charge = Some(Default::default());
            r.budget.work = work;
            let path = outline(&mut r, shape, [0.0, 0.0, 10.0, 20.0]).map_err(Error::Malformed)?;
            assert!(!path.subpaths.is_empty());
            assert_eq!(r.qr_paths_built, 1);
            assert_eq!(r.warnings.get(warning), Some(&1));
            r.warnings.clear();
            r.mask_charge = Some(Default::default());
            r.budget.work = 0;
            let path = outline(&mut r, shape, [0.0, 0.0, 10.0, 20.0]).map_err(Error::Malformed)?;
            assert!(path.subpaths.is_empty());
            assert_eq!(r.qr_paths_built, 1);
            assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        }
        Ok(())
    }
}
