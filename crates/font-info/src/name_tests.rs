use std::cell::Cell;

use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::fvar::{AxisInstanceArrays, Fvar, InstanceRecord, VariationAxisRecord};
use write_fonts::types::{Fixed, GlyphId, NameId, Tag};

thread_local! {
    pub(super) static RECORD_VISITS: Cell<usize> = const { Cell::new(0) };
    pub(super) static REVERSE_CMAP_VISITS: Cell<usize> = const { Cell::new(0) };
}

/// A `name` table with `count` UTF-16 records, the last of them carrying ID 30000; one `x` each.
/// `stringOffset` is a `uint16`, so about 5,460 records is as long as a valid table gets.
fn long_name_table(count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(0u16.to_be_bytes());
    out.extend((count as u16).to_be_bytes());
    out.extend(((6 + 12 * count) as u16).to_be_bytes());
    for i in 0..count {
        let id: u16 = if i + 1 == count { 30_000 } else { 1 };
        out.extend(
            [3u16.to_be_bytes(), 1u16.to_be_bytes(), 0x409u16.to_be_bytes(), id.to_be_bytes(), 2u16.to_be_bytes(), (2 * i as u16).to_be_bytes()]
                .concat(),
        );
    }
    for _ in 0..count {
        out.extend([0u8, b'x']); // UTF-16BE "x"
    }
    out
}

/// A font whose `instances` named instances all take their name from ID 30000.
fn many_instances(instances: u16, records: usize) -> Vec<u8> {
    let cmap = Cmap::from_mappings([('a', GlyphId::new(1))]).unwrap();
    let axes = vec![VariationAxisRecord::new(
        Tag::new(b"wght"),
        Fixed::from_f64(100.0),
        Fixed::from_f64(400.0),
        Fixed::from_f64(900.0),
        0,
        NameId::new(30000),
    )];
    let inst: Vec<InstanceRecord> = (0..instances)
        .map(|_| InstanceRecord {
            subfamily_name_id: NameId::new(30000),
            flags: 0,
            coordinates: vec![Fixed::from_f64(400.0)],
            post_script_name_id: None,
        })
        .collect();
    let fvar = Fvar::new(AxisInstanceArrays::new(axes, inst));
    let mut b = FontBuilder::new();
    b.add_table(&cmap).unwrap().add_table(&fvar).unwrap().add_raw(Tag::new(b"name"), long_name_table(records));
    b.build()
}

/// More instances must not multiply the number of name records scanned.
#[test]
fn shared_instance_names_scan_the_long_name_table_once() {
    let records = 5_400;
    for count in [250, 2_000] {
        let bytes = many_instances(count, records);
        RECORD_VISITS.set(0);
        let d = super::read(&bytes, 0).unwrap();
        assert_eq!(d.instances.len(), usize::from(count));
        assert!(d.instances.iter().all(|i| i.name == "x"));
        assert_eq!(RECORD_VISITS.get(), records);
    }
}

/// An inspection needs the feature-list tags alone, even when a face has a long name table and
/// many nominal Unicode mappings that a substitution preview would otherwise scan.
#[test]
fn layout_tag_inspection_does_not_visit_name_records_or_reverse_mappings() {
    let cmap = Cmap::from_mappings((0x1000..0x2000).filter_map(|cp| char::from_u32(cp).map(|c| (c, GlyphId::new(1))))).unwrap();
    let mut builder = FontBuilder::new();
    builder.add_table(&cmap).unwrap().add_raw(Tag::new(b"name"), long_name_table(5_400));
    for (table, feature) in [(b"GSUB", b"liga"), (b"GPOS", b"kern")] {
        let mut layout = vec![0, 1, 0, 0, 0, 10, 0, 12, 0, 24, 0, 0, 0, 1];
        layout.extend_from_slice(feature);
        layout.extend_from_slice(&[0, 8, 0, 0, 0, 0, 0, 0]);
        builder.add_raw(Tag::new(table), layout);
    }
    let bytes = builder.build();
    RECORD_VISITS.set(0);
    REVERSE_CMAP_VISITS.set(0);
    let layout = super::read_layout_tags(&bytes, 0).unwrap();
    assert_eq!(layout.tags, [*b"kern", *b"liga"]);
    assert!(!layout.partial);
    assert_eq!((RECORD_VISITS.get(), REVERSE_CMAP_VISITS.get()), (0, 0), "layout inspection needs neither names nor substituted characters");
    // The same face still supports complete preview reads, and the counters measure real work.
    let details = super::read(&bytes, 0).unwrap();
    assert_eq!(details.features.iter().map(|feature| feature.tag).collect::<Vec<_>>(), layout.tags);
    assert_eq!((RECORD_VISITS.get(), REVERSE_CMAP_VISITS.get()), (5_400, 4_096));
}
