//! CUPS media discovery. The PPD, lpoptions and self-describing media fallbacks build on
//! dotCooCoo's VectorCraft PR #10581, including its use of ipptool for driverless queues.

#[cfg(any(test, unix))]
pub(crate) mod imageable;

#[cfg(any(test, unix))]
pub(crate) mod tool;

use super::{DISCOVERY_TIMEOUT, Destination, GROUP_END, GROUP_OPERATION, GROUP_PRINTER, Reader, Request, Server};
use super::{TAG_CHARSET, TAG_KEYWORD, TAG_LANGUAGE, TAG_NAME, TAG_URI, destination_path, post, refused, status_ok};
use crate::{Error, is_ppd_keyword};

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

// CUPS instances are user presets, not IPP destinations. lpoptions takes queue/instance,
// while the PPD and the IPP printer URI belong to the base queue.
#[cfg(any(test, unix))]
pub(crate) fn catalog_queue(printer: &str) -> Option<&str> {
    let (queue, instance) = printer.split_once('/').map_or((printer, None), |(q, i)| (q, Some(i)));
    let valid = |part: &str| {
        !part.is_empty()
            && part.len() <= super::MAX_NAME
            && !matches!(part, "." | "..")
            && !part.starts_with('-')
            && !part.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ' ' | '#'))
    };
    (valid(queue) && instance.is_none_or(valid)).then_some(queue)
}

/// Read one queue's media on Unix using the configured CUPS client tools, local PPD and IPP.
/// Run on a worker. For a caller-selected IPP endpoint or a CUPS class, use [`media_catalog_at`].
#[cfg(unix)]
pub fn media_catalog(printer: &str) -> MediaCatalog {
    use std::process::Command;

    let Some(queue) = catalog_queue(printer) else { return MediaCatalog::default() };
    let destination = Destination { name: queue.into(), is_class: false };
    let server = selected_scheduler();
    let mut catalog = server
        .as_ref()
        .filter(|server| system_ppd_directory(server))
        .and_then(|_| crate::local_ppd(queue))
        .map(|ppd| parse_ppd_media(&ppd))
        .unwrap_or_default();
    let needs_ipp = catalog.sizes.is_empty() && catalog.custom_ranges.is_empty();
    let mut command = Command::new("lpoptions");
    command.args(["-p", printer, "-l"]);
    let options = crate::output_within(&mut command, crate::QUEUES_LIMIT, &crate::Clock::REAL).unwrap_or_default();
    let options = String::from_utf8_lossy(&options);
    let default = lpoptions_media(&options, &mut catalog);
    if needs_ipp && let Some(server) = server {
        let ipp = match &server {
            Server::Unix(_) => media_catalog_at(&[server], &destination).ok(),
            Server::Tcp(address) if address.ip().is_loopback() => media_catalog_at(&[server], &destination).ok(),
            _ => tool::remote_media(&server, &destination),
        };
        if let Some(ipp) = ipp {
            catalog.include_ipp(ipp);
        }
    }
    if default.is_some() {
        catalog.set_default(default);
    }
    catalog
}

// Ask libcups (through lpstat) which scheduler lpoptions uses. Never look up a remote
// queue in the local PPD directory or replace its configured CUPS access with plain HTTP.
#[cfg(unix)]
pub(crate) fn selected_scheduler() -> Option<Server> {
    let mut command = std::process::Command::new("lpstat");
    command.arg("-H");
    let (output, status) = crate::output_within_status(&mut command, crate::DISCOVERY_LIMIT, &crate::Clock::REAL).ok()?;
    if !status.success() {
        return None;
    }
    scheduler_server(std::str::from_utf8(&output).ok()?)
}

#[cfg(any(test, unix))]
fn scheduler_server(output: &str) -> Option<Server> {
    let server = output.trim();
    if server.lines().count() != 1 {
        return None;
    }
    // lpstat always appends the port for a TCP scheduler, including unbracketed IPv6.
    let server = if !server.starts_with(['/', '[']) && server.matches(':').count() > 1 {
        let (host, port) = server.rsplit_once(':')?;
        Server::parse(&format!("[{host}]:{port}")).ok()?
    } else {
        Server::parse(server).ok()?
    };
    match server {
        Server::Named(host, port) if host.eq_ignore_ascii_case("localhost") => Some(Server::Tcp(([127, 0, 0, 1], port).into())),
        server => Some(server),
    }
}

#[cfg(unix)]
pub(crate) fn system_ppd_directory(server: &Server) -> bool {
    match server {
        Server::Unix(path) => {
            ["/run/cups/cups.sock", "/var/run/cups/cups.sock", "/private/var/run/cupsd"].iter().any(|socket| path == std::path::Path::new(socket))
        }
        Server::Tcp(addr) => addr.ip().is_loopback() && addr.port() == 631,
        Server::Named(_, _) => false,
    }
}

fn media_entry<'a>(line: &'a str, keyword: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let rest = line.strip_prefix('*')?.strip_prefix(keyword)?;
    let (head, value) = rest.strip_prefix(char::is_whitespace)?.split_once(':')?;
    let (key, label) = crate::name_label(head);
    media_keyword(key).then_some((key, label, value.trim()))
}

/// Read named forms, the default paper, and custom media ranges from a supplied CUPS PPD.
pub fn parse_ppd_media(ppd: &str) -> MediaCatalog {
    let mut catalog = MediaCatalog::default();
    let names = crate::ppd_names::Encoding::of(ppd);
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
                catalog.add(key, &names.read(key, label), (w, h));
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
            && let Some((key, label)) = labels.iter().find(|(key, _)| key.eq_ignore_ascii_case(&size.key))
        {
            size.label = crate::ppd_label(&names.read_with_fallback(key, label, &size.key));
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

fn choice_size(key: &str) -> Option<(f64, f64)> {
    if !media_keyword(key) || is_custom_bound(key) {
        return None;
    }
    if let Some(custom) = key.strip_prefix("Custom.") {
        for (suffix, scale) in [("mm", POINTS_PER_MM), ("cm", POINTS_PER_MM * 10.0), ("in", 72.0), ("pt", 1.0)] {
            if let Some(text) = custom.strip_suffix(suffix) {
                return dimensions(text, scale);
            }
        }
        return dimensions(custom, 1.0);
    }
    if let Some(size) = pwg_size(key) {
        return Some(size);
    }
    // Legacy aliases in CUPS's PageSize listing. An unknown alias has no reliable dimensions.
    let mut alias = key.to_ascii_uppercase();
    // VectorCraft accepts punctuated paper labels as well as compact CUPS names.
    // Normalize only for sizing. The catalog retains the driver's exact keyword.
    alias.retain(|c| c.is_ascii_alphanumeric());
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
                "ISOB4" | "B4ISO" => (250.0, 353.0),
                "ISOB5" | "B5ISO" => (176.0, 250.0),
                "B4" | "JISB4" | "B4JIS" => (257.0, 364.0),
                "B5" | "JISB5" | "B5JIS" => (182.0, 257.0),
                "JISB6" | "B6JIS" => (128.0, 182.0),
                "JAPANESEPOSTCARD" => (100.0, 148.0),
                "JAPANESEDOUBLEPOSTCARD" => (148.0, 200.0),
                "JAPANESEENVELOPE3" => (120.0, 235.0),
                "JAPANESEENVELOPE4" => (90.0, 225.0),
                "KAKU2" => (240.0, 332.0),
                "KAKU3" => (216.0, 277.0),
                "YONROKUBAN" => (127.0, 188.0),
                _ => return None,
            };
            (width * POINTS_PER_MM, height * POINTS_PER_MM)
        }
    })
}

/// Query an explicitly selected CUPS queue or class for its IPP `media-supported` and
/// `media-default`. The caller authorizes the endpoints. As with other CUPS queries, make this
/// call off the UI thread. Only advertised media with identifiable dimensions are returned.
pub fn media_catalog_at(endpoints: &[Server], destination: &Destination) -> Result<MediaCatalog, Error> {
    let path = destination_path(destination)?;
    let mut error = Error::Spool("no CUPS endpoint selected".into());
    for endpoint in endpoints {
        match printer_attributes(endpoint, &path, &["media-supported", "media-default", "media-size-supported"]) {
            Ok(reply) => return parse_media_reply(&reply),
            Err(failure) => error = failure,
        }
    }
    Err(error)
}

fn printer_attributes(endpoint: &Server, path: &str, attributes: &[&str]) -> Result<Vec<u8>, Error> {
    let mut request = Request::new(0x000B);
    request.group(GROUP_OPERATION);
    request.attribute(TAG_CHARSET, "attributes-charset", b"utf-8");
    request.attribute(TAG_LANGUAGE, "attributes-natural-language", b"en");
    request.attribute(TAG_URI, "printer-uri", format!("ipp://{}{path}", endpoint.authority()).as_bytes());
    if let Some((first, rest)) = attributes.split_first() {
        request.attribute(TAG_KEYWORD, "requested-attributes", first.as_bytes());
        for attribute in rest {
            request.additional(TAG_KEYWORD, attribute);
        }
    }
    request.end();
    post(std::slice::from_ref(endpoint), path, &request.bytes, DISCOVERY_TIMEOUT, false)
}

#[derive(Default)]
struct IppMedia {
    catalog: MediaCatalog,
    minimum: Option<(f64, f64)>,
    maximum: Option<(f64, f64)>,
    redundant_bounds: bool,
    has_size_collections: bool,
}

impl IppMedia {
    fn add_keyword(&mut self, value: &str) {
        if !media_keyword(value) {
            return;
        }
        if value.starts_with("custom_min_") {
            self.redundant_bounds |= self.minimum.is_some();
            self.minimum = pwg_size(value);
        } else if value.starts_with("custom_max_") {
            self.redundant_bounds |= self.maximum.is_some();
            self.maximum = pwg_size(value);
        } else if let Some(size) = choice_size(value) {
            self.catalog.add(value, value, size);
        }
    }

    fn add_collection(&mut self, bounds: Option<CustomMediaRange>) {
        self.has_size_collections = true;
        if let Some(bounds) = bounds
            && self.catalog.custom_ranges.len() < MAX_MEDIA
            && !self.catalog.custom_ranges.contains(&bounds)
        {
            self.catalog.custom_ranges.push(bounds);
        }
    }

    fn finish(mut self, default: Option<&str>) -> MediaCatalog {
        self.catalog.set_default(default);
        // Only use keyword bounds when there is no structured size list. Combining
        // endpoints across separate rolls would permit sizes no roll accepts.
        if !self.has_size_collections
            && !self.redundant_bounds
            && let (Some((min_width, min_height)), Some((max_width, max_height))) = (self.minimum, self.maximum)
        {
            self.catalog.custom_ranges.extend(CustomMediaRange::new((min_width, max_width), (min_height, max_height)));
        }
        self.catalog
    }
}

fn ipp_size_range(x: (i32, i32), y: (i32, i32)) -> Option<CustomMediaRange> {
    let points = |(min, max)| (f64::from(min) * POINTS_PER_MM / 100.0, f64::from(max) * POINTS_PER_MM / 100.0);
    if x.0 == x.1 && y.0 == y.1 { None } else { CustomMediaRange::new(points(x), points(y)) }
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
    let mut media = IppMedia::default();
    let (mut group, mut attribute, mut default) = (0, "", None);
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
                    media.add_collection(bounds);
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
                        "media-supported" => media.add_keyword(value),
                        _ => {}
                    }
                }
            }
            _ => return Err(malformed()),
        }
    }
    Ok(media.finish(default))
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
    Some(width.zip(height).filter(|_| !ambiguous).and_then(|(x, y)| ipp_size_range(x, y)))
}

#[cfg(test)]
pub(crate) mod tests;
