//! CUPS media discovery. The PPD, lpoptions and self-describing media fallbacks build on
//! dotCooCoo's VectorCraft PR #10581. The IPP query uses this crate's existing transport.

use super::{DISCOVERY_TIMEOUT, Destination, GROUP_END, GROUP_OPERATION, GROUP_PRINTER, Reader, Request, Server};
use super::{TAG_CHARSET, TAG_KEYWORD, TAG_LANGUAGE, TAG_NAME, TAG_URI, destination_path, post, refused, status_ok};
use crate::{Error, Job, is_ppd_keyword};

const MAX_MEDIA: usize = 400;
const POINTS_PER_MM: f64 = 72.0 / 25.4;

/// One media choice reported by the selected CUPS queue.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaSize {
    /// The queue's exact choice keyword, usable with the CUPS `media` option.
    pub key: String,
    /// The driver-supplied label, or the keyword when the driver provides no label.
    pub label: String,
    /// Sheet width in points, in the order reported by the driver.
    pub width: f64,
    /// Sheet height in points, in the order reported by the driver.
    pub height: f64,
}

/// Width and height limits, in points, for a queue that advertises variable-sized media.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CustomMediaRange {
    /// Minimum width.
    pub min_width: f64,
    /// Maximum width.
    pub max_width: f64,
    /// Minimum height.
    pub min_height: f64,
    /// Maximum height.
    pub max_height: f64,
}

impl CustomMediaRange {
    /// The value for CUPS `lp -o media=…`, if the queue accepts both of these dimensions.
    /// Width and height are in points and follow the queue's media axes.
    pub fn lp_media(self, width: f64, height: f64) -> Option<String> {
        // A fixed-width roll can arrive in hundredths of a millimetre while the UI converts from mm.
        // Allow the rounding difference between those two conversions at an inclusive boundary.
        let fits = |value, min: f64, max: f64| value >= min * (1.0 - 4.0 * f64::EPSILON) && value <= max * (1.0 + 4.0 * f64::EPSILON);
        (valid_size(width, height) && fits(width, self.min_width, self.max_width) && fits(height, self.min_height, self.max_height))
            .then(|| format!("Custom.{width}x{height}"))
            .filter(|value| is_ppd_keyword(value))
    }

    fn new((min_width, max_width): (f64, f64), (min_height, max_height): (f64, f64)) -> Option<Self> {
        (valid_size(min_width, min_height) && valid_size(max_width, max_height) && min_width <= max_width && min_height <= max_height)
            .then_some(Self { min_width, max_width, min_height, max_height })
    }
}

/// The media a CUPS queue advertises, with physical dimensions in points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaCatalog {
    /// Fixed-size choices in the order reported by the queue.
    pub sizes: Vec<MediaSize>,
    /// A reported default, when it identifies a choice in `sizes`.
    pub default: Option<String>,
    /// Each supported variable-size combination, including rolls with a fixed width.
    pub custom_ranges: Vec<CustomMediaRange>,
}

impl MediaCatalog {
    /// Format a custom CUPS media choice only if both dimensions fit the same advertised range.
    pub fn custom_media(&self, width: f64, height: f64) -> Option<String> {
        self.custom_ranges.iter().find_map(|range| range.lp_media(width, height))
    }

    fn add(&mut self, key: &str, label: &str, (width, height): (f64, f64)) {
        if self.sizes.len() < MAX_MEDIA
            && media_keyword(key)
            && valid_size(width, height)
            && self.sizes.iter().all(|size| !size.key.eq_ignore_ascii_case(key))
        {
            self.sizes.push(MediaSize { key: key.into(), label: crate::ppd_label(label), width, height });
        }
    }

    fn set_default(&mut self, key: Option<&str>) {
        self.default = key.and_then(|key| self.sizes.iter().find(|size| size.key.eq_ignore_ascii_case(key))).map(|size| size.key.clone());
    }

    /// Keep client-visible choices first and include additional forms reported by the same queue.
    #[cfg(any(unix, test))]
    fn include_ipp(&mut self, ipp: Self) {
        for size in ipp.sizes {
            self.add(&size.key, &size.label, (size.width, size.height));
        }
        if self.default.is_none() {
            self.set_default(ipp.default.as_deref());
        }
        if self.custom_ranges.is_empty() {
            self.custom_ranges = ipp.custom_ranges;
        }
    }
}

fn media_keyword(key: &str) -> bool {
    is_ppd_keyword(key) && !key.contains([',', '\\', '\''])
}

fn valid_size(width: f64, height: f64) -> bool {
    width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0
}

/// Read one queue's media on Unix using the configured CUPS client tools, local PPD and IPP.
/// Run on a worker. For a caller-selected IPP endpoint or a CUPS class, use [`media_catalog_at`].
#[cfg(unix)]
pub fn media_catalog(printer: &str) -> MediaCatalog {
    use std::process::Command;

    let destination = Destination { name: printer.into(), is_class: false };
    if destination_path(&destination).is_err() || printer.contains([' ', '\t', '#']) {
        return MediaCatalog::default();
    }
    let server = selected_local_server();
    let mut catalog = server
        .as_ref()
        .filter(|server| system_ppd_directory(server))
        .and_then(|_| crate::local_ppd(printer))
        .map(|ppd| ppd_media(&ppd))
        .unwrap_or_default();
    let needs_ipp = catalog.sizes.is_empty() && catalog.custom_ranges.is_empty();
    let mut command = Command::new("lpoptions");
    command.args(["-p", printer, "-l"]);
    let options = crate::output_within(&mut command, crate::QUEUES_LIMIT, &crate::Clock::REAL).unwrap_or_default();
    let options = String::from_utf8_lossy(&options);
    let default = lpoptions_media(&options, &mut catalog);
    if let Some(server) = server
        && needs_ipp
        && let Ok(ipp) = media_catalog_at(&[server], &destination)
    {
        catalog.include_ipp(ipp);
    }
    if default.is_some() {
        catalog.set_default(default);
    }
    catalog
}

// Ask libcups (through lpstat) which scheduler lpoptions uses. Never look up a remote
// queue in the local PPD directory or replace its configured CUPS access with plain HTTP.
#[cfg(unix)]
fn selected_local_server() -> Option<Server> {
    let mut command = std::process::Command::new("lpstat");
    command.arg("-H");
    let output = crate::output_within(&mut command, crate::DISCOVERY_LIMIT, &crate::Clock::REAL).ok()?;
    let server = std::str::from_utf8(&output).ok()?.trim();
    match Server::parse(server).ok()? {
        server @ Server::Unix(_) => Some(server),
        Server::Named(host, port) if host.eq_ignore_ascii_case("localhost") => Some(Server::Tcp(([127, 0, 0, 1], port).into())),
        Server::Tcp(address) if address.ip().is_loopback() => Some(Server::Tcp(address)),
        _ => None,
    }
}

#[cfg(unix)]
fn system_ppd_directory(server: &Server) -> bool {
    match server {
        Server::Unix(path) => {
            ["/run/cups/cups.sock", "/var/run/cups/cups.sock", "/private/var/run/cupsd"].iter().any(|socket| path == std::path::Path::new(socket))
        }
        Server::Tcp(addr) => addr.port() == 631,
        Server::Named(_, _) => false,
    }
}

#[cfg(any(test, unix))]
fn media_entry<'a>(line: &'a str, keyword: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let rest = line.strip_prefix('*')?.strip_prefix(keyword)?;
    let (head, value) = rest.strip_prefix(char::is_whitespace)?.split_once(':')?;
    let (key, label) = crate::name_label(head);
    media_keyword(key).then_some((key, label, value.trim()))
}

#[cfg(any(test, unix))]
fn ppd_media(ppd: &str) -> MediaCatalog {
    let mut catalog = MediaCatalog::default();
    let mut labels = Vec::new();
    let mut default = None;
    let mut variable_size = false;
    let (mut width, mut height) = (None, None);
    for line in ppd.lines() {
        if let Some((key, label, _)) = media_entry(line, "PageSize") {
            if labels.len() < MAX_MEDIA {
                labels.push((key, label));
            }
        } else if let Some((key, label, value)) = media_entry(line, "PaperDimension") {
            let mut values = value.trim_matches('"').split_whitespace();
            if let (Some(w), Some(h), None) = (values.next().and_then(decimal), values.next().and_then(decimal), values.next()) {
                catalog.add(key, label, (w, h));
            }
        } else if let Some(value) = line.strip_prefix("*DefaultPageSize:") {
            default = Some(value.trim());
        } else if let Some(value) = line.strip_prefix("*VariablePaperSize:") {
            variable_size = value.trim().eq_ignore_ascii_case("true");
        } else if let Some((axis, _, value)) = media_entry(line, "ParamCustomPageSize") {
            let mut parts = value.split_whitespace();
            let _order = parts.next();
            if let (Some("points"), Some(min), Some(max), None) =
                (parts.next(), parts.next().and_then(decimal), parts.next().and_then(decimal), parts.next())
            {
                match axis {
                    "Width" => width = Some((min, max)),
                    "Height" => height = Some((min, max)),
                    _ => {}
                }
            }
        }
    }
    for size in &mut catalog.sizes {
        if size.label == size.key
            && let Some((_, label)) = labels.iter().find(|(key, _)| key.eq_ignore_ascii_case(&size.key))
        {
            size.label = crate::ppd_label(label);
        }
    }
    catalog.set_default(default);
    if variable_size {
        catalog.custom_ranges.extend(width.zip(height).and_then(|(w, h)| CustomMediaRange::new(w, h)));
    }
    catalog
}

#[cfg(any(test, unix))]
fn lpoptions_media<'a>(output: &'a str, catalog: &mut MediaCatalog) -> Option<&'a str> {
    let mut default = None;
    for line in output.lines() {
        let Some((head, choices)) = line.split_once(':') else { continue };
        let (key, _) = crate::name_label(head);
        if !key.eq_ignore_ascii_case("PageSize") && !key.eq_ignore_ascii_case("media") {
            continue;
        }
        for choice in choices.split_whitespace() {
            let key = choice.strip_prefix('*').unwrap_or(choice);
            if choice.starts_with('*') && default.is_none() {
                default = Some(key);
            }
            if let Some(size) = choice_size(key) {
                catalog.add(key, key, size);
            }
        }
    }
    default
}

fn decimal(value: &str) -> Option<f64> {
    (value.bytes().any(|b| b.is_ascii_digit()) && value.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then(|| value.parse::<f64>().ok()).flatten()
}

fn dimensions(text: &str, unit: f64) -> Option<(f64, f64)> {
    let (width, height) = text.split_once('x')?;
    Some((decimal(width)? * unit, decimal(height)? * unit))
}

/// PWG 5101.1 self-describing names (e.g. `na_letter_8.5x11in`).
fn pwg_size(key: &str) -> Option<(f64, f64)> {
    let (_, text) = key.rsplit_once('_')?;
    if let Some(text) = text.strip_suffix("mm") { dimensions(text, POINTS_PER_MM) } else { dimensions(text.strip_suffix("in")?, 72.0) }
}

fn is_custom_bound(key: &str) -> bool {
    key.starts_with("custom_min_") || key.starts_with("custom_max_")
}

fn custom_size(text: &str) -> Option<(f64, f64)> {
    for (suffix, scale) in [("mm", POINTS_PER_MM), ("cm", POINTS_PER_MM * 10.0), ("in", 72.0), ("pt", 1.0)] {
        if let Some(text) = text.strip_suffix(suffix) {
            return dimensions(text, scale);
        }
    }
    dimensions(text, 1.0)
}

fn choice_size(key: &str) -> Option<(f64, f64)> {
    if !media_keyword(key) || is_custom_bound(key) {
        return None;
    }
    if let Some(custom) = key.strip_prefix("Custom.") {
        return custom_size(custom);
    }
    if let Some(size) = pwg_size(key) {
        return Some(size);
    }
    // Legacy aliases in CUPS's PageSize listing. An unknown alias has no reliable dimensions.
    let alias = key.to_ascii_uppercase();
    Some(match alias.as_str() {
        "LETTER" => (612.0, 792.0),
        "LEGAL" => (612.0, 1008.0),
        "EXECUTIVE" => (522.0, 756.0),
        "TABLOID" => (792.0, 1224.0),
        "LEDGER" => (1224.0, 792.0),
        "STATEMENT" => (396.0, 612.0),
        "ENV10" => (297.0, 684.0),
        "ENVDL" => (110.0 * POINTS_PER_MM, 220.0 * POINTS_PER_MM),
        _ => {
            let (width, height) = match alias.as_str() {
                "A0" => (841.0, 1189.0),
                "A1" => (594.0, 841.0),
                "A2" => (420.0, 594.0),
                "A3" => (297.0, 420.0),
                "A4" => (210.0, 297.0),
                "A5" => (148.0, 210.0),
                "A6" => (105.0, 148.0),
                "ISOB4" => (250.0, 353.0),
                "ISOB5" => (176.0, 250.0),
                "B4" | "JISB4" => (257.0, 364.0),
                "B5" | "JISB5" => (182.0, 257.0),
                _ => return None,
            };
            (width * POINTS_PER_MM, height * POINTS_PER_MM)
        }
    })
}

/// One selected media value ready to put in an IPP request.
#[derive(Clone, Copy)]
pub(super) enum JobMedia<'a> {
    Named(&'a str),
    Custom { width: i32, height: i32 },
}

impl<'a> JobMedia<'a> {
    pub(super) fn selected(job: &'a Job) -> Result<Option<Self>, Error> {
        // CUPS option names are case-insensitive. Later values replace earlier ones.
        let Some((_, value)) = job.options.iter().rev().find(|(key, _)| key.eq_ignore_ascii_case("media")) else { return Ok(None) };
        let invalid = || Error::Spool("invalid CUPS job media; choose a driver media key or a custom width and height".into());
        if !media_keyword(value) || is_custom_bound(value) || value.eq_ignore_ascii_case("Custom") {
            return Err(invalid());
        }
        let Some((_, size)) = value.split_once('.').filter(|(prefix, _)| prefix.eq_ignore_ascii_case("Custom")) else {
            return Ok(Some(Self::Named(value)));
        };
        let (width, height) = custom_size(size).ok_or_else(invalid)?;
        let hundredth_mm = |points: f64| {
            let dimension = (points / POINTS_PER_MM * 100.0).round();
            (1.0..=f64::from(i32::MAX)).contains(&dimension).then_some(dimension as i32)
        };
        let width = hundredth_mm(width).ok_or_else(invalid)?;
        let height = hundredth_mm(height).ok_or_else(invalid)?;
        Ok(Some(Self::Custom { width, height }))
    }
}

/// Query an explicitly selected CUPS queue or class for its IPP `media-supported` and
/// `media-default`. The caller authorizes the endpoints. As with other CUPS queries, make this
/// call off the UI thread. Only advertised media with identifiable dimensions are returned.
pub fn media_catalog_at(endpoints: &[Server], destination: &Destination) -> Result<MediaCatalog, Error> {
    let path = destination_path(destination)?;
    let mut error = Error::Spool("no CUPS endpoint selected".into());
    for endpoint in endpoints {
        let mut request = Request::new(0x000B); // Get-Printer-Attributes (RFC 8011 §4.2.5).
        request.group(GROUP_OPERATION);
        request.attribute(TAG_CHARSET, "attributes-charset", b"utf-8");
        request.attribute(TAG_LANGUAGE, "attributes-natural-language", b"en");
        request.attribute(TAG_URI, "printer-uri", format!("ipp://{}{path}", endpoint.authority()).as_bytes());
        request.attribute(TAG_KEYWORD, "requested-attributes", b"media-supported");
        request.additional(TAG_KEYWORD, "media-default");
        request.additional(TAG_KEYWORD, "media-size-supported");
        request.end();
        match post(std::slice::from_ref(endpoint), &path, &request.bytes, DISCOVERY_TIMEOUT, false) {
            Ok(reply) => return parse_media_reply(&reply),
            Err(failure) => error = failure,
        }
    }
    Err(error)
}

fn parse_media_reply(reply: &[u8]) -> Result<MediaCatalog, Error> {
    let malformed = || Error::Spool("the print server sent a malformed media reply".into());
    let mut reader = Reader { bytes: reply, pos: 0 };
    let _version = reader.take(2).ok_or_else(malformed)?;
    let status = reader.u16().ok_or_else(malformed)?;
    let _request_id = reader.take(4).ok_or_else(malformed)?;
    if !status_ok(status) {
        return Err(refused(status));
    }
    let mut catalog = MediaCatalog::default();
    let (mut group, mut attribute, mut default) = (0, "", None);
    let (mut minimum, mut maximum) = (None, None);
    let mut redundant_bounds = false;
    let mut has_size_collections = false;
    loop {
        let [tag] = reader.array().ok_or_else(malformed)?;
        match tag {
            GROUP_END => break,
            GROUP_OPERATION | GROUP_PRINTER | 0x05 => {
                group = tag;
                attribute = "";
            }
            0x34 => {
                let (name, value) = reader.attribute().ok_or_else(malformed)?;
                if !value.is_empty() {
                    return Err(malformed());
                }
                if !name.is_empty() {
                    attribute = name;
                }
                let bounds = size_collection(&mut reader).ok_or_else(malformed)?;
                if group == GROUP_PRINTER && attribute == "media-size-supported" {
                    has_size_collections = true;
                    if let Some(bounds) = bounds
                        && catalog.custom_ranges.len() < MAX_MEDIA
                        && !catalog.custom_ranges.contains(&bounds)
                    {
                        catalog.custom_ranges.push(bounds);
                    }
                }
            }
            0x10..=0x33 | 0x35..=0x36 | 0x38..=0x49 => {
                let (name, value) = reader.attribute().ok_or_else(malformed)?;
                if !name.is_empty() {
                    attribute = name;
                }
                if group == GROUP_PRINTER && matches!(tag, TAG_KEYWORD | TAG_NAME) {
                    let value = std::str::from_utf8(value).map_err(|_| malformed())?;
                    match attribute {
                        "media-default" => default = Some(value),
                        "media-supported" if media_keyword(value) => {
                            if value.starts_with("custom_min_") {
                                redundant_bounds |= minimum.is_some();
                                minimum = pwg_size(value);
                            } else if value.starts_with("custom_max_") {
                                redundant_bounds |= maximum.is_some();
                                maximum = pwg_size(value);
                            } else if let Some(size) = choice_size(value) {
                                catalog.add(value, value, size);
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => return Err(malformed()),
        }
    }
    catalog.set_default(default);
    if !has_size_collections
        && !redundant_bounds
        && let (Some((min_width, min_height)), Some((max_width, max_height))) = (minimum, maximum)
    {
        catalog.custom_ranges.extend(CustomMediaRange::new((min_width, max_width), (min_height, max_height)));
    }
    Ok(catalog)
}

/// Read one IPP collection (RFC 8010 §3.1.6). Only direct x/y members describe this size.
/// A fixed size or an incomplete description contributes no custom range.
fn size_collection(reader: &mut Reader<'_>) -> Option<Option<CustomMediaRange>> {
    let mut depth = 1usize;
    let mut member = "";
    let (mut width, mut height) = (None, None);
    let mut ambiguous = false;
    loop {
        let [tag] = reader.array()?;
        let (name, value) = reader.attribute()?;
        if !name.is_empty() {
            return None;
        }
        match tag {
            0x37 if value.is_empty() => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            0x34 if value.is_empty() => depth += 1,
            0x4a => {
                if depth == 1 {
                    member = std::str::from_utf8(value).ok()?;
                }
            }
            0x10..=0x33 | 0x35..=0x36 | 0x38..=0x49 if depth == 1 && matches!(member, "x-dimension" | "y-dimension") => {
                let axis = if member == "x-dimension" { &mut width } else { &mut height };
                let range = match (tag, value) {
                    (0x21, integer) if integer.len() == 4 => {
                        let n = i32::from_be_bytes(integer.try_into().ok()?);
                        Some((n, n))
                    }
                    (0x33, range) if range.len() == 8 => {
                        let (lo, hi) = range.split_at(4);
                        Some((i32::from_be_bytes(lo.try_into().ok()?), i32::from_be_bytes(hi.try_into().ok()?)))
                    }
                    _ => None,
                };
                ambiguous |= axis.is_some() || range.is_none();
                *axis = range;
            }
            0x10..=0x33 | 0x35..=0x36 | 0x38..=0x49 => {}
            _ => return None,
        }
    }
    let points = |(min, max)| (f64::from(min) * POINTS_PER_MM / 100.0, f64::from(max) * POINTS_PER_MM / 100.0);
    Some(width.zip(height).and_then(
        |(x, y)| {
            if ambiguous || (x.0 == x.1 && y.0 == y.1) { None } else { CustomMediaRange::new(points(x), points(y)) }
        },
    ))
}

#[cfg(test)]
pub(crate) mod tests;
