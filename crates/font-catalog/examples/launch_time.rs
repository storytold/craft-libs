//! Times how an app's launch finds the installed fonts. Each row runs in a process of its own, three times.
//!
//! ```text
//! cargo run --release -p craft-font-catalog --example launch_time
//! ```
//!
//! - `directwrite`: the files of DirectWrite's system fonts, from its font set (Windows).
//! - `gdi`: the files of the fonts GDI has loaded (Windows).
//! - `families`: the files of the shared collection's fonts, looked up one family at a time.
//! - `scan`: a catalog's first scan without a saved font list.
//! - `first` and `saved`: a catalog's first scan that makes a saved font list, and one that finds it.

use std::io::Error;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use craft_font_catalog::{Catalog, FontEnv};

const ROWS: [&str; 6] = ["directwrite", "gdi", "families", "scan", "first", "saved"];

fn main() -> std::io::Result<()> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let [row, list] = args.as_slice() {
        let row = row.to_string_lossy();
        let start = Instant::now();
        match time_row(&row, Path::new(list)) {
            Some(found) => println!("{row:>12} {:>9.1} ms  {found}", start.elapsed().as_secs_f64() * 1000.0),
            None => println!("{row:>12}  not on this system"),
        }
        return Ok(());
    }
    for round in 0..3 {
        // A new folder for each round, so that `first` finds no list. One that exists already is an error.
        let list = std::env::temp_dir().join(format!("craft-font-launch-time-{}-{round}", std::process::id()));
        std::fs::create_dir(&list)?;
        let timed = ROWS.iter().try_for_each(|row| run_row(row, &list));
        let _ = std::fs::remove_dir_all(&list);
        timed?;
    }
    Ok(())
}

/// Times `row` in a process of its own. An error when that process fails, or when `first` leaves no list in `list` for
/// `saved` to find.
fn run_row(row: &str, list: &Path) -> std::io::Result<()> {
    let status = Command::new(std::env::current_exe()?).arg(row).arg(list).status()?;
    if !status.success() {
        return Err(Error::other(format!("{row}: {status}")));
    }
    if row == "first" && std::fs::read_dir(list)?.next().is_none() {
        return Err(Error::other(format!("no font list was saved in {}", list.display())));
    }
    Ok(())
}

/// Does what `row` names and says what it found. `None` where the system has no such list.
fn time_row(row: &str, list: &Path) -> Option<String> {
    match row {
        #[cfg(all(windows, feature = "system"))]
        "directwrite" => craft_font_os_windows::directwrite_font_files(false).map(|files| format!("{} files", files.len())),
        #[cfg(all(windows, feature = "system"))]
        "gdi" => Some(format!("{} files", craft_font_os_windows::gdi_font_files(false).len())),
        #[cfg(all(feature = "system", not(target_arch = "wasm32")))]
        "families" => {
            let mut collection = craft_font_catalog::system::collection();
            let names: Vec<String> = collection.family_names().map(str::to_owned).collect();
            let fonts: usize = names.iter().filter_map(|name| collection.family_by_name(name)).map(|family| family.fonts().len()).sum();
            Some(format!("{} families, {fonts} fonts", names.len()))
        }
        "scan" | "first" | "saved" => {
            let catalog = Catalog::new(FontEnv::from_process()).with_font_service(true);
            if row != "scan" {
                catalog.set_saved_list_dir(Some(list.to_path_buf()));
            }
            Some(format!("{} faces", catalog.rescan()))
        }
        _ => None,
    }
}
