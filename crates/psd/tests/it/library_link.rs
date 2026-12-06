//! Library links of linked-layer records (photocraft#18654): the record accessor
//! `LinkedRecord::library_link` and the free `smart::library_link` on the record's item must read
//! every record shape the same way, and fail the same way.

use craft_psd::smart::{LibraryLink, encode_library_linked_file, library_link, linked_records};

#[derive(Debug, PartialEq)]
enum Outcome {
    Link,
    NoLink,
    Error,
}

fn outcome(r: craft_psd::Result<Option<LibraryLink>>) -> Outcome {
    match r {
        Ok(Some(_)) => Outcome::Link,
        Ok(None) => Outcome::NoLink,
        Err(_) => Outcome::Error,
    }
}

/// One record: a length field declaring `declared` bytes, then `body` (item and padding as given).
fn framed(declared: u64, body: &[u8]) -> Vec<u8> {
    let mut out = declared.to_be_bytes().to_vec();
    out.extend(body);
    out
}

fn link() -> LibraryLink {
    LibraryLink {
        element_reference: "cloud-asset://library/element-1".into(),
        name: "Badge".into(),
        library_name: "Shared shapes".into(),
        date_modified: Some(1.7e12),
    }
}

#[test]
fn record_accessor_and_item_reader_agree_on_every_record_shape() {
    let external = encode_library_linked_file("library", "Badge.png", &link());
    let item = linked_records(&external)[0].item().unwrap().to_vec();
    let inside_descriptor = &item[..item.len() - 40];

    // (name, record bytes, expected outcome). A record whose item is complete is read by both
    // readers; one shorter than its length field has no item and is read by the accessor only.
    let table: Vec<(&str, Vec<u8>, Outcome)> = vec![
        ("external link", external.clone(), Outcome::Link),
        ("another kind, kind only", framed(4, b"liFD"), Outcome::NoLink),
        // Padding after a declared length under four is not the kind.
        ("length 1, zero padding", framed(1, b"l\0\0\0"), Outcome::Error),
        ("length 1, padding iFE", framed(1, b"liFE"), Outcome::Error),
        ("length 3, padding D", framed(3, b"liFD"), Outcome::Error),
        ("length 2, padding FE", framed(2, b"liFE"), Outcome::Error),
        ("external, length ends inside its descriptor", framed(inside_descriptor.len() as u64, inside_descriptor), Outcome::Error),
        // Records shorter than their length field.
        ("another kind, longer than the data", framed(40, b"liFD\0\0\0\x07"), Outcome::NoLink),
        ("external, cut off", external[..external.len() - 8].to_vec(), Outcome::Error),
        ("external, cut inside its kind", framed(40, b"liF"), Outcome::Error),
        ("length field only", framed(40, b""), Outcome::Error),
        ("cut inside the length field", vec![0, 0, 0], Outcome::Error),
    ];
    for (name, raw, expected) in table {
        let records = linked_records(&raw);
        assert_eq!(records.len(), 1, "{name}: one record");
        let record = records[0];
        let through_record = outcome(record.library_link());
        assert_eq!(through_record, expected, "{name}: accessor");
        if let Some(item) = record.item() {
            assert_eq!(outcome(library_link(item)), through_record, "{name}: item reader agrees with the accessor");
        }
    }
}
