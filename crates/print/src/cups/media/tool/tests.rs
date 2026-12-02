use super::{Tls, catalog_from_output, media_command};
use crate::cups::{Destination, Server};
use craft_ui::testing::trial;
use std::path::Path;
use std::process::ExitStatus;

#[trial]
fn remote_cups_queries_keep_the_scheduler_authority_and_require_tls() {
    let scheduler = Server::parse("print.example.invalid:8631").unwrap();
    let queue = Destination { name: "Card@Stock".into(), is_class: false };
    let path = Path::new("media-query.test");
    for (tls, flag, uri) in [
        (Tls::Direct, "-S", "ipps://print.example.invalid:8631/printers/Card%40Stock"),
        (Tls::Upgrade, "-E", "ipp://print.example.invalid:8631/printers/Card%40Stock"),
    ] {
        let cmd = media_command(&scheduler, &queue, path, tls).unwrap();
        assert_eq!(cmd.get_program(), "ipptool");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), [flag, "-T", "2", "-t", "-v", uri, "media-query.test"]);
    }
    assert!(Server::parse("user:password@print.example.invalid:8631").is_err());
    let socket = Server::parse("/run/cups/cups.sock").unwrap();
    assert!(media_command(&socket, &queue, path, Tls::Direct).is_none());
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
