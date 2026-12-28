//! Structural checks of written OMF files: the Bento label and TOC, and the required properties of
//! the OMF Interchange 2.0 classes written.

use std::collections::HashMap;

use super::bento::{self, Container};
use super::testbento::{PROPERTY_NAME, Standard};
use super::*;
use crate::model::CItem;
use crate::testdoc::{IDENTITY, sound_only};

/// Every object of a class written has the properties the specification requires of it.
fn assert_required_properties(c: &Container<'_>, by_class: &HashMap<String, Vec<u32>>) {
    let required: &[(&str, &[&str])] = &[
        (
            "HEAD",
            &[
                "OMFI:HEAD:ByteOrder",
                "OMFI:HEAD:LastModified",
                "OMFI:HEAD:Version",
                "OMFI:HEAD:Mobs",
                "OMFI:HEAD:MediaData",
                "OMFI:HEAD:DefinitionObjects",
            ],
        ),
        ("CMOB", &["OMFI:MOBJ:MobID", "OMFI:MOBJ:Slots", "OMFI:MOBJ:LastModified", "OMFI:MOBJ:CreationTime"]),
        ("MMOB", &["OMFI:MOBJ:MobID", "OMFI:MOBJ:Slots", "OMFI:MOBJ:LastModified", "OMFI:MOBJ:CreationTime"]),
        ("SMOB", &["OMFI:MOBJ:MobID", "OMFI:MOBJ:Slots", "OMFI:SMOB:MediaDescription"]),
        ("MSLT", &["OMFI:MSLT:Segment", "OMFI:MSLT:EditRate", "OMFI:MSLT:TrackDesc"]),
        ("TRKD", &["OMFI:TRKD:Origin", "OMFI:TRKD:TrackID"]),
        ("SEQU", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:SEQU:Components"]),
        ("SCLP", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:SCLP:SourceID", "OMFI:SCLP:SourceTrackID", "OMFI:SCLP:StartTime"]),
        ("FILL", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length"]),
        ("TRAN", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:TRAN:CutPoint", "OMFI:TRAN:Effect"]),
        ("EFFE", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:EFFE:EffectKind"]),
        ("ESLT", &["OMFI:ESLT:ArgID", "OMFI:ESLT:ArgValue"]),
        ("CVAL", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:CVAL:Value"]),
        ("EDEF", &["OMFI:EDEF:EffectID"]),
        ("DDEF", &["OMFI:DDEF:DataKindID"]),
        ("TCCP", &["OMFI:CPNT:DataKind", "OMFI:CPNT:Length", "OMFI:TCCP:Start", "OMFI:TCCP:FPS", "OMFI:TCCP:Drop"]),
        ("WAVD", &["OMFI:MDFL:IsOMFI", "OMFI:MDFL:SampleRate", "OMFI:MDFL:Length", "OMFI:WAVD:Summary"]),
        ("WAVE", &["OMFI:MDAT:MobID", "OMFI:WAVE:Data"]),
        ("IDNT", &["OMFI:IDNT:CompanyName", "OMFI:IDNT:ProductName"]),
    ];
    for (k, props) in required {
        let Some(objs) = by_class.get(*k) else {
            assert_eq!(*k, "FILL", "no {k} object");
            continue;
        };
        for &o in objs {
            for prop in *props {
                assert!(c.get(o, prop).is_some(), "{k} {o} lacks {prop}");
            }
        }
    }
}

#[test]
fn written_files_have_the_required_structure() {
    let mut report = Report::default();
    let bytes = write(&sound_only(Some(vec![7; 480 * 4])), &IDENTITY, &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    // label
    let l = &bytes[bytes.len() - bento::LABEL_SIZE..];
    assert_eq!(&l[..8], &bento::MAGIC);
    assert_eq!(u16::from_be_bytes([l[12], l[13]]), 1, "Bento major version");
    let c = Container::open(&bytes).unwrap();
    let class = |o: u32| c.get(o, "OMFI:OOBJ:ObjClass").map(|v| String::from_utf8_lossy(&v).to_string());
    let mut by_class: HashMap<String, Vec<u32>> = HashMap::new();
    for &o in c.objects.keys() {
        if let Some(k) = class(o) {
            by_class.entry(k).or_default().push(o);
        }
    }
    assert_required_properties(&c, &by_class);
    assert_eq!(by_class["HEAD"].len(), 1);
    assert_eq!(by_class["CMOB"].len(), 1);
    let head = by_class["HEAD"][0];
    assert_eq!(c.get(head, "OMFI:HEAD:Version"), Some(vec![2, 0]));
    assert_eq!(c.get(head, "OMFI:HEAD:ByteOrder"), Some(b"MM".to_vec()));
    // object references resolve to objects of the right class
    let refs = |o: u32, p: &str| -> Vec<u32> {
        let v = c.get(o, p).unwrap();
        let n = u16::from_be_bytes([v[0], v[1]]) as usize;
        v[2..].as_chunks::<4>().0.iter().take(n).map(|k| c.resolve(o, u32::from_be_bytes([k[0], k[1], k[2], k[3]]))).collect()
    };
    let one = |o: u32, p: &str| -> u32 { c.resolve(o, u32::from_be_bytes(c.get(o, p).unwrap()[..4].try_into().unwrap())) };
    for m in refs(head, "OMFI:HEAD:Mobs") {
        assert!(matches!(class(m).as_deref(), Some("CMOB" | "MMOB" | "SMOB")));
        for s in refs(m, "OMFI:MOBJ:Slots") {
            assert_eq!(class(s).as_deref(), Some("MSLT"));
            assert_eq!(class(one(s, "OMFI:MSLT:TrackDesc")).as_deref(), Some("TRKD"));
        }
    }
    // embedded media: WAVE data is a WAVE file of the file mob it names
    for w in &by_class["WAVE"] {
        let data = c.get(*w, "OMFI:WAVE:Data").unwrap();
        let (pcm, ch, sr, bits) = crate::pcm::parse_wav(&data).unwrap();
        assert_eq!((pcm.len(), ch, sr, bits), (480 * 4, 2, 48_000, 16));
        let id = c.get(*w, "OMFI:MDAT:MobID").unwrap();
        assert!(by_class["SMOB"].iter().any(|s| c.get(*s, "OMFI:MOBJ:MobID") == Some(id.clone())));
    }
    // the composition's sound sequence: clip, transition, gain effect around a clip
    let cm = by_class["CMOB"][0];
    let slots = refs(cm, "OMFI:MOBJ:Slots");
    assert_eq!(class(one(slots[0], "OMFI:MSLT:Segment")).as_deref(), Some("TCCP"));
    let seq = one(slots[1], "OMFI:MSLT:Segment");
    let comps = refs(seq, "OMFI:SEQU:Components");
    let classes: Vec<String> = comps.iter().map(|&o| class(o).unwrap()).collect();
    assert_eq!(classes, vec!["EFFE", "TRAN", "SCLP"]);
    let len = |o: u32| i32::from_be_bytes(c.get(o, "OMFI:CPNT:Length").unwrap()[..4].try_into().unwrap()) as i64;
    let samples = |f: i64| f * 48_000 / 25;
    assert_eq!(len(comps[0]), samples(55));
    assert_eq!(len(comps[1]), samples(10));
    assert_eq!(len(comps[2]), samples(55));
    assert_eq!(len(seq), samples(100));
    assert_eq!(c.get(one(comps[0], "OMFI:EFFE:EffectKind"), "OMFI:EDEF:EffectID"), Some(b"omfi:effect:MonoAudioGain\0".to_vec()));
}

#[test]
fn bento_values_round_trip() {
    let mut w = bento::Writer::new();
    let a = w.new_object();
    let b = w.new_object();
    w.set(a, "Test:Small", "test:Bytes", &[1, 2]);
    w.set(a, "Test:Empty", "test:Bytes", &[]);
    w.set(b, "Test:Big", "test:Bytes", &vec![9; 100_000]);
    w.set_references(a, &[b]);
    let bytes = w.finish();
    let c = Container::open(&bytes).unwrap();
    assert_eq!(c.get(a, "Test:Small"), Some(vec![1, 2]));
    assert_eq!(c.get(a, "Test:Empty"), Some(vec![]));
    assert_eq!(c.get(b, "Test:Big").map(|v| v.len()), Some(100_000));
    assert_eq!(c.resolve(a, b), b);
    assert_eq!(c.name_of(c.id_of("Test:Big").unwrap()), Some("Test:Big"));
    assert!(Container::open(&bytes[..bytes.len() - 1]).is_err());
}

/// The big-endian file `bytes` of this crate's writer in the layout of the specification. Every value
/// with references names a list of its own, and its keys are not the ids of the objects. The audio has
/// the property name that other programs use.
pub(super) fn in_the_standard_layout(bytes: &[u8]) -> Vec<u8> {
    let c = Container::open(bytes).unwrap();
    let mut b = Standard::new(false);
    let mut lists: Vec<(u32, u32)> = Vec::new();
    for (&obj, props) in &c.objects {
        for p in props.iter().filter(|p| p.prop != bento::OBJ_REFERENCES) {
            let mut value = c.value(p).unwrap();
            if value == b"OMFI:WAVE:Data\0" {
                value = b"OMFI:WAVE:AudioData\0".to_vec();
            }
            let first_key = match c.name_of(p.ty) {
                Some("omfi:ObjRef") => Some(0),
                Some("omfi:ObjRefArray") => Some(2),
                _ => None,
            };
            b.op(1, &[obj, p.prop, p.ty]);
            if let Some(at) = first_key {
                let list = 0x20000 + lists.last().map_or(0, |l| l.0 + 1 - 0x20000);
                b.op(15, &[list]);
                for key in value[at..].as_chunks_mut::<4>().0 {
                    let id = u32::from_be_bytes(*key);
                    *key = (id + 0x5000_0000).to_be_bytes();
                    lists.push((list, id));
                }
            }
            b.segment(5, &value);
        }
    }
    for of_value in lists.chunk_by(|a, b| a.0 == b.0) {
        let pairs: Vec<(u32, u32)> = of_value.iter().map(|&(_, id)| (id + 0x5000_0000, id)).collect();
        b.list(of_value[0].0, &pairs);
    }
    b.finish()
}

#[test]
fn a_file_in_the_standard_layout_reads_like_one_of_ours() {
    let mut report = Report::default();
    let ours = write(&sound_only(Some(vec![7; 480 * 4])), &IDENTITY, &mut report).unwrap();
    let doc = read(&ours, &mut report).unwrap();
    assert_eq!(doc.compositions[0].tracks[0].items.len(), 3);
    assert_eq!(read(&in_the_standard_layout(&ours), &mut report).unwrap(), doc);
    assert!(!report.has_warnings(), "{report}");
}

#[test]
fn a_little_endian_file_reads_its_reference_arrays() {
    let [class, order, mobs, primary, name, ty] = [0x10000, 0x10001, 0x10002, 0x10003, 0x10004, 0x10005];
    let [head, first, second] = [0x10010, 0x10011, 0x10012];
    let mut b = Standard::new(true);
    for (id, text) in [
        (class, "OMFI:OOBJ:ObjClass"),
        (order, "OMFI:HEAD:ByteOrder"),
        (mobs, "OMFI:HEAD:Mobs"),
        (primary, "OMFI:HEAD:PrimaryMobs"),
        (name, "OMFI:MOBJ:Name"),
    ] {
        b.name(id, PROPERTY_NAME, text);
    }
    b.op(1, &[head, class, ty]);
    b.segment(5, b"HEAD");
    b.op(2, &[order, ty]);
    b.segment(5, b"II");
    for (property, list, keys) in [(mobs, 0x20000, &[1, 2][..]), (primary, 0x20001, &[1])] {
        b.op(2, &[property, ty]);
        b.op(15, &[list]);
        let mut value = b.u16(keys.len() as u16).to_vec();
        value.extend(keys.iter().flat_map(|&key| b.u32(key)));
        b.segment(5, &value);
    }
    // the end of a longer name is left after the NUL
    for (id, text) in [(first, "First"), (second, "Second\0name")] {
        b.op(1, &[id, class, ty]);
        b.segment(5, b"CMOB");
        b.op(2, &[name, ty]);
        b.segment(5, text.as_bytes());
    }
    b.list(0x20000, &[(1, first), (2, second)]);
    // the same key stands for another object in the other value
    b.list(0x20001, &[(1, second)]);
    let mut report = Report::default();
    let doc = read(&b.finish(), &mut report).unwrap();
    assert_eq!(doc.compositions.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Second"]);
    assert!(!report.has_warnings(), "{report}");
}

#[test]
fn a_reference_missing_from_its_list_is_reported_and_not_taken_as_an_id() {
    let mut report = Report::default();
    let ours = write(&sound_only(Some(vec![7; 480 * 4])), &IDENTITY, &mut report).unwrap();
    let whole = read(&ours, &mut report).unwrap().compositions.remove(0).tracks.remove(0).items;
    assert!(matches!(whole[..], [CItem::Clip(_), CItem::Transition(_), CItem::Clip(_)]));
    let mut file = in_the_standard_layout(&ours);
    let c = Container::open(&file).unwrap();
    let components = |o: u32| c.get(o, "OMFI:SEQU:Components").filter(|v| v.len() == 2 + 3 * 4);
    let (sequence, value) = c.object_ids().find_map(|o| Some((o, components(o)?))).unwrap();
    // in place of the key of the transition, the value holds its id, which its list does not have as a key
    let id = c.resolver(sequence, "OMFI:SEQU:Components")(value[6..10].try_into().unwrap()).unwrap();
    let at = file.windows(value.len()).position(|w| w == value).unwrap();
    file[at + 6..at + 10].copy_from_slice(&id.to_be_bytes());
    assert!(!report.has_warnings(), "{report}");
    let items = read(&file, &mut report).unwrap().compositions.remove(0).tracks.remove(0).items;
    // the second clip does not move up to the first: the rest of the sequence is a gap
    assert!(matches!(&items[..], [first, CItem::Filler(_)] if *first == whole[0]), "{items:?}");
    assert!(report.mentions("does not list"), "{report}");
}

#[test]
fn embedded_audio_that_cannot_be_read_is_reported() {
    let mut report = Report::default();
    let bytes = write(&sound_only(Some(vec![7; (16 << 20) + 4])), &IDENTITY, &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(read(&bytes, &mut report).unwrap().sources[0].embedded, None);
    assert!(report.mentions("over 16 MiB"), "{report}");
}
