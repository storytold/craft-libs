//! `cargo run -p craft-udf --example make_image -- <folder> <out.iso> [--udf250] [label]`
//!
//! Writes an image of a folder's tree: UDF 2.50 with `--udf250` (a Blu-ray folder), else a bridge
//! image of UDF 1.02 and ISO 9660, with the folder's `VIDEO_TS` first in DVD-Video order when it
//! has one. Then lists the image back.
//!
//! A link to a file is followed, also out of the folder: the image holds what the link points to.
//! `out.iso` must not exist yet.

use craft_udf::{ImageFile, Source, WriteOptions, dvd};
use std::path::{Path, PathBuf};

/// Every file under `dir`, as (path inside the image, path on disk).
fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        if entry.file_type()?.is_dir() {
            walk(&entry.path(), &path, out)?;
        } else {
            out.push((path, entry.path()));
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let udf250 = args.iter().position(|a| a == "--udf250").map(|at| args.remove(at)).is_some();
    let [folder, out, rest @ ..] = args.as_slice() else {
        return Err("usage: make_image <folder> <out.iso> [--udf250] [label]".into());
    };
    let options = WriteOptions::new(rest.first().cloned().unwrap_or_else(|| "DISC".into()));
    let mut files = Vec::new();
    walk(Path::new(folder), "", &mut files)?;
    let mut writer = std::io::BufWriter::new(std::fs::File::create_new(out)?);
    let report = if udf250 {
        let files: Vec<ImageFile> = files.into_iter().map(|(path, source)| ImageFile::new(path, Source::Path(source))).collect();
        craft_udf::write_udf250(&mut writer, &files, &[], &options)?
    } else {
        let (video, other): (Vec<_>, Vec<_>) = files.into_iter().partition(|(path, _)| path.starts_with("VIDEO_TS/"));
        let video: Vec<(String, Source)> =
            video.into_iter().map(|(path, source)| (path.trim_start_matches("VIDEO_TS/").to_string(), Source::Path(source))).collect();
        let first = (!video.is_empty()).then(|| dvd::video_ts(video, &[]));
        let other: Vec<ImageFile> = other.into_iter().map(|(path, source)| ImageFile::new(path, Source::Path(source))).collect();
        craft_udf::write_bridge(&mut writer, first.as_ref(), &other, &options)?
    };
    drop(writer);
    println!("{} sectors, file data from sector {}", report.sectors, report.first_file_sector);
    for entry in craft_udf::list_udf(&mut std::fs::File::open(out)?)? {
        println!("{:>12} {:>10} {}", entry.size, entry.first_sector().map_or(String::from("-"), |s| s.to_string()), entry.path);
    }
    Ok(())
}
