//! DVD-Video: the `VIDEO_TS` directory as the [`FirstDir`] of a bridge image.
//!
//! A DVD-Video disc is a UDF 1.02 + ISO 9660 bridge volume whose `VIDEO_TS` files lie in one run,
//! in a fixed order: `VIDEO_TS.IFO`, `VIDEO_TS.VOB`, `VIDEO_TS.BUP`, then for each title set its
//! `.IFO`, its menu `.VOB`, its title `.VOB` files and its `.BUP`. The navigation files record
//! sector offsets inside that run, so the layout is decided here and the files are written as given.

use crate::{FirstDir, FirstDirFile, Source};

/// The video directory's name.
pub const VIDEO_TS: &str = "VIDEO_TS";
/// The DVD-Audio directory's name, which DVD-Video content may not use in the root.
pub const AUDIO_TS: &str = "AUDIO_TS";
/// Unused sectors left before every `.BUP` file, so that a backup never shares a 16-sector ECC
/// block (ECMA-267 18.1) with the file it backs up. A disc's navigation files count them.
pub const BUP_GAP_SECTORS: u32 = 16;

/// `names` in DVD-Video order: `VIDEO_TS.IFO`, `.VOB`, `.BUP`, then each title set by number, its
/// `.IFO`, its `.VOB` files by number and its `.BUP`, then any other name. Case does not matter.
pub fn file_order(names: &[String]) -> Vec<String> {
    let mut out = names.to_vec();
    out.sort_by_key(|name| order_key(name));
    out
}

/// The `VIDEO_TS` directory of `files` (name, bytes): in [`file_order`], with [`BUP_GAP_SECTORS`]
/// before each `.BUP` and the sectors of `gaps` before the files they name (a title set moved so
/// that a dual-layer disc's layer break falls at the start of an ECC block, which its entry in
/// `VIDEO_TS.IFO` must then say). `AUDIO_TS` is kept out of the root.
pub fn video_ts(files: Vec<(String, Source)>, gaps: &[(String, u32)]) -> FirstDir {
    let names: Vec<String> = files.iter().map(|(name, _)| name.clone()).collect();
    let mut files: Vec<Option<(String, Source)>> = files.into_iter().map(Some).collect();
    let mut ordered = Vec::with_capacity(files.len());
    for name in file_order(&names) {
        let Some((name, source)) = files.iter_mut().find(|slot| slot.as_ref().is_some_and(|(n, _)| *n == name)).and_then(Option::take) else {
            continue;
        };
        let asked: u32 = gaps.iter().filter(|(gap_name, _)| *gap_name == name).fold(0, |sum, (_, sectors)| sum.saturating_add(*sectors));
        let backup = if name.to_ascii_uppercase().ends_with(".BUP") { BUP_GAP_SECTORS } else { 0 };
        ordered.push(FirstDirFile { name, source, gap_before: asked.saturating_add(backup) });
    }
    FirstDir { name: VIDEO_TS.to_string(), files: ordered, reserved_names: vec![AUDIO_TS.to_string()] }
}

fn order_key(name: &str) -> (u8, u32, u8, String) {
    let up = name.to_ascii_uppercase();
    match up.as_str() {
        "VIDEO_TS.IFO" => return (0, 0, 0, up),
        "VIDEO_TS.VOB" => return (1, 0, 0, up),
        "VIDEO_TS.BUP" => return (2, 0, 0, up),
        _ => {}
    }
    if let Some((set, kind, index)) = parse_vts(&up) {
        let sub = match kind {
            Kind::Ifo => 0,
            Kind::Vob => index.saturating_add(1),
            Kind::Bup => 11,
        };
        return (3, set, sub, up);
    }
    (4, 0, 0, up)
}

enum Kind {
    Ifo,
    Vob,
    Bup,
}

/// `VTS_nn_i.EXT`: the title set number, the kind and `i`.
fn parse_vts(name: &str) -> Option<(u32, Kind, u8)> {
    let rest = name.strip_prefix("VTS_")?;
    let (set, rest) = rest.split_once('_')?;
    if set.is_empty() || !set.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let set: u32 = set.parse().ok()?;
    let (index, ext) = rest.split_once('.')?;
    let index = match index.as_bytes() {
        [digit] if digit.is_ascii_digit() => digit - b'0',
        _ => return None,
    };
    let kind = match ext {
        "IFO" => Kind::Ifo,
        "VOB" => Kind::Vob,
        "BUP" => Kind::Bup,
        _ => return None,
    };
    Some((set, kind, index))
}
