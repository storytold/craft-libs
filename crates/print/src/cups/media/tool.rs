use super::{Destination, IppMedia, MediaCatalog, Server, destination_path, ipp_size_range};
use craft_plist::Value;
use std::path::Path;
use std::process::Command;

#[cfg(unix)]
const MEDIA_REQUEST: &str = r#"
{
  OPERATION Get-Printer-Attributes
  GROUP operation-attributes-tag
  ATTR charset attributes-charset utf-8
  ATTR language attributes-natural-language en
  ATTR uri printer-uri $uri
  ATTR name requesting-user-name $user
  ATTR keyword requested-attributes media-supported,media-default,media-size-supported
  STATUS successful-ok
}
"#;

// The ipps scheme fails closed even when ipptool was built without TLS. In those
// builds the -E upgrade flag only warns, so never construct an ipp:// fallback.
fn media_command(program: &Path, server: &Server, destination: &Destination, request_file: &Path) -> Option<Command> {
    if matches!(server, Server::Unix(_)) {
        return None;
    }
    let path = destination_path(destination).ok()?;
    let uri = format!("ipps://{}{path}", server.authority());
    let mut command = Command::new(program);
    command.args(["-S", "-T", "2", "-X", &uri]).arg(request_file).env("LC_ALL", "C");
    Some(command)
}

#[cfg(unix)]
pub(super) fn remote_media(server: &Server, destination: &Destination) -> Option<MediaCatalog> {
    remote_media_with(Path::new("ipptool"), server, destination)
}

#[cfg(unix)]
fn remote_media_with(program: &Path, server: &Server, destination: &Destination) -> Option<MediaCatalog> {
    let (output, status) = query(program, server, destination, MEDIA_REQUEST)?;
    catalog_from_output(status, &output)
}

#[cfg(unix)]
pub(in crate::cups) fn query(
    program: &Path,
    server: &Server,
    destination: &Destination,
    attributes: &str,
) -> Option<(Vec<u8>, std::process::ExitStatus)> {
    use std::io::Write as _;

    let mut request = tempfile::NamedTempFile::new().ok()?;
    request.write_all(attributes.as_bytes()).ok()?;
    let mut command = media_command(program, server, destination, request.path())?;
    crate::output_within_status(&mut command, super::DISCOVERY_TIMEOUT, &crate::Clock::REAL).ok()
}

fn catalog_from_output(status: std::process::ExitStatus, output: &[u8]) -> Option<MediaCatalog> {
    if !status.success() {
        return None;
    }

    // CUPS' XML plist has one test entry for our single request. IPP groups appear
    // as dictionaries in ResponseAttributes, and single-valued attributes are scalars.
    let response = craft_plist::parse_xml(output).ok()?;
    let [test] = response.get("Tests")?.as_array()? else { return None };
    if test.get("Successful") != Some(&Value::Bool(true)) {
        return None;
    }

    let mut media = IppMedia::default();
    let mut default = None;
    for group in test.get("ResponseAttributes")?.as_array()? {
        if let Some(keys) = group.get("media-supported") {
            for keyword in values(keys).iter().filter_map(Value::as_str) {
                media.add_keyword(keyword);
            }
        }
        if let Some(value) = group.get("media-default").and_then(Value::as_str) {
            default = Some(value);
        }
        if let Some(collections) = group.get("media-size-supported") {
            media.has_size_collections = true;
            for size in values(collections) {
                media.add_collection(plist_size(size));
            }
        }
    }
    Some(media.finish(default))
}

fn values(value: &Value) -> &[Value] {
    value.as_array().unwrap_or_else(|| std::slice::from_ref(value))
}

fn plist_size(value: &Value) -> Option<super::CustomMediaRange> {
    fn field<'a>(dict: &'a Value, key: &str) -> Option<&'a Value> {
        let Value::Dict(entries) = dict else { return None };
        let mut values = entries.iter().filter(|(k, _)| k == key);
        let (_, value) = values.next()?;
        values.next().is_none().then_some(value)
    }

    fn axis(value: &Value) -> Option<(i32, i32)> {
        let integer = |v: &Value| i32::try_from(v.as_int()?).ok();
        if let Some(fixed) = integer(value) {
            return Some((fixed, fixed));
        }
        Some((integer(field(value, "lower")?)?, integer(field(value, "upper")?)?))
    }

    ipp_size_range(axis(field(value, "x-dimension")?)?, axis(field(value, "y-dimension")?)?)
}

#[cfg(test)]
pub(crate) mod tests;
