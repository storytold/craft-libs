//! Original in-memory VICAR records. No archive files or companion labels required.

use craft_image_codecs::Limits;
use craft_image_codecs::vicar::{self, Error, Samples, decode};

const BYTE: &str = "NS=3 NL=2 NB=1 RECSIZE=3 FORMAT='BYTE' BUFSIZ=256";

fn label(len: usize, fields: &str) -> Vec<u8> {
    let mut bytes = format!("LBLSIZE = {len}  {fields}").into_bytes();
    assert!(bytes.len() <= len);
    bytes.resize(len, 0);
    bytes
}

fn file(fields: &str, data: &[u8]) -> Vec<u8> {
    let mut bytes = label(420, fields);
    bytes.extend_from_slice(data);
    bytes
}

#[test]
fn signature_is_the_first_assignment_only() {
    for bytes in [
        b"LBLSIZEX=128".as_slice(),
        b"\0\0\0IMG",
        b"PDS_VERSION_ID = PDS3\nEND\nLBLSIZE=256",
        b"PDS_VERSION_ID = PDS3\n^IMAGE = 2\nEND",
        b"SIMPLE  = T",
        b" LBLSIZE=128",
    ] {
        assert!(!vicar::matches(bytes));
        assert!(matches!(decode(bytes, &Limits::default()), Err(Error::NotVicar)));
    }
    for bad in [b"LBLSIZE=".as_slice(), b"LBLSIZE   = -20", b"LBLSIZE = 12x", b"LBLSIZE=200"] {
        assert!(vicar::matches(bad));
        assert!(matches!(decode(bad, &Limits::default()), Err(Error::Malformed(_))));
    }
}

#[test]
fn spaces_on_either_side_of_the_first_equals_are_allowed() {
    for (before, after) in [(0, 55), (57, 0), (80, 80)] {
        let mut bytes = format!("LBLSIZE{}={}420 {BYTE}", " ".repeat(before), " ".repeat(after)).into_bytes();
        bytes.resize(420, 0);
        bytes.extend([1; 6]);
        assert!(vicar::matches(&bytes));
        assert_eq!(decode(&bytes, &Limits::default()).unwrap().label.len(), 420);
    }
    assert!(!vicar::matches(b"LBLSIZE    X=420"));
    assert!(!vicar::matches(b"LBLSIZE    "));
}

#[test]
fn end_label_can_extend_system_metadata_before_the_first_group() {
    let mut bytes = file(&format!("{BYTE} EOL=1"), &[9; 6]);
    bytes.extend(label(120, "EXTRA=1 PROPERTY='MAP' NS=9"));
    let image = decode(&bytes, &Limits::default()).unwrap();
    assert_eq!(image.system().last(), Some(&("EXTRA", "1")));
    assert_eq!(image.fields.last(), Some(&("NS", "9")));
    assert_eq!(image.samples, Samples::Byte(vec![9; 6]));
}

#[test]
fn end_label_cannot_change_the_record_layout() {
    for field in ["INTFMT='HIGH'", "NLB=1", "NBB=0", "COMPRESS='BASIC'", "ORG='BIL'", "EOL=0", "N1=3", "NB=2"] {
        let mut bytes = file(&format!("{BYTE} EOL=1"), &[9; 6]);
        bytes.extend(label(120, &format!("EXTRA=1 {field} TASK='EDIT'")));
        assert!(decode(&bytes, &Limits::default()).is_err(), "{field}");
    }
}

#[test]
fn header_and_repeated_prefixes_stay_out_of_unsigned_samples() {
    let mut bytes = file(
        "N1=3 N2=+2 N3=1 ORG='BSQ' NS=3 NL=2 NB=1 FORMAT=BYTE NBB=2 NLB=2 RECSIZE=5 BUFSIZ=65535 COMPRESS='NONE'",
        &[42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 91, 92, 0, 127, 128, 93, 94, 255, 4, 12],
    );
    // Arbitrary padding after the first NUL remains available, outside the parsed text.
    bytes[413..420].copy_from_slice(b" NS=7\xff ");
    let image = decode(&bytes, &Limits::default()).unwrap();
    assert_eq!((image.width, image.height), (3, 2));
    assert_eq!(image.label, &bytes[..420]);
    assert_eq!(image.binary_header, &bytes[420..430]);
    assert_eq!(image.prefix(0), Some([91, 92].as_slice()));
    assert_eq!(image.prefix(1), Some([93, 94].as_slice()));
    assert_eq!(image.prefix(2), None);
    assert_eq!(image.samples, Samples::Byte(vec![0, 127, 128, 255, 4, 12]));
}

#[test]
fn signed_measurements_follow_intfmt_even_with_odd_prefixes() {
    let expected = [i16::MIN, -1, 0, 0x1234, i16::MAX, -456];
    for (format, order, high) in [("HALF", "", false), ("WORD", "INTFMT='LOW'", false), ("HALF", "INTFMT='HIGH'", true)] {
        let mut records = Vec::new();
        for row in expected.as_chunks::<3>().0 {
            records.push(0xa5);
            for &sample in row {
                records.extend(if high { sample.to_be_bytes() } else { sample.to_le_bytes() });
            }
        }
        let fields = format!("FORMAT='{format}' BUFSIZ=7 RECSIZE=7 NS=3 NL=2 NB=1 NBB=1 HOST='SUN-4' BINTFMT='HIGH' REALFMT='VAX' {order}");
        let bytes = file(&fields, &records);
        let image = decode(&bytes, &Limits::new(3, 2, 6, 12)).unwrap();
        assert_eq!(image.samples, Samples::Half(expected.to_vec()));
        assert!(matches!(decode(&bytes, &Limits::new(3, 2, 6, 11)), Err(Error::LimitExceeded(_))));
    }
}

#[test]
fn labels_preserve_quoted_text_lists_and_history_across_the_image() {
    let groups = "NOTE='it''s NS=5 TASK=''x''' PROPERTY='MAP' NS=11 WEIGHTS = ( +2.0, -9D-3, 4e+5 ) TASK='EDIT' USER='TEST'";
    let mut bytes = file(&format!("{BYTE} EOL=1 {groups}"), &[9; 6]);
    let end = label(120, "DAT_TIM='Tue Apr 05 04:03:02 1994' TASK='EDIT' FORMAT='REAL' COMPRESS='BASIC' INFO=('x, y','z')");
    bytes.extend(&end);
    let image = decode(&bytes, &Limits::default()).unwrap();
    assert!(image.system().contains(&("NOTE", "'it''s NS=5 TASK=''x'''")));
    assert!(!image.system().contains(&("NS", "11")));
    assert_eq!(image.end_label, Some(end.as_slice()));
    assert_eq!(
        &image.fields[image.system().len()..],
        &[
            ("PROPERTY", "'MAP'"),
            ("NS", "11"),
            ("WEIGHTS", "( +2.0, -9D-3, 4e+5 )"),
            ("TASK", "'EDIT'"),
            ("USER", "'TEST'"),
            ("DAT_TIM", "'Tue Apr 05 04:03:02 1994'"),
            ("TASK", "'EDIT'"),
            ("FORMAT", "'REAL'"),
            ("COMPRESS", "'BASIC'"),
            ("INFO", "('x, y','z')"),
        ]
    );
    assert_eq!(image.samples, Samples::Byte(vec![9; 6]));
}

#[test]
fn exact_fill_and_absent_optional_fields() {
    let mut bytes = format!("LBLSIZE=120 {:>108}", BYTE).into_bytes();
    assert_eq!(bytes.len(), 120);
    bytes.extend(b"NS=123");
    let image = decode(&bytes, &Limits::default()).unwrap();
    assert!(image.end_label.is_none() && image.binary_header.is_empty());
    assert_eq!(image.prefix(0), Some([].as_slice()));
    assert_eq!(image.samples, Samples::Byte(b"NS=123".to_vec()));
}

#[test]
fn no_partial_image_for_any_cut_or_extra_data() {
    let mut bytes = file("EOL=1 NBB=2 NLB=1 RECSIZE=5 BUFSIZ=5 FORMAT=BYTE NS=3 NL=2 NB=1", &[3; 15]);
    bytes.extend(label(60, "TASK='TEST'"));
    assert!(decode(&bytes, &Limits::default()).is_ok());
    for cut in 0..bytes.len() {
        assert!(decode(&bytes[..cut], &Limits::default()).is_err(), "cut {cut}");
    }
    bytes.push(0);
    assert!(decode(&bytes, &Limits::default()).is_err());
    for tail in [label(61, "TASK='TEST'"), label(60, "NBB=0"), label(60, "TASK='unfinished"), vec![0; 60]] {
        bytes.truncate(435);
        bytes.extend(tail);
        assert!(decode(&bytes, &Limits::default()).is_err());
    }
    assert!(decode(&file(BYTE, &[0; 7]), &Limits::default()).is_err());
}

#[test]
fn malformed_layout_never_falls_back_to_a_default_or_history() {
    for field in [
        "N1=2",
        "N2=3",
        "N3=2",
        "LBLSIZE=420",
        "NS=3",
        "NLB=0 NLB=1",
        "NBB=-1",
        "NBB=1",
        "NLB=4294967296",
        "INTFMT='MIDDLE'",
        "EOL=2",
        "EOL=''",
        "EOL=1.0",
        "EOL=(0)",
        "EOL=BAD",
        "PROPERTY=123 COMPRESS='BASIC'",
        "TASK=('EDIT')",
        "ORG='BSQ'ORG='BIP'",
        "S='unfinished",
        "S=(3.0,)",
        "S=('x',2)",
        "S=(1,,2)",
        "S=(2D+)",
        "S=((1))",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567=5",
    ] {
        let bytes = file(&format!("{BYTE} {field}"), &[0; 6]);
        assert!(matches!(decode(&bytes, &Limits::default()), Err(Error::Malformed(_))), "{field}");
    }
    for field in BYTE.split_whitespace() {
        let bytes = file(&format!("{} TASK='TEST' {field}", BYTE.replace(field, "")), &[0; 6]);
        assert!(decode(&bytes, &Limits::default()).is_err(), "missing {field}");
    }
    for changed in ["NS=0", "NL=0", "NB=0", "RECSIZE=0", "RECSIZE=4"] {
        let (key, _) = changed.split_once('=').unwrap();
        let old = BYTE.split_whitespace().find(|v| v.starts_with(key)).unwrap();
        assert!(decode(&file(&BYTE.replace(old, changed), &[0; 6]), &Limits::default()).is_err(), "{changed}");
    }
}

#[test]
fn recognize_but_decline_other_layouts() {
    for field in
        ["ORG='BIL'", "ORG='BIP'", "COMPRESS='BASIC'", "COMPRESS='BASIC2'", "COMPRESS='OTHER'", "TYPE=TABULAR", "TYPE=PARAM", "DIM=2", "N4=1"]
    {
        let bytes = file(&format!("{BYTE} {field}"), &[0; 6]);
        assert!(matches!(decode(&bytes, &Limits::default()), Err(Error::Unsupported(_))), "{field}");
    }
    for fields in [BYTE.replace("NB=1", "NB=3"), BYTE.replace("BYTE", "REAL")] {
        assert!(matches!(decode(&file(&fields, &[]), &Limits::default()), Err(Error::Unsupported(_))));
    }
}

#[test]
fn bound_metadata_and_dimensions_before_sample_allocation() {
    let bytes = file(BYTE, &[0; 6]);
    for limits in [Limits::new(2, 2, 6, 6), Limits::new(3, 1, 6, 6), Limits::new(3, 2, 5, 6)] {
        assert!(matches!(decode(&bytes, &limits), Err(Error::LimitExceeded(_))));
    }
    let huge = file("NS=4294967295 NL=4294967295 NB=1 FORMAT=HALF RECSIZE=2 BUFSIZ=2", &[]);
    assert!(decode(&huge, &Limits::none()).is_err());
    assert!(matches!(decode(b"LBLSIZE=16777217 ", &Limits::none()), Err(Error::LimitExceeded(_))));
    for fields in ["K=1 ".repeat(65_537), format!("K=({}1)", "1,".repeat(65_536))] {
        assert!(matches!(decode(&label(270_000, &fields), &Limits::none()), Err(Error::LimitExceeded(_))));
    }
}

#[test]
fn archive_recovery_preserves_the_exact_suffix_after_all_declared_records() {
    let limits = Limits::default();
    for eol in [0, 1] {
        let mut bytes = file(&format!("{BYTE} EOL={eol}"), &[1, 2, 3, 4, 5, 6]);
        if eol == 1 {
            bytes.extend(label(120, "TASK='EDIT'"));
        }
        assert!(vicar::decode_prefix(&bytes[..bytes.len() - 1], &limits).is_err());
        assert!(vicar::decode_prefix(&bytes, &limits).unwrap().1.is_empty());
        let suffix = b"\0\x02LBLSIZE=9";
        bytes.extend(suffix);
        assert!(matches!(decode(&bytes, &limits), Err(Error::Malformed(_))));
        let (image, remaining) = vicar::decode_prefix(&bytes, &limits).unwrap();
        assert_eq!(remaining, suffix);
        assert_eq!(image.samples, Samples::Byte(vec![1, 2, 3, 4, 5, 6]));
        assert_eq!(image.end_label.is_some(), eol == 1);
        assert!(vicar::decode_prefix(&bytes, &Limits::new(2, 2, 4, 4)).is_err());
    }
}
