//! What a CUPS queue says about itself, asked of the scheduler the CUPS client tools use.

use super::media::{catalog_queue, printer_attributes, selected_scheduler, system_ppd_directory, tool};
use super::{
    DISCOVERY_TIMEOUT, DeadlineReader, Destination, GROUP_END, GROUP_OPERATION, GROUP_PRINTER, Reader, Server, TAG_KEYWORD, TAG_MIME, TAG_NAME,
    connect, destination_path, read_body, read_head, status_ok,
};
use crate::{DriverKind, PrinterDriver};
use craft_plist::Value;
use std::io::Write as _;
use std::time::Instant;

const TAG_TEXT: u8 = 0x41;

const FORMATS: &str = "document-format-supported";
const MODEL: &str = "printer-make-and-model";
const FEATURES: &str = "ipp-features-supported";
const RASTER: &str = "urf-supported";

/// The text values of the printer attributes in a reply, by attribute.
#[derive(Debug, Default)]
pub(super) struct Attributes(Vec<(String, Vec<String>)>);

impl Attributes {
    fn values(&self, name: &str) -> &[String] {
        self.0.iter().find(|(known, _)| known == name).map_or(&[], |(_, values)| values.as_slice())
    }
}

/// The attributes of a Get-Printer-Attributes reply. `None` for a refusal and for a malformed reply.
pub(super) fn attributes(reply: &[u8]) -> Option<Attributes> {
    let mut reader = Reader { bytes: reply, pos: 0 };
    let _version = reader.take(2)?;
    if !status_ok(reader.u16()?) {
        return None;
    }
    let _request_id = reader.take(4)?;
    let mut found = Attributes::default();
    let (mut group, mut wanted) = (0, false);
    loop {
        let [tag] = reader.array()?;
        match tag {
            GROUP_END => return Some(found),
            GROUP_OPERATION | GROUP_PRINTER | 0x05 => (group, wanted) = (tag, false),
            0x10..=0x4a => {
                let (name, value) = reader.attribute()?;
                // An empty name is one more value of the attribute before it.
                if !name.is_empty() {
                    wanted = group == GROUP_PRINTER;
                    if wanted {
                        found.0.push((name.to_owned(), Vec::new()));
                    }
                }
                if wanted
                    && matches!(tag, TAG_TEXT | TAG_NAME | TAG_KEYWORD | TAG_MIME)
                    && let Some((_, values)) = found.0.last_mut()
                {
                    values.push(std::str::from_utf8(value).ok()?.to_owned());
                }
            }
            _ => return None,
        }
    }
}

/// The attributes `names` in the output of `ipptool -X`. `None` when the request failed.
fn tool_attributes(output: &[u8], names: &[&str]) -> Option<Attributes> {
    let response = craft_plist::parse_xml(output).ok()?;
    let [test] = response.get("Tests")?.as_array()? else { return None };
    if test.get("Successful") != Some(&Value::Bool(true)) {
        return None;
    }
    let mut found = Attributes::default();
    for group in test.get("ResponseAttributes")?.as_array()? {
        for name in names {
            let Some(value) = group.get(name) else { continue };
            // A single value stands alone, several in an array.
            let values = value.as_array().unwrap_or_else(|| std::slice::from_ref(value));
            found.0.push(((*name).to_owned(), values.iter().filter_map(Value::as_str).map(str::to_owned).collect()));
        }
    }
    Some(found)
}

/// The attributes `names` of `queue` on `server`: over its own socket or the loopback address, else with `ipptool` over
/// TLS, as the media query asks.
fn ask(server: &Server, queue: &Destination, names: &[&str]) -> Option<Attributes> {
    let direct = match server {
        Server::Unix(_) => true,
        Server::Tcp(address) => address.ip().is_loopback(),
        Server::Named(..) => false,
    };
    if direct {
        return attributes(&printer_attributes(server, &destination_path(queue).ok()?, names).ok()?);
    }
    let request = format!(
        "{{\n OPERATION Get-Printer-Attributes\n GROUP operation-attributes-tag\n ATTR charset attributes-charset utf-8\n ATTR language attributes-natural-language en\n ATTR uri printer-uri $uri\n ATTR name requesting-user-name $user\n ATTR keyword requested-attributes {}\n STATUS successful-ok\n}}\n",
        names.join(",")
    );
    let (output, status) = tool::query(std::path::Path::new("ipptool"), server, queue, &request)?;
    status.success().then(|| tool_attributes(&output, names)).flatten()
}

/// [`crate::printer_accepts_pdf`] for a CUPS queue or a saved instance of one.
pub(crate) fn accepts_pdf(printer: &str) -> Option<bool> {
    let queue = Destination { name: catalog_queue(printer)?.into(), is_class: false };
    accepts_pdf_at(&selected_scheduler()?, &queue)
}

/// Whether `queue` on `server` lists PDF among the formats it takes; `None` when it gives no list.
pub(super) fn accepts_pdf_at(server: &Server, queue: &Destination) -> Option<bool> {
    let found = ask(server, queue, &[FORMATS])?;
    let formats = found.values(FORMATS);
    // A format may carry parameters after a semicolon.
    let pdf = |format: &String| format.split(';').next().is_some_and(|name| name.trim().eq_ignore_ascii_case("application/pdf"));
    (!formats.is_empty()).then(|| formats.iter().any(pdf))
}

/// The PPD the scheduler has for a queue.
#[derive(Debug)]
pub(super) enum QueuePpd {
    /// Its text.
    Text(String),
    /// The scheduler says there is none.
    Missing,
    /// The scheduler does not answer, refuses, or is on another computer.
    Unknown,
}

/// The PPD of the queue at `path`, asked of the local scheduler `server` under the caller's own access.
pub(super) fn scheduler_ppd(server: &Server, path: &str) -> QueuePpd {
    match server {
        Server::Unix(_) => {}
        Server::Tcp(address) if address.ip().is_loopback() => {}
        _ => return QueuePpd::Unknown,
    }
    let Ok(mut socket) = connect(server) else { return QueuePpd::Unknown };
    let mut stream = DeadlineReader { stream: &mut socket, end: Instant::now() + DISCOVERY_TIMEOUT, now: &Instant::now };
    let request = format!("GET {path}.ppd HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", server.authority());
    if stream.write_all(request.as_bytes()).and_then(|()| stream.flush()).is_err() {
        return QueuePpd::Unknown;
    }
    match read_head(&mut stream) {
        Ok((200..=299, head)) => match read_body(&mut stream, &head) {
            Ok(bytes) if bytes.starts_with(PPD_START.as_bytes()) => QueuePpd::Text(crate::ppd_text(&bytes)),
            _ => QueuePpd::Unknown,
        },
        Ok((404, _)) => QueuePpd::Missing,
        _ => QueuePpd::Unknown,
    }
}

/// How every PPD starts.
const PPD_START: &str = "*PPD-Adobe:";

/// The first value a PPD gives the keyword `name`, without its quotes; `None` when it gives none or an empty one.
fn ppd_value<'a>(ppd: &'a str, name: &str) -> Option<&'a str> {
    let values = ppd.lines().filter_map(|line| line.strip_prefix('*')?.strip_prefix(name)?.trim_start().strip_prefix(':'));
    let mut values = values.map(|value| {
        let value = value.trim();
        value.strip_prefix('"').map_or(value, |quoted| quoted.split('"').next().unwrap_or(quoted)).trim()
    });
    values.find(|value| !value.is_empty())
}

/// What the PPD `text` says of the driver. A PPD that CUPS, its filters or macOS wrote from the printer's own description
/// stands for a driverless queue; its file name or the end of its nickname says so.
pub(super) fn ppd_driver(text: &str) -> PrinterDriver {
    if !text.starts_with(PPD_START) {
        return PrinterDriver::default();
    }
    let nickname = ppd_value(text, "NickName");
    let described = |name: &str| {
        let name = name.to_ascii_lowercase();
        ["- ipp everywhere", "-airprint"].iter().any(|end| name.ends_with(end)) || name.contains("driverless")
    };
    let written = ppd_value(text, "PCFileName").is_some_and(|file| file.eq_ignore_ascii_case("ippeve.ppd")) || nickname.is_some_and(described);
    let model = ppd_value(text, "ModelName").or(nickname).map(crate::ppd_label);
    PrinterDriver { kind: if written { DriverKind::Driverless } else { DriverKind::Ppd }, model }
}

/// What the attributes of a queue without a PPD say of the driver: driverless when they name one of the driverless
/// printing standards. CUPS also has queues without a PPD that describe no printer (a raw queue, a class); it names their
/// model itself, "Local Raw Printer" or the like, and they stay unknown.
pub(super) fn described_driver(found: &Attributes) -> PrinterDriver {
    let model = found.values(MODEL).iter().map(|model| model.trim()).find(|model| !model.is_empty());
    let of_cups = |model: &str| ["local ", "remote "].iter().any(|start| model.to_ascii_lowercase().starts_with(start));
    let standard = |feature: &String| feature.starts_with("ipp-everywhere") || feature.starts_with("airprint");
    let described = found.values(FEATURES).iter().any(standard) || !found.values(RASTER).is_empty();
    if !described || model.is_some_and(of_cups) {
        return PrinterDriver::default();
    }
    PrinterDriver { kind: DriverKind::Driverless, model: model.map(crate::ppd_label) }
}

/// [`crate::printer_driver`] for a CUPS queue or a saved instance of one.
pub(crate) fn driver(printer: &str) -> PrinterDriver {
    find_driver(printer).unwrap_or_default()
}

fn find_driver(printer: &str) -> Option<PrinterDriver> {
    let name = catalog_queue(printer)?;
    let queue = Destination { name: name.into(), is_class: false };
    let path = destination_path(&queue).ok()?;
    let server = selected_scheduler()?;
    if let Some(ppd) = system_ppd_directory(&server).then(|| crate::local_ppd(name)).flatten() {
        return Some(ppd_driver(&ppd));
    }
    match scheduler_ppd(&server, &path) {
        QueuePpd::Text(ppd) => Some(ppd_driver(&ppd)),
        QueuePpd::Missing => ask(&server, &queue, &[MODEL, FEATURES, RASTER]).map(|found| described_driver(&found)),
        QueuePpd::Unknown => None,
    }
}
