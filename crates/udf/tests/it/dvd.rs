//! DVD-Video: `VIDEO_TS` first, in DVD-Video order, with the backups' gaps.

use super::support::*;
use craft_udf::Source;
use craft_udf::dvd::{self, BUP_GAP_SECTORS};

/// The files of a small DVD-Video disc, out of order: (name, size).
const VIDEO: [(&str, usize); 7] = [
    ("VTS_01_1.VOB", 6244),
    ("VIDEO_TS.IFO", 4096),
    ("VTS_01_0.BUP", 2048),
    ("VIDEO_TS.BUP", 4096),
    ("VTS_01_0.IFO", 2048),
    ("VTS_01_2.VOB", 70_000),
    ("VIDEO_TS.VOB", 0),
];

fn video(gaps: &[(String, u32)]) -> craft_udf::FirstDir {
    let files = VIDEO.iter().enumerate().map(|(i, (name, len))| (name.to_string(), Source::Bytes(pattern(*len, i as u8)))).collect();
    dvd::video_ts(files, gaps)
}

fn sector_of(entries: &[craft_udf::Entry], name: &str) -> u64 {
    find(entries, &format!("VIDEO_TS/{name}")).first_sector().unwrap()
}

#[test]
fn file_order_puts_the_video_manager_then_each_title_set_in_order() {
    let names: Vec<String> = [
        "VTS_10_0.IFO",
        "VTS_02_1.VOB",
        "OTHER.TXT",
        "VTS_02_0.BUP",
        "video_ts.bup",
        "VTS_02_0.VOB",
        "VIDEO_TS.IFO",
        "VTS_02_0.IFO",
        "VTS_02_10.VOB",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let want = [
        "VIDEO_TS.IFO",
        "video_ts.bup",
        "VTS_02_0.IFO",
        "VTS_02_0.VOB",
        "VTS_02_1.VOB",
        "VTS_02_0.BUP",
        "VTS_10_0.IFO",
        "OTHER.TXT",
        "VTS_02_10.VOB",
    ];
    assert_eq!(dvd::file_order(&names), want);
}

#[test]
fn video_files_lie_in_dvd_order_with_a_gap_before_each_backup() {
    let (image, report) = bridge(Some(&video(&[])), &[]);
    let udf = list_udf(&image);
    let iso = list_iso(&image);
    let at = |name| sector_of(&udf, name);
    assert_eq!(at("VIDEO_TS.IFO"), u64::from(report.first_file_sector));
    // Each file follows the one before it; an empty file keeps one sector; a backup comes after the gap.
    assert_eq!(at("VIDEO_TS.VOB"), at("VIDEO_TS.IFO") + 2);
    assert_eq!(at("VIDEO_TS.BUP"), at("VIDEO_TS.VOB") + 1 + u64::from(BUP_GAP_SECTORS));
    assert_eq!(at("VTS_01_0.IFO"), at("VIDEO_TS.BUP") + 2);
    assert_eq!(at("VTS_01_1.VOB"), at("VTS_01_0.IFO") + 1);
    assert_eq!(at("VTS_01_2.VOB"), at("VTS_01_1.VOB") + 4);
    assert_eq!(at("VTS_01_0.BUP"), at("VTS_01_2.VOB") + 35 + u64::from(BUP_GAP_SECTORS));
    for name in ["VIDEO_TS.IFO", "VTS_01_2.VOB", "VTS_01_0.BUP"] {
        assert_eq!(at(name), find(&iso, &format!("VIDEO_TS/{name}")).first_sector().unwrap(), "{name}");
    }
}

#[test]
fn a_gap_moves_its_file_and_every_file_after_it_and_nothing_before() {
    let (plain, _) = bridge(Some(&video(&[])), &[]);
    let (moved, _) = bridge(Some(&video(&[("VTS_01_1.VOB".into(), 5)])), &[]);
    let (plain, moved) = (list_udf(&plain), list_udf(&moved));
    for (name, shift) in [("VIDEO_TS.BUP", 0), ("VTS_01_0.IFO", 0), ("VTS_01_1.VOB", 5), ("VTS_01_2.VOB", 5), ("VTS_01_0.BUP", 5)] {
        assert_eq!(sector_of(&moved, name), sector_of(&plain, name) + shift, "{name}");
    }
}

#[test]
fn content_beside_the_video_leaves_the_video_where_it_was() {
    let (plain, _) = bridge(Some(&video(&[])), &[]);
    let content = [file("Extras/Manual.pdf", &pattern(5000, 9)), file("README.TXT", b"read me")];
    let (with, _) = bridge(Some(&video(&[])), &content);
    let (plain, with_list) = (list_udf(&plain), list_udf(&with));
    for (name, _) in VIDEO {
        assert_eq!(sector_of(&with_list, name), sector_of(&plain, name), "{name}");
    }
    let last_video = VIDEO.iter().map(|(name, _)| sector_of(&with_list, name)).max().unwrap();
    assert!(find(&with_list, "Extras/Manual.pdf").first_sector().unwrap() > last_video);
    // The disc's own names stay out of the content, whatever their case.
    for path in ["video_ts/extra.txt", "Audio_TS"] {
        let mut image = Vec::new();
        let result = craft_udf::write_bridge(&mut image, Some(&video(&[])), &[file(path, b"x")], &options("TEST"));
        assert!(matches!(result, Err(craft_udf::Error::InvalidInput(_))), "{path}");
    }
}

#[test]
fn a_large_root_and_many_directories_move_behind_the_content_and_still_list() {
    let mut content = Vec::new();
    for i in 0..70 {
        content.push(file(&format!("FILE{i:04}.TXT"), &pattern(10, i as u8)));
    }
    for i in 0..200 {
        content.push(file(&format!("DIR{i:04}/A.TXT"), b"abc"));
    }
    let (image, report) = bridge(Some(&video(&[])), &content);
    let (udf, iso) = (list_udf(&image), list_iso(&image));
    // Every name is an ISO 9660 level 1 name already, so both file systems list the same paths.
    assert_eq!(paths(&udf), paths(&iso));
    assert_eq!(udf.iter().filter(|e| !e.is_dir).count(), VIDEO.len() + 270);
    let pvd = sector(&image, 16);
    let (root, path_l) = (le32(pvd, 158), le32(pvd, 140));
    let last_video = VIDEO.iter().map(|(name, _)| sector_of(&udf, name)).max().unwrap();
    assert!(u64::from(root) > last_video && root < report.sectors);
    assert!(u64::from(path_l) > last_video && path_l < report.sectors);
    // The moved path table starts with the root, where the volume descriptor says it is.
    assert_eq!(le32(sector(&image, path_l as usize), 2), root);
}
