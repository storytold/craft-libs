use super::{catalog_from_output, media_command};
use crate::cups::{Destination, Server};
use craft_ui::testing::trial;
use std::path::Path;
use std::process::ExitStatus;

#[trial]
fn remote_cups_queries_keep_the_scheduler_authority_and_require_tls() {
    let scheduler = Server::parse("print.example.invalid:8631").unwrap();
    let queue = Destination { name: "Card@Stock".into(), is_class: false };
    let path = Path::new("media-query.test");
    let program = Path::new("ipptool");
    let cmd = media_command(program, &scheduler, &queue, path).unwrap();
    assert_eq!(cmd.get_program(), "ipptool");
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        ["-S", "-T", "2", "-t", "-v", "ipps://print.example.invalid:8631/printers/Card%40Stock", "media-query.test"]
    );
    assert!(Server::parse("user:password@print.example.invalid:8631").is_err());
    let socket = Server::parse("/run/cups/cups.sock").unwrap();
    assert!(media_command(program, &socket, &queue, path).is_none());
}

#[cfg(unix)]
#[trial]
fn a_tls_disabled_ipptool_is_never_retried_with_a_plain_uri() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("ipptool");
    // Match the no-TLS client's relevant behavior: reject ipps, but continue on ipp
    // even if an encryption flag was passed. Record the URI and inspect the request.
    std::fs::write(
        &program,
        r#"#!/bin/sh
set -eu
for arg do
    case "$arg" in
        ipps://*|ipp://*) uri=$arg ;;
    esac
    last=$arg
done
printf '%s\n' "$uri" >> "$0.calls"
cp "$last" "$0.request"
case "$uri" in
    ipps://*) exit 1 ;;
    ipp://*) printf '%s\n' '        media-supported (keyword) = iso_a4_210x297mm' ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let scheduler = Server::parse("print.example.invalid:8631").unwrap();
    let queue = Destination { name: "Card@Stock".into(), is_class: false };
    assert!(super::remote_media_with(&program, &scheduler, &queue).is_none());
    let calls = std::fs::read_to_string(program.with_extension("calls")).unwrap();
    assert_eq!(calls.lines().collect::<Vec<_>>(), ["ipps://print.example.invalid:8631/printers/Card%40Stock"]);
    let request = std::fs::read_to_string(program.with_extension("request")).unwrap();
    assert_eq!(request.lines().filter(|line| line.trim_start().starts_with("OPERATION")).collect::<Vec<_>>(), ["  OPERATION Get-Printer-Attributes"]);
    assert!(!request.lines().any(|line| line.trim_start().starts_with("FILE ")), "the metadata request cannot send document data");
}

#[trial]
fn ipptool_uses_media_from_successful_responses_only() {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;

    // Synthetic ipptool output in libcups verbose format, with driverless PWG keys.
    let output = b"
        media-supported (1setOf keyword) = iso_a4_210x297mm,oe_card_4x6in,custom_min_38x60mm,unknown
        media-default (keyword) = oe_card_4x6in
    ";
    let catalog = catalog_from_output(ExitStatus::from_raw(0), output).unwrap();
    let [a4, card] = catalog.sizes.as_slice() else { panic!("expected the two fixed sizes") };
    assert!(card.width < a4.width && card.height < a4.height);
    assert_eq!(catalog.default.as_deref(), Some(card.key.as_str()));
    assert!(catalog_from_output(ExitStatus::from_raw(256), output).is_none());
}
