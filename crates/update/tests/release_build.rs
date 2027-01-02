//! `install::check_download_link` as an app gets it. The lib's own test target builds with `cfg(test)`, which
//! accepts a loopback link because its downloads come from a server on 127.0.0.1, and `tests/https_only.rs` and
//! `tests/it` are folded into that target. This integration target links the library without `cfg(test)`, so it
//! sees the release configuration, or the `local-mirror` one with that feature on.

use craft_update::App;
use craft_update::install::check_download_link;
use craft_update::release::{self, Asset};

/// A loopback mirror's link, for the asset or for the `SHA256SUMS.txt` it is checked against, passes only with
/// `local-mirror`; the release's own links pass in every build.
#[test]
fn a_loopback_download_link_passes_only_with_a_local_mirror() {
    let app = App::by_id("photocraft").unwrap();
    let name = "photocraft-1.0.0-linux-x86_64.AppImage";
    let release = release::release_from_sums(app.repo, "v1.0.0", &[("a".repeat(64), name.into())]);
    let asset = release.assets.iter().find(|a| a.name == name).unwrap().clone();
    assert!(release.sums_asset().is_some(), "the release lists the SHA256SUMS.txt the download is checked against");
    assert!(check_download_link(app, &release, &asset).is_ok());

    for host in ["127.0.0.1", "localhost", "[::1]"] {
        let mirror = |file: &str| format!("http://{host}:8080/v1.0.0/{file}");
        let mirrored_asset = Asset { url: mirror(name), ..asset.clone() };
        let mut mirrored_sums = release.clone();
        for a in mirrored_sums.assets.iter_mut().filter(|a| a.name == "SHA256SUMS.txt") {
            a.url = mirror(&a.name);
        }
        let checks = [
            ("asset", check_download_link(app, &release, &mirrored_asset)),
            ("SHA256SUMS.txt", check_download_link(app, &mirrored_sums, &asset)),
            ("both", check_download_link(app, &mirrored_sums, &mirrored_asset)),
        ];
        for (mirrored, result) in checks {
            if cfg!(feature = "local-mirror") {
                assert!(result.is_ok(), "{host}, {mirrored} on the mirror: {result:?}");
            } else {
                let Err(err) = result else { panic!("{host}, {mirrored} on the mirror passed without local-mirror") };
                assert!(err.contains("isn't the one its release publishes"), "{host}, {mirrored}: {err}");
            }
        }
    }
}
