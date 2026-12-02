use super::{Destination, MediaCatalog, Server, choice_size, destination_path};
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
  ATTR keyword requested-attributes media-supported,media-default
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
    command.args(["-S", "-T", "2", "-t", "-v", &uri]).arg(request_file).env("LC_ALL", "C");
    Some(command)
}

#[cfg(unix)]
pub(super) fn remote_media(server: &Server, destination: &Destination) -> Option<MediaCatalog> {
    remote_media_with(Path::new("ipptool"), server, destination)
}

#[cfg(unix)]
fn remote_media_with(program: &Path, server: &Server, destination: &Destination) -> Option<MediaCatalog> {
    use std::io::Write as _;

    let mut request = tempfile::NamedTempFile::new().ok()?;
    request.write_all(MEDIA_REQUEST.as_bytes()).ok()?;
    let mut command = media_command(program, server, destination, request.path())?;
    let (output, status) = crate::output_within_status(&mut command, super::DISCOVERY_TIMEOUT, &crate::Clock::REAL).ok()?;
    catalog_from_output(status, &output)
}

fn catalog_from_output(status: std::process::ExitStatus, output: &[u8]) -> Option<MediaCatalog> {
    if !status.success() {
        return None;
    }

    let mut catalog = MediaCatalog::default();
    let mut default = None;
    for line in std::str::from_utf8(output).ok()?.lines() {
        let Some((attribute, values)) = line.trim().split_once(" = ") else { continue };
        match attribute {
            "media-supported (1setOf keyword)"
            | "media-supported (keyword)"
            | "media-supported (1setOf nameWithoutLanguage)"
            | "media-supported (nameWithoutLanguage)" => {
                for key in values.split(',').map(str::trim) {
                    if let Some(size) = choice_size(key) {
                        catalog.add(key, key, size);
                    }
                }
            }
            "media-default (keyword)" | "media-default (nameWithoutLanguage)" => default = Some(values.trim()),
            _ => {}
        }
    }
    catalog.set_default(default);
    Some(catalog)
}

#[cfg(test)]
pub(crate) mod tests;
