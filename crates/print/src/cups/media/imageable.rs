//! Measured unprintable edges for a specific stock. PPD coordinates are PostScript points
//! from the lower left. IPP media collection sizes and margins are hundredths of a millimetre.
use super::{MAX_MEDIA, POINTS_PER_MM, Reader, media_entry, valid_size};
use craft_plist::Value;

/// The selected CUPS stock's left, bottom, right and top unprintable margins in points.
/// Supply its driver key and unrotated width and height in points. Returns zeroes for a
/// confirmed borderless form and None for unavailable, conflicting or mismatched geometry.
/// This performs driver discovery and belongs on a worker thread.
#[cfg(unix)]
pub fn paper_margins(printer: &str, media_key: &str, width_pt: f64, height_pt: f64) -> Option<[f64; 4]> {
    use super::{Destination, catalog_queue, destination_path, media_keyword, selected_scheduler, system_ppd_directory};
    if !media_keyword(media_key) || !valid_size(width_pt, height_pt) {
        return None;
    }
    let queue = catalog_queue(printer)?;
    let server = selected_scheduler()?;
    let size = [width_pt, height_pt];
    if system_ppd_directory(&server)
        && let Some(ppd) = crate::local_ppd(queue)
        && let Some(margins) = ppd_margins(&ppd, media_key, size)
    {
        return Some(margins);
    }
    let dest = Destination { name: queue.into(), is_class: false };
    let path = destination_path(&dest).ok()?;
    if let Some(edges) = ipp_records(&server, &dest, &path).and_then(|records| database_margins(&records, media_key, size)) {
        return Some(edges);
    }

    // Some schedulers omit the keys for every media-col entry, including borderless stock.
    // Ask the selected local scheduler for that queue’s own driver under the caller’s access.
    // A redirect, denied read, missing driver or unknown form leaves its margins unmeasured.
    let ppd = scheduler_ppd(&server, &path)?;
    ppd_margins(&ppd, media_key, size)
}

#[cfg(unix)]
fn scheduler_ppd(server: &super::Server, path: &str) -> Option<String> {
    use super::{DISCOVERY_TIMEOUT, Server};
    use crate::cups::{DeadlineReader, connect, read_reply};
    use std::{io::Write, time::Instant};

    match server {
        Server::Unix(_) => {}
        Server::Tcp(addr) if addr.ip().is_loopback() => {}
        _ => return None,
    }
    let mut socket = connect(server).ok()?;
    let mut stream = DeadlineReader { stream: &mut socket, end: Instant::now() + DISCOVERY_TIMEOUT, now: &Instant::now };
    write!(stream, "GET {path}.ppd HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", server.authority()).ok()?;
    stream.flush().ok()?;
    let bytes = read_reply(&mut stream).ok()?;
    bytes.starts_with(b"*PPD-Adobe:").then(|| crate::ppd_text(&bytes))
}

#[cfg(unix)]
fn ipp_records(server: &super::Server, dest: &super::Destination, path: &str) -> Option<Vec<Value>> {
    use super::{Server, printer_attributes};

    match server {
        Server::Unix(_) => binary_database(&printer_attributes(server, path, &["media-col-database"]).ok()?),
        Server::Tcp(addr) if addr.ip().is_loopback() => {
            binary_database(&printer_attributes(server, path, &["media-col-database"]).ok()?)
        }
        _ => {
            let request = "{\n OPERATION Get-Printer-Attributes\n GROUP operation-attributes-tag\n ATTR charset attributes-charset utf-8\n ATTR language attributes-natural-language en\n ATTR uri printer-uri $uri\n ATTR name requesting-user-name $user\n ATTR keyword requested-attributes media-col-database\n STATUS successful-ok\n}\n";
            let (output, status) = super::tool::query(std::path::Path::new("ipptool"), server, dest, request)?;
            if !status.success() {
                return None;
            }
            let response = craft_plist::parse_xml(&output).ok()?;
            let [test] = response.get("Tests")?.as_array()? else { return None };
            if test.get("Successful") != Some(&Value::Bool(true)) {
                return None;
            }
            let mut records = Vec::new();
            for db in test.get("ResponseAttributes")?.as_array()?.iter().filter_map(|g| g.get("media-col-database")) {
                let forms = db.as_array().unwrap_or_else(|| std::slice::from_ref(db));
                if forms.len() > MAX_MEDIA.saturating_sub(records.len()) {
                    return None;
                }
                records.extend_from_slice(forms);
            }
            Some(records)
        }
    }
}

fn same_sheet(actual: [f64; 2], wanted: [f64; 2]) -> bool {
    valid_size(actual[0], actual[1]) && actual.into_iter().zip(wanted).all(|(a, b)| (a - b).abs() <= 0.75)
}

fn measured(size: [f64; 2], margins: [f64; 4]) -> Option<[f64; 4]> {
    (margins.iter().all(|n| n.is_finite() && *n >= 0.0) && margins[0] + margins[2] < size[0] && margins[1] + margins[3] < size[1]).then_some(margins)
}

fn ppd_margins(ppd: &str, key: &str, wanted: [f64; 2]) -> Option<[f64; 4]> {
    let values = |name| {
        let mut lines = ppd.lines().filter_map(|line| media_entry(line, name)).filter(|(k, _, _)| k.eq_ignore_ascii_case(key));
        let (_, _, value) = lines.next()?;
        if lines.next().is_some() {
            return None;
        }
        value.trim_matches('"').split_whitespace().map(|n| n.parse::<f64>().ok()).collect::<Option<Vec<_>>>()
    };
    let size: [f64; 2] = values("PaperDimension")?.try_into().ok()?;
    let [x0, y0, x1, y1]: [f64; 4] = values("ImageableArea")?.try_into().ok()?;
    if !same_sheet(size, wanted) || ![x0, y0, x1, y1].iter().all(|n| n.is_finite()) {
        return None;
    }
    // Borderless drivers may extend the printable region beyond the physical paper.
    measured(size, [x0.max(0.0), y0.max(0.0), (size[0] - x1).max(0.0), (size[1] - y1).max(0.0)])
}

fn field<'a>(dict: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Dict(items) = dict else { return None };
    let mut matching = items.iter().filter(|(k, _)| k == key);
    let value = &matching.next()?.1;
    matching.next().is_none().then_some(value)
}

fn ipp_margins(form: &Value, wanted: [f64; 2]) -> Option<[f64; 4]> {
    let points = |dict, name| Some(f64::from(i32::try_from(field(dict, name)?.as_int()?).ok()?) * (POINTS_PER_MM / 100.0));
    let stock = field(form, "media-size")?;
    let size = [points(stock, "x-dimension")?, points(stock, "y-dimension")?];
    if !same_sheet(size, wanted) {
        return None;
    }
    measured(
        size,
        [
            points(form, "media-left-margin")?,
            points(form, "media-bottom-margin")?,
            points(form, "media-right-margin")?,
            points(form, "media-top-margin")?,
        ],
    )
}

fn database_margins(forms: &[Value], key: &str, size: [f64; 2]) -> Option<[f64; 4]> {
    // An exact media-key selects a variant. A broader media-size-name can cover multiple
    // trays or borderless variants; use it only if all matching records agree.
    for attr in ["media-key", "media-size-name"] {
        let mut records = forms.iter().filter(|f| field(f, attr).and_then(Value::as_str).is_some_and(|k| k.eq_ignore_ascii_case(key)));
        if let Some(first) = records.next() {
            let margins = ipp_margins(first, size)?;
            return records.all(|f| ipp_margins(f, size) == Some(margins)).then_some(margins);
        }
    }
    None
}

// Decode the requested IPP collection into the same representation as CUPS ipptool's plist.
// Bound nesting, rows and members independently of the transport's response-size limit.
fn collection(reader: &mut Reader<'_>, depth: usize) -> Option<Value> {
    if depth > 8 {
        return None;
    }
    let mut fields = Vec::new();
    let mut member = None;
    loop {
        let [tag] = reader.array()?;
        let (name, bytes) = reader.attribute()?;
        if !name.is_empty() {
            return None;
        }
        let val = match tag {
            0x37 if bytes.is_empty() => return Some(Value::Dict(fields)),
            0x4a => {
                member = Some(std::str::from_utf8(bytes).ok()?);
                continue;
            }
            0x34 if bytes.is_empty() => collection(reader, depth + 1)?,
            0x21 => Value::Integer(i32::from_be_bytes(bytes.try_into().ok()?).into()),
            0x42 | 0x44 => Value::String(std::str::from_utf8(bytes).ok()?.into()),
            0x10..=0x33 | 0x35..=0x36 | 0x38..=0x49 => Value::Null,
            _ => return None,
        };
        if fields.len() >= 128 {
            return None;
        }
        fields.push((member?.to_owned(), val));
    }
}

fn binary_database(data: &[u8]) -> Option<Vec<Value>> {
    let mut r = Reader { bytes: data, pos: 0 };
    r.take(2)?;
    if !super::status_ok(r.u16()?) {
        return None;
    }
    r.take(4)?;
    let (mut group, mut attr) = (0, "");
    let mut rows = Vec::new();
    loop {
        let [tag] = r.array()?;
        match tag {
            super::GROUP_END => return Some(rows),
            super::GROUP_OPERATION | super::GROUP_PRINTER | 0x05 => {
                group = tag;
                attr = "";
            }
            0x10..=0x36 | 0x38..=0x49 => {
                let (name, value) = r.attribute()?;
                if !name.is_empty() {
                    attr = name;
                }
                if tag == 0x34 {
                    if !value.is_empty() {
                        return None;
                    }
                    let row = collection(&mut r, 1)?;
                    if group == super::GROUP_PRINTER && attr == "media-col-database" {
                        if rows.len() >= MAX_MEDIA {
                            return None;
                        }
                        rows.push(row);
                    }
                }
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
