//! What a CUPS queue says about itself, asked of the scheduler the CUPS client tools use.

use super::media::{catalog_queue, printer_attributes, selected_scheduler, tool};
use super::{Destination, GROUP_END, GROUP_OPERATION, GROUP_PRINTER, Reader, Server, TAG_KEYWORD, TAG_MIME, TAG_NAME, destination_path, status_ok};
use craft_plist::Value;

const TAG_TEXT: u8 = 0x41;

const FORMATS: &str = "document-format-supported";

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
