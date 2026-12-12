//! `import()` through the bytes of a bin, as an app calls it.

use craft_avid_media_composer::{EXT_KEY, REFERENCED_BIN, import};
use craft_timeline::fx::Standard;
use craft_timeline::interchange::{BinEntry, ImportOptions, ItemKind, MediaKind, Project, ProjectItem};
use craft_timeline::report::Report;
use craft_timeline::time::{Tick, TimeRange};
use serde_json::Value;

use crate::bin::{Attr, Common, Track, Writer, hex, id};

const PICTURE: u16 = 1;
const SOUND: u16 = 2;

fn opts() -> ImportOptions<'static> {
    ImportOptions { base_dir: None, name: Some("Dailies"), catalog: &Standard, namespace: "test" }
}

fn common(kind: u16, rate: (i32, i16), name: Option<&str>, attributes: u32) -> Common<'_> {
    Common { kind, rate, name, attributes }
}

/// A master of `frames` at 24 fps with a picture track and one sound track recorded at 96 per
/// second, each playing a source mob of its own.
fn master(w: &mut Writer, n: u8, name: &str, frames: i32, placed: bool, attributes: u32) -> [u8; 32] {
    let v = w.source_clip(&common(PICTURE, (24, 0), None, 0), frames, id(100 + n), 1, 0);
    let a = w.source_clip(&common(SOUND, (96, 0), None, 0), frames * 4, id(150 + n), 1, 0);
    let tracks = [Track { number: 1, component: v }, Track { number: 1, component: a }];
    let m = w.mob(&common(0, (24, 0), Some(name), attributes), frames, &tracks, 2, 0, id(n));
    w.member(m, placed);
    id(n)
}

/// A subclip of `master` over `start..start + frames`, recorded the way `attribute_form` says:
/// with `_START`/`_END` and tracks over the whole master, or with tracks over the range.
fn subclip(w: &mut Writer, n: u8, name: &str, (master, master_frames): ([u8; 32], i32), (start, frames): (i32, i32), attribute_form: bool) {
    let (track_start, track_frames, attrs) = if attribute_form { (0, master_frames, (start, start + frames)) } else { (start, frames, (0, frames)) };
    let attributes = w.attributes(&[("_START", Attr::Int(attrs.0)), ("_END", Attr::Int(attrs.1))]);
    let v = w.source_clip(&common(PICTURE, (24, 0), None, 0), track_frames, master, 1, track_start);
    let a = w.source_clip(&common(SOUND, (96, 0), None, 0), track_frames * 4, master, 1, track_start * 4);
    let tracks = [Track { number: 1, component: v }, Track { number: 1, component: a }];
    let m = w.mob(&common(0, (24, 0), Some(name), attributes), track_frames, &tracks, 1, 2, id(n));
    w.member(m, true);
}

fn run(bytes: &[u8]) -> (Project, Report) {
    let mut report = Report::default();
    let imported = import(bytes, &opts(), &mut report).unwrap();
    (imported.project, report)
}

fn named<'p>(p: &'p Project, name: &str) -> &'p ProjectItem {
    p.items.values().find(|i| i.name == name).unwrap_or_else(|| panic!("no item {name}"))
}

fn avid(item: &ProjectItem) -> Value {
    let ext: Value = serde_json::from_str(item.ext.as_deref().unwrap()).unwrap();
    ext[EXT_KEY].clone()
}

fn frames(n: i64) -> Tick {
    Tick::from_units(n, 24)
}

#[test]
fn a_master_is_offline_media_that_keeps_its_identities_and_columns() {
    let mut w = Writer::default();
    let user = w.attributes(&[("Scene", Attr::Text("12A")), ("Take", Attr::Int(3))]);
    let attributes = w.attributes(&[("_USER", Attr::Ref(user))]);
    let m = master(&mut w, 1, "A001C003", 240, true, attributes);
    let (p, _) = run(&w.finish());
    let item = named(&p, "A001C003");
    let ItemKind::Media(media) = &item.kind else { panic!("a master is media") };
    // No path is guessed: the media is found by identity.
    assert!(media.offline);
    assert!(matches!(&media.media, craft_timeline::interchange::MediaRef::File { path } if path.is_empty()));
    assert_eq!(media.info.kind, MediaKind::Movie);
    assert_eq!(media.info.duration, frames(240));
    assert_eq!(item.metadata.get("Scene").map(String::as_str), Some("12A"));
    assert_eq!(item.metadata.get("Take").map(String::as_str), Some("3"));
    let ext = avid(item);
    assert_eq!(ext["mob_id"], hex(m));
    // Each track names the source mob it plays, which is what an app binds media by.
    let sources: Vec<&str> = ext["tracks"].as_array().unwrap().iter().map(|t| t["sources"][0]["mob_id"].as_str().unwrap()).collect();
    assert_eq!(sources, [hex(id(101)), hex(id(151))]);
    assert!(p.root.children.contains(&BinEntry::Item(item.id)));
}

#[test]
fn a_subclip_is_the_same_range_of_its_master_however_the_bin_records_it() {
    let mut ranges = Vec::new();
    for attribute_form in [true, false] {
        let mut w = Writer::default();
        let m = master(&mut w, 1, "Master", 334, true, 0);
        subclip(&mut w, 2, "Master.sub.01", (m, 334), (47, 36), attribute_form);
        let (p, report) = run(&w.finish());
        let sub = named(&p, "Master.sub.01");
        let ItemKind::Subclip { parent, range } = &sub.kind else { panic!("a subclip, attribute_form={attribute_form}: {report:?}") };
        assert_eq!(p.item(*parent).unwrap().name, "Master");
        // The sound track counts at four times the picture rate and still starts at the same point.
        let tracks = avid(sub)["tracks"].as_array().unwrap().len();
        assert_eq!(tracks, 2, "both tracks routed, attribute_form={attribute_form}");
        ranges.push(*range);
    }
    assert_eq!(ranges[0], ranges[1]);
    assert_eq!(ranges[0], TimeRange::new(frames(47), frames(36)));
}

#[test]
fn a_subclip_past_its_master_end_is_shortened_to_the_master() {
    let mut w = Writer::default();
    let m = master(&mut w, 1, "Master", 100, true, 0);
    // The attribute form records the range; the tracks cover the whole master.
    subclip(&mut w, 2, "Long", (m, 100), (90, 30), true);
    let (p, report) = run(&w.finish());
    let ItemKind::Subclip { parent, range } = &named(&p, "Long").kind else { panic!("{report:?}") };
    assert!(range.end() <= p.item(*parent).unwrap().duration());
    assert!(range.duration > Tick::ZERO);
    assert!(report.mentions("shortened to it"));
}

#[test]
fn a_master_only_a_subclip_uses_goes_in_its_own_sub_bin() {
    let mut w = Writer::default();
    let listed = master(&mut w, 1, "Listed", 100, true, 0);
    let held = master(&mut w, 2, "Held", 100, false, 0);
    let _unused = master(&mut w, 3, "Unused", 100, false, 0);
    subclip(&mut w, 4, "From listed", (listed, 100), (10, 20), false);
    subclip(&mut w, 5, "From held", (held, 100), (10, 20), false);
    let (p, _) = run(&w.finish());
    let held_item = named(&p, "Held");
    let sub_bin = p.root.children.iter().find_map(|e| if let BinEntry::Bin(b) = e { Some(b) } else { None }).expect("a sub-bin");
    assert_eq!(sub_bin.name, REFERENCED_BIN);
    assert!(sub_bin.children.contains(&BinEntry::Item(held_item.id)));
    assert!(!p.root.children.contains(&BinEntry::Item(held_item.id)));
    assert_eq!(avid(held_item)["placed"], false);
    // A master no subclip needs is not imported.
    assert!(p.items.values().all(|i| i.name != "Unused"));
    let ItemKind::Subclip { parent, .. } = &named(&p, "From held").kind else { panic!() };
    assert_eq!(*parent, held_item.id);
}

#[test]
fn what_is_not_imported_is_reported_and_the_rest_still_imports() {
    let mut w = Writer::default();
    let a = master(&mut w, 1, "A", 100, true, 0);
    let b = master(&mut w, 2, "B", 100, true, 0);
    // A subclip whose tracks play two different masters is not a range of either.
    let v = w.source_clip(&common(PICTURE, (24, 0), None, 0), 20, a, 1, 10);
    let s = w.source_clip(&common(SOUND, (96, 0), None, 0), 80, b, 1, 40);
    let tracks = [Track { number: 1, component: v }, Track { number: 1, component: s }];
    let mixed = w.mob(&common(0, (24, 0), Some("Mixed"), 0), 20, &tracks, 1, 2, id(3));
    w.member(mixed, true);
    // A subclip whose track is filler then a clip does not start where its clip starts.
    let f = w.filler(&common(PICTURE, (24, 0), None, 0), 5);
    let c = w.source_clip(&common(PICTURE, (24, 0), None, 0), 15, a, 1, 10);
    let seq = w.sequence(&common(PICTURE, (24, 0), None, 0), &[f, c]);
    let gapped = w.mob(&common(0, (24, 0), Some("Gapped"), 0), 20, &[Track { number: 1, component: seq }], 1, 2, id(4));
    w.member(gapped, true);
    // An edited sequence.
    let cut = w.source_clip(&common(PICTURE, (24, 0), None, 0), 50, a, 1, 0);
    let edit = w.mob(&common(0, (24, 0), Some("Edit v1"), 0), 50, &[Track { number: 1, component: cut }], 1, 0, id(5));
    w.member(edit, true);
    let (p, report) = run(&w.finish());
    assert_eq!(p.items.len(), 2, "the two masters");
    for name in ["Mixed", "Gapped"] {
        assert!(report.mentions(&format!("subclip \"{name}\" was not imported")), "{name}: {report:?}");
    }
    assert!(report.mentions("master clips and subclips only: sequences, 1"));
}

#[test]
fn two_listed_masters_with_one_identity_are_refused() {
    let mut w = Writer::default();
    master(&mut w, 1, "A", 100, true, 0);
    master(&mut w, 1, "A copy", 100, true, 0);
    assert!(import(&w.finish(), &opts(), &mut Report::default()).is_err());
}

#[test]
fn a_damaged_bin_fails_or_imports_without_panicking() {
    let mut w = Writer::default();
    let user = w.attributes(&[("Scene", Attr::Text("1"))]);
    let attributes = w.attributes(&[("_USER", Attr::Ref(user))]);
    let m = master(&mut w, 1, "Master", 100, true, attributes);
    master(&mut w, 2, "Held", 100, false, 0);
    subclip(&mut w, 3, "Sub", (m, 100), (10, 20), true);
    subclip(&mut w, 4, "Sub 2", (id(2), 100), (10, 20), false);
    let bytes = w.finish();
    for end in 0..bytes.len() {
        let _ = import(&bytes[..end], &opts(), &mut Report::default());
    }
    for at in 0..bytes.len() {
        for bit in 0..8 {
            let mut mutant = bytes.clone();
            mutant[at] ^= 1 << bit;
            let mut report = Report::default();
            if let Ok(imported) = import(&mutant, &opts(), &mut report) {
                // Whatever imports is a consistent project: every subclip restricts a master
                // inside its extent.
                for item in imported.project.items.values() {
                    if let ItemKind::Subclip { parent, range } = &item.kind {
                        let master = imported.project.item(*parent).expect("a subclip's master is imported");
                        assert!(range.start >= Tick::ZERO && range.end() <= master.duration());
                    }
                }
            }
        }
    }
}

#[test]
fn one_edit_rate_written_as_two_decimals_is_one_rate() {
    let mut w = Writer::default();
    let m = master(&mut w, 1, "Master", 100, true, 0);
    // 24 per second written as 240 × 10⁻¹ inside a sequence that writes it as 24.
    let v = w.source_clip(&common(PICTURE, (240, -1), None, 0), 20, m, 1, 10);
    let seq = w.sequence(&common(PICTURE, (24, 0), None, 0), &[v]);
    let a = w.source_clip(&common(SOUND, (96, 0), None, 0), 80, m, 1, 40);
    let tracks = [Track { number: 1, component: seq }, Track { number: 1, component: a }];
    let sub = w.mob(&common(0, (24, 0), Some("Sub"), 0), 20, &tracks, 1, 2, id(2));
    w.member(sub, true);
    let (p, report) = run(&w.finish());
    let ItemKind::Subclip { range, .. } = &named(&p, "Sub").kind else { panic!("{report:?}") };
    assert_eq!(*range, TimeRange::new(frames(10), frames(20)));
}

#[test]
fn a_master_track_that_repeats_components_is_refused_rather_than_walked_forever() {
    let mut w = Writer::default();
    // Each level lists the one below sixteen times, so the walk grows sixteenfold per level
    // while its depth stays small.
    let mut c = w.filler(&common(PICTURE, (24, 0), None, 0), 1);
    for _ in 0..4 {
        c = w.sequence(&common(PICTURE, (24, 0), None, 0), &[c; 16]);
    }
    let tracks = [Track { number: 1, component: c }];
    let m = w.mob(&common(0, (24, 0), Some("Master"), 0), 100, &tracks, 2, 0, id(1));
    w.member(m, true);
    let err = import(&w.finish(), &opts(), &mut Report::default()).expect_err("refused");
    assert!(err.to_string().contains("components"), "{err}");
}
