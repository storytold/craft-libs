//! Runs the per-user Flatpak bundle migration (`install::linux::migrate_user_bundle`) on this
//! machine, the way an update does: `cargo run -p craft-update --example flatpak_migrate --
//! <app id, e.g. texturecraft> <version, e.g. 0.7.4>`. Point `FLATPAK_USER_DIR` at a scratch
//! folder to keep it off the real installation. Prints `migrated`, `not migrated` or the error.

#[cfg(target_os = "linux")]
fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(id), Some(version)) = (args.next(), args.next()) else {
        eprintln!("usage: flatpak_migrate <app id> <version>");
        std::process::exit(2);
    };
    // As the launcher passes its own catalog entry: any storytold app, suite list or not.
    let repo: &'static str = Box::leak(format!("storytold/{id}").into_boxed_str());
    let id: &'static str = Box::leak(id.into_boxed_str());
    let app = &craft_update::App::new(id, id, "", repo);
    let Some(version) = craft_update::parse_version(&version) else {
        eprintln!("{version} isn't a version");
        std::process::exit(2);
    };
    // The signed catalog allows the move or stops it.
    if let Err(e) = craft_update::Http::new("craft-update-example").and_then(|http| craft_update::catalog::SignedCatalog::fetch(&http)) {
        println!("error: {e}");
        std::process::exit(1);
    }
    match craft_update::install::linux::migrate_user_bundle(app, &app.bundle_id(), &version, &craft_update::Stop::default(), &mut |_| ()) {
        Ok(true) => println!("migrated"),
        Ok(false) => println!("not migrated"),
        Err(e) => {
            println!("error: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
