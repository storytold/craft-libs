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
        ["-S", "-T", "2", "-X", "ipps://print.example.invalid:8631/printers/Card%40Stock", "media-query.test"]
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
    assert!(request.contains("requested-attributes media-supported,media-default,media-size-supported"));
    assert!(!request.lines().any(|line| line.trim_start().starts_with("FILE ")), "the metadata request cannot send document data");
}

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(windows)]
use std::os::windows::process::ExitStatusExt;

// Synthetic ipptool -X plist matching CUPS' formatting of IPP collections and ranges.
fn response(attributes: &str, successful: bool) -> Vec<u8> {
    let result = if successful { "<true />" } else { "<false />" };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple Computer//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Tests</key><array><dict>
<key>Successful</key>{result}
<key>ResponseAttributes</key><array>
<dict><key>attributes-charset</key><string>utf-8</string></dict>
<dict>{attributes}</dict>
</array></dict></array></dict></plist>"#
    )
    .into_bytes()
}

#[trial]
fn ipptool_uses_media_from_successful_responses_only() {
    let attributes = r#"
        <key>media-supported</key><array>
          <string>iso_a4_210x297mm</string><string>oe_card_4x6in</string><string>unknown</string>
        </array>
        <key>media-default</key><string>oe_card_4x6in</string>
    "#;
    let valid = response(attributes, true);
    let catalog = catalog_from_output(ExitStatus::from_raw(0), &valid).unwrap();
    let [a4, card] = catalog.sizes.as_slice() else { panic!("expected the two fixed sizes") };
    assert!(card.width < a4.width && card.height < a4.height);
    assert_eq!(catalog.default.as_deref(), Some(card.key.as_str()));
    assert!(catalog_from_output(ExitStatus::from_raw(256), &valid).is_none());
    assert!(catalog_from_output(ExitStatus::from_raw(0), &response(attributes, false)).is_none());
}

#[trial]
fn ipptool_preserves_distinct_roll_width_and_length_pairs() {
    let roll = |width: i32, max_length: i32| {
        format!(
            r#"<dict>
                 <key>x-dimension</key><integer>{width}</integer>
                 <key>y-dimension</key><dict><key>lower</key><integer>5080</integer><key>upper</key><integer>{max_length}</integer></dict>
               </dict>"#
        )
    };
    let narrow = roll(10160, 15240);
    let wide = roll(15240, 30480);
    let output = response(
        &format!(
            r#"
            <key>media-supported</key><array>
              <string>ISOB5</string><string>custom_min_4x2in</string><string>custom_max_6x12in</string>
            </array>
            <key>media-default</key><string>ISOB5</string>
            <key>media-size-supported</key><array>{narrow}{wide}{narrow}
              <dict><key>x-dimension</key><integer>17600</integer><key>y-dimension</key><integer>25000</integer></dict>
              <dict><key>x-dimension</key><integer>20320</integer></dict>
            </array>"#
        ),
        true,
    );
    let catalog = catalog_from_output(ExitStatus::from_raw(0), &output).unwrap();
    let [narrow, wide] = catalog.custom_ranges.as_slice() else { panic!("expected two distinct advertised ranges") };
    assert!(narrow.min_width < wide.min_width && narrow.max_height < wide.max_height);
    let length = (narrow.max_height + wide.max_height) / 2.0;
    assert!(catalog.custom_media(narrow.min_width, length).is_none());
    assert!(catalog.custom_media(wide.min_width, length).is_some());
    assert_eq!(catalog.default.as_deref(), Some("ISOB5"));
    assert_eq!(catalog.sizes.len(), 1);
}

#[trial]
fn ipptool_reads_a_single_size_collection_and_legacy_keyword_bounds() {
    let attributes = r#"
        <key>media-supported</key><array><string>A4</string><string>custom_min_4x2in</string><string>custom_max_6x12in</string></array>
    "#;
    let output = response(attributes, true);
    let catalog = catalog_from_output(ExitStatus::from_raw(0), &output).unwrap();
    assert!(catalog.custom_media(360.0, 360.0).is_some());

    let attributes = format!(
        r#"{attributes}<key>media-size-supported</key><dict>
          <key>x-dimension</key><integer>10160</integer>
          <key>y-dimension</key><dict><key>lower</key><integer>5080</integer><key>upper</key><integer>30480</integer></dict>
        </dict>"#
    );
    let catalog = catalog_from_output(ExitStatus::from_raw(0), &response(&attributes, true)).unwrap();
    let [roll] = catalog.custom_ranges.as_slice() else { panic!("expected the single collection range") };
    assert_eq!(roll.min_width, roll.max_width);
    assert!(catalog.custom_media(roll.min_width, 360.0).is_some());
    assert!(catalog.custom_media(360.0, 360.0).is_none());
}
