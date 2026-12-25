//! Structural checks of written AAF files against the required properties and rules of the AAF
//! Object Specification v1.1 and the Edit Protocol, read back through the compound file reader.

use std::collections::{HashMap, HashSet};

use craft_timeline::{FrameRate, Tick};

use super::ids::{self, cls, ddef, def, path, pid};
use super::store::{self, Obj, Value};
use super::*;
use crate::model::{CClip, CItem, CKind, CMarker, CTransition, Gain};
use crate::testdoc::{IDENTITY, clip, composition, picture_and_sound_cut, source, track};

fn document() -> Document {
    // two 48-frame clips from source frames 10 and 200, a 12-frame transition
    picture_and_sound_cut(FrameRate::FPS_24, 48, 12, (10, 200))
}

fn written(doc: &Document, small_sectors: bool) -> Vec<u8> {
    let mut report = Report::default();
    let bytes = write(doc, &WriteOptions { identity: IDENTITY, small_sectors }, &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    bytes
}

fn read_clean(bytes: &[u8]) -> Document {
    let mut report = Report::default();
    let doc = read(bytes, &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    doc
}

fn walk<'a>(o: &'a Obj, out: &mut Vec<&'a Obj>) {
    out.push(o);
    for (_, v) in &o.props {
        match v {
            Value::Strong(c) => walk(c, out),
            Value::StrongVec(v) | Value::StrongSet(v, _) => v.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
}

fn keys_of(o: &Obj, p: u16, key: u16) -> HashSet<Vec<u8>> {
    o.objs(p).iter().filter_map(|d| d.data(key).map(<[u8]>::to_vec)).collect()
}

fn keys(dict: &Obj, p: u16) -> HashSet<Vec<u8>> {
    dict.objs(p).iter().filter_map(|d| d.data(pid::IDENTIFICATION).map(<[u8]>::to_vec)).collect()
}

/// [`document`] with a keyframed gain, a sequence marker, a media marker and a second sound track
/// of embedded audio, so that a file written from it uses every class the writer knows.
fn rich_document() -> Document {
    let rate = FrameRate::FPS_24;
    let mut doc = document();
    let marker =
        |name: &str| CMarker { start: rate.tick_of(30), duration: rate.tick_of(10), name: name.into(), comment: "colour".into(), color: None };
    doc.sources[0].markers.push(marker("Note"));
    let mut embedded = source("item:2", "/m/b.wav", CKind::Sound, rate, 16, None);
    embedded.path = None;
    embedded.length = Tick::from_units(48_000, 48_000);
    embedded.embedded = Some(crate::testdoc::pcm_ramp(48_000, 2, 1));
    doc.sources.push(embedded);
    let comp = &mut doc.compositions[0];
    comp.markers.push(marker("Fix this"));
    let Some(CItem::Clip(first)) = comp.tracks[1].items.first_mut() else { panic!("A1 starts with a clip") };
    first.gain = Some(Gain::Varying { linear: true, points: vec![(Tick::ZERO, 0.25), (rate.tick_of(24), 1.0)] });
    comp.tracks.push(track(CKind::Sound, "A2", 2, vec![CItem::Filler(rate.tick_of(12)), clip(rate, 2, 0, 24, "b")]));
    doc
}

fn weak_target(v: Option<&Value>, path: [u16; 2]) -> Vec<u8> {
    match v {
        Some(Value::Weak(p, k, key)) if *p == path && *k == pid::META_IDENTIFICATION => key.clone(),
        other => panic!("not a weak reference into {path:04x?}: {other:?}"),
    }
}

/// AAF Object Specification v1.1 §5: "An AAF file shall contain the class model being used by the
/// file in the MetaDictionary object's ClassDefinitions and TypeDefinitions properties." LibAAF
/// refuses a file whose ClassDefinitions set is empty (filmcraft#3985). Every property of every
/// object written is defined, with its local tag, on the object's class or an ancestor; every
/// required property defined there is present; and every class, type and reference in that model
/// resolves.
#[test]
fn the_meta_dictionary_holds_the_class_model_of_the_file() {
    for (doc, small, rich) in [(document(), false, false), (rich_document(), false, true), (rich_document(), true, true)] {
        let bytes = written(&doc, small);
        let cf = craft_cfb::CompoundFile::open(&bytes).unwrap();
        assert_eq!(cf.entries[cf.find("MetaDictionary-1").unwrap()].clsid, ids::META_DICTIONARY);
        let root = store::read(&bytes).unwrap();
        let meta = root.strong(pid::ROOT_META_DICTIONARY).unwrap();
        let by_id = |set: u16| -> HashMap<Vec<u8>, &Obj> {
            assert!(matches!(meta.get(set), Some(Value::StrongSet(items, k)) if !items.is_empty() && *k == pid::META_IDENTIFICATION), "{set:#06x}");
            meta.objs(set).iter().map(|o| (o.data(pid::META_IDENTIFICATION).unwrap().to_vec(), o)).collect()
        };
        let (classes, types) = (by_id(pid::META_CLASS_DEFINITIONS), by_id(pid::META_TYPE_DEFINITIONS));
        assert!(classes.values().all(|c| c.class == ids::meta::CLASS_DEFINITION));

        // every class reaches InterchangeObject, or MetaDefinition for the meta-model (each its own
        // parent); every property has a known type
        let interchange_object = ids::class(0x01).to_vec();
        let roots = [interchange_object.clone(), ids::meta_class(0x24).to_vec()];
        // per class: local tag -> required
        let mut defined: HashMap<Vec<u8>, HashMap<u16, bool>> = HashMap::new();
        for (id, c) in &classes {
            let mut at = id.clone();
            for _ in 0..classes.len() {
                at = weak_target(classes[&at].get(pid::CLASS_PARENT), path::META_CLASSES);
                assert!(classes.contains_key(&at), "parent of {id:02x?}");
            }
            assert!(roots.contains(&at), "{id:02x?} reaches {at:02x?}");
            for prop in c.objs(pid::CLASS_PROPERTIES) {
                assert_eq!(prop.class, ids::meta::PROPERTY_DEFINITION);
                assert!(types.contains_key(prop.data(pid::PROPERTY_TYPE).unwrap()), "type of {:?}", prop.string(pid::META_NAME));
                let required = prop.u8(pid::PROPERTY_IS_OPTIONAL) == Some(0);
                assert!(defined.entry(id.clone()).or_default().insert(prop.u16(pid::PROPERTY_LOCAL_ID).unwrap(), required).is_none());
            }
        }
        // every type a type is made of is defined, and every class it refers to
        for t in types.values() {
            for (_, v) in &t.props {
                match v {
                    Value::Weak(p, ..) if *p == path::META_TYPES => assert!(types.contains_key(&weak_target(Some(v), path::META_TYPES))),
                    Value::Weak(..) => assert!(classes.contains_key(&weak_target(Some(v), path::META_CLASSES))),
                    Value::WeakVec(p, _, keys) => assert!(*p == path::META_TYPES.to_vec() && keys.iter().all(|k| types.contains_key(k))),
                    _ => {}
                }
            }
        }

        // every object written uses a defined class and defined properties, and has the required ones
        let header = root.strong(pid::ROOT_HEADER).unwrap();
        let mut all = Vec::new();
        walk(header, &mut all);
        let mut used = HashSet::new();
        for o in all {
            used.insert(o.class);
            let ancestry = |class: &[u8]| {
                let mut at = class.to_vec();
                let mut chain = vec![at.clone()];
                while at != interchange_object {
                    at = weak_target(classes.get(&at).unwrap_or_else(|| panic!("class {at:02x?}")).get(pid::CLASS_PARENT), path::META_CLASSES);
                    chain.push(at.clone());
                }
                chain
            };
            let chain = ancestry(&o.class);
            for (p, _) in &o.props {
                assert!(
                    chain.iter().any(|c| defined.get(c).is_some_and(|d| d.contains_key(p))),
                    "property {p:#06x} of class {:02x?} is not in the meta-dictionary",
                    o.class
                );
            }
            for (p, _) in chain.iter().filter_map(|c| defined.get(c)).flatten().filter(|(_, required)| **required) {
                assert!(o.get(*p).is_some(), "class {:02x?} lacks its required property {p:#06x}", o.class);
            }
        }
        if rich {
            for c in [cls::ESSENCE_DATA, cls::PCM_DESCRIPTOR, cls::COMMENT_MARKER, cls::EVENT_MOB_SLOT, cls::VARYING_VALUE, cls::CONTROL_POINT] {
                assert!(used.contains(&c), "the rich document uses {c:02x?}");
            }
        }
    }
}

/// AAF Object Specification v1.1 §27.19: a weak reference type's TargetSet holds "the AUIDs that
/// specify the properties from the root of the file to the property that has the
/// StrongReferenceSet" of its targets. Walked from the root object through the property
/// definitions in the meta-dictionary, each one reaches a set of objects of the referenced class,
/// by the same local ids that the weak references of that type use in the referenced-properties
/// table, and every written weak reference of that type names an object in that set. Readers that
/// resolve the path (pyaaf2) fail on a step that names no property.
#[test]
fn every_weak_reference_target_path_resolves_from_the_root() {
    let bytes = written(&rich_document(), false);
    let root = store::read(&bytes).unwrap();
    let meta = root.strong(pid::ROOT_META_DICTIONARY).unwrap();
    let classes: HashMap<Vec<u8>, &Obj> =
        meta.objs(pid::META_CLASS_DEFINITIONS).iter().map(|c| (c.data(pid::META_IDENTIFICATION).unwrap().to_vec(), c)).collect();
    let ancestry = |class: &[u8]| -> Vec<&Obj> {
        let mut at = class.to_vec();
        let mut chain = Vec::new();
        loop {
            let c = classes.get(&at).unwrap_or_else(|| panic!("class {at:02x?}"));
            chain.push(*c);
            let parent = weak_target(c.get(pid::CLASS_PARENT), path::META_CLASSES);
            if parent == at {
                return chain;
            }
            at = parent;
        }
    };
    // the definitions of the properties an object of `class` may have
    let properties = |class: &[u8]| -> Vec<&Obj> { ancestry(class).into_iter().flat_map(|c| c.objs(pid::CLASS_PROPERTIES)).collect() };
    // The meta-dictionary's own properties belong to the meta-model, which the dictionary does not
    // describe: their labels and local ids, from the Elements register.
    let meta_model = [
        (
            super::ids::ul([0x06, 0x0E, 0x2B, 0x34, 0x01, 0x01, 0x01, 0x02, 0x06, 0x01, 0x01, 0x07, 0x07, 0x00, 0x00, 0x00]),
            pid::META_CLASS_DEFINITIONS,
        ),
        (
            super::ids::ul([0x06, 0x0E, 0x2B, 0x34, 0x01, 0x01, 0x01, 0x02, 0x06, 0x01, 0x01, 0x07, 0x08, 0x00, 0x00, 0x00]),
            pid::META_TYPE_DEFINITIONS,
        ),
    ];
    let header = root.strong(pid::ROOT_HEADER).unwrap();
    let mut all = Vec::new();
    walk(header, &mut all);

    let weak_types: Vec<&Obj> = meta.objs(pid::META_TYPE_DEFINITIONS).iter().filter(|t| t.class == ids::meta::TYPE_WEAK_REFERENCE).collect();
    assert!(!weak_types.is_empty());
    let mut references = 0;
    for t in weak_types {
        let name = t.string(pid::META_NAME).unwrap_or_default();
        let (first, steps) = t.data(pid::WEAK_TARGET_SET).unwrap().as_chunks::<16>().0.split_first().unwrap();
        let in_meta = *first == ids::ROOT_META_DICTIONARY_PROPERTY;
        let (mut object, mut pids) = match *first {
            ids::ROOT_HEADER_PROPERTY => (header, vec![pid::ROOT_HEADER]),
            ids::ROOT_META_DICTIONARY_PROPERTY => (meta, vec![pid::ROOT_META_DICTIONARY]),
            _ => panic!("{name}: the path starts at no property of the root"),
        };
        let mut targets: &[Obj] = &[];
        for (i, label) in steps.iter().enumerate() {
            let p = if in_meta {
                meta_model.iter().find(|(l, _)| l == label).map(|(_, p)| *p)
            } else {
                properties(&object.class)
                    .into_iter()
                    .find(|d| d.data(pid::META_IDENTIFICATION) == Some(&label[..]))
                    .and_then(|d| d.u16(pid::PROPERTY_LOCAL_ID))
            }
            .unwrap_or_else(|| panic!("{name}: step {} is not a property of class {:02x?}", i + 1, object.class));
            pids.push(p);
            if i + 1 < steps.len() {
                object = object.strong(p).unwrap_or_else(|| panic!("{name}: step {} is not a strong reference", i + 1));
            } else {
                assert!(matches!(object.get(p), Some(Value::StrongSet(..))), "{name}: the path ends at a strong reference set");
                targets = object.objs(p);
                let target = weak_target(t.get(pid::WEAK_REFERENCED_TYPE), path::META_CLASSES);
                assert!(classes.contains_key(&target), "{name}: refers to an undefined class");
                // objects of the meta-model's own classes are not described in the dictionary
                for o in targets.iter().filter(|o| !in_meta || classes.contains_key(&o.class[..])) {
                    assert!(
                        ancestry(&o.class).iter().any(|c| c.data(pid::META_IDENTIFICATION) == Some(&target[..])),
                        "{name}: a target of another class"
                    );
                }
            }
        }
        let id = t.data(pid::META_IDENTIFICATION).unwrap();
        for o in &all {
            for d in properties(&o.class).into_iter().filter(|d| d.data(pid::PROPERTY_TYPE) == Some(id)) {
                if let Some(Value::Weak(path, key_pid, key)) = o.get(d.u16(pid::PROPERTY_LOCAL_ID).unwrap()) {
                    assert_eq!(path, &pids, "{name}: a weak reference stored with another path");
                    assert!(targets.iter().any(|t| t.data(*key_pid) == Some(&key[..])), "{name}: a weak reference to no object of the set");
                    references += 1;
                }
            }
        }
    }
    assert!(references > 0);
}

/// AAF Object Specification v1.1 §8.5: a ParameterDefinition's Type (required) names the type of
/// the parameter's values. Each one written names the Rational type the values are written with,
/// and that type is in the meta-dictionary.
#[test]
fn parameter_definitions_name_the_type_of_their_values() {
    let bytes = written(&rich_document(), false);
    let root = store::read(&bytes).unwrap();
    let types = keys_of(root.strong(pid::ROOT_META_DICTIONARY).unwrap(), pid::META_TYPE_DEFINITIONS, pid::META_IDENTIFICATION);
    let dict = root.strong(pid::ROOT_HEADER).unwrap().strong(pid::DICTIONARY).unwrap();
    let definitions = dict.objs(pid::PARAMETER_DEFINITIONS);
    assert!(!definitions.is_empty());
    for d in definitions {
        let ty = weak_target(d.get(pid::PARAMDEF_TYPE), path::META_TYPES);
        assert_eq!(ty, def::TYPE_RATIONAL, "{:?}", d.string(pid::NAME));
        assert!(types.contains(&ty));
    }
    // and the values use that type: an indirect value's type id follows its byte order
    let mut all = Vec::new();
    walk(&root, &mut all);
    let values: Vec<&[u8]> = all.iter().filter_map(|o| o.data(pid::CONSTANT_VALUE).or(o.data(pid::CP_VALUE))).collect();
    assert!(!values.is_empty());
    assert!(values.iter().all(|v| v.get(1..17) == Some(&def::TYPE_RATIONAL[..])));
}

#[test]
fn written_files_have_the_required_structure() {
    for small in [false, true] {
        let bytes = written(&document(), small);
        assert_written_file(&bytes, small);
    }
}

/// The top-level composition is tagged `Usage_TopLevel`, which the SMPTE Labels register gives as
/// urn:smpte:ul:060e2b34.04010101.0d010102.01010700, stored as the AUID
/// {0d010102-0101-0700-060e-2b3404010101}. Readers that look for it (LibAAF) find no sequence
/// without it.
#[test]
fn the_top_level_composition_has_the_registered_usage_code() {
    let bytes = written(&document(), false);
    let root = store::read(&bytes).unwrap();
    let content = root.strong(pid::ROOT_HEADER).unwrap().strong(pid::CONTENT).unwrap();
    let comp = content.objs(pid::MOBS).iter().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    let usage = [0x02, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x00, 0x07, 0x06, 0x0E, 0x2B, 0x34, 0x04, 0x01, 0x01, 0x01];
    assert_eq!(comp.data(pid::USAGE_CODE), Some(&usage[..]));
}

/// Files from FilmCraft 0.16 and earlier tag the top-level composition with the unregistered label
/// 060e2b34.04010105.0d011201.02030000. They still import: the composition no other one uses is
/// the edit.
#[test]
fn files_with_the_old_usage_code_still_import() {
    let bytes = written(&document(), false);
    let mut root = store::read(&bytes).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    for mob in objs_mut(content, pid::MOBS).iter_mut().filter(|m| m.class == cls::COMPOSITION_MOB) {
        mob.set(pid::USAGE_CODE, Value::Data(def::USAGE_TOP_LEVEL_OLD.to_vec()));
    }
    let old_file = store::write(&root, craft_cfb::Version::V4).unwrap();
    let got = read_clean(&old_file);
    assert_eq!(got.compositions.len(), 1);
    assert_eq!(got, read_clean(&bytes));
}

/// A vendor subclass of SourceClip (here two levels deep), defined in the file's meta dictionary,
/// reads as a SourceClip; classes whose chain never reaches a built-in class, even in a loop,
/// change nothing.
#[test]
fn extension_classes_read_as_the_built_in_class_they_derive_from() {
    let bytes = written(&document(), false);
    let mut root = store::read(&bytes).unwrap();
    let (vendor, sub, a, b) = ([0xA1; 16], [0xA2; 16], [0xB1; 16], [0xB2; 16]);
    let definition = |id: store::Auid, parent: store::Auid| {
        Obj::new(ids::ul([0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x01, 0x02, 0x01, 0x00, 0x00]))
            .data_prop(pid::META_IDENTIFICATION, id.to_vec())
            .with(
                pid::CLASS_PARENT,
                Value::Weak(vec![pid::ROOT_META_DICTIONARY, pid::META_CLASS_DEFINITIONS], pid::META_IDENTIFICATION, parent.to_vec()),
            )
    };
    let meta = strong_mut(&mut root, pid::ROOT_META_DICTIONARY);
    objs_mut(meta, pid::META_CLASS_DEFINITIONS).extend([
        definition(vendor, cls::SOURCE_CLIP),
        definition(sub, vendor),
        definition(a, b),
        definition(b, a),
    ]);
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let comp = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    let mut renamed = 0;
    for slot in objs_mut(comp, pid::SLOTS) {
        let segment = strong_mut(slot, pid::SEGMENT);
        if segment.class != cls::SEQUENCE {
            continue;
        }
        for c in objs_mut(segment, pid::COMPONENTS).iter_mut().filter(|c| c.class == cls::SOURCE_CLIP) {
            c.class = sub;
            renamed += 1;
        }
    }
    assert!(renamed > 0);
    let extended = store::write(&root, craft_cfb::Version::V4).unwrap();
    assert_eq!(read_clean(&extended), read_clean(&bytes));
}

/// A file that holds one edit tagged with each label (a tool merged a composition from an older
/// file into a newer one) imports both edits.
#[test]
fn edits_tagged_with_either_usage_code_both_import() {
    let bytes = written(&document(), false);
    let mut root = store::read(&bytes).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let mobs = objs_mut(content, pid::MOBS);
    let mut old = mobs.iter().find(|m| m.class == cls::COMPOSITION_MOB).unwrap().clone();
    let mut id = old.mob_id(pid::MOB_ID).unwrap();
    id[31] ^= 0xFF;
    old.set(pid::MOB_ID, Value::Data(id.to_vec()));
    old.set(pid::MOB_NAME, Value::Data(store::utf16z("Old")));
    old.set(pid::USAGE_CODE, Value::Data(def::USAGE_TOP_LEVEL_OLD.to_vec()));
    mobs.push(old);
    let mixed = store::write(&root, craft_cfb::Version::V4).unwrap();
    let document = read_clean(&mixed);
    let mut ids: Vec<_> = document.compositions.iter().map(|c| c.aaf_mob_id.as_deref().unwrap()).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())));
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 2, "each composition keeps its own MobID");
    let mut names: Vec<String> = document.compositions.into_iter().map(|c| c.name).collect();
    names.sort();
    assert_eq!(names, ["Old", "S"]);
}

fn assert_written_file(bytes: &[u8], small: bool) {
    assert_compound_file(bytes, small);
    let root = store::read(bytes).unwrap();
    assert!(root.strong(pid::ROOT_META_DICTIONARY).is_some());
    let header = root.strong(pid::ROOT_HEADER).unwrap();
    let content = assert_header(header);
    let dict = header.strong(pid::DICTIONARY).unwrap();
    let definitions = Definitions {
        data: keys(dict, pid::DATA_DEFINITIONS),
        operations: keys(dict, pid::OPERATION_DEFINITIONS),
        interpolation: keys(dict, pid::INTERPOLATION_DEFINITIONS),
        containers: keys(dict, pid::CONTAINER_DEFINITIONS),
        parameters: keys(dict, pid::PARAMETER_DEFINITIONS),
    };
    let mobs = content.objs(pid::MOBS);
    let comp = assert_mob_set(content, mobs);
    for mob in mobs {
        assert_mob(mob, mobs, &definitions);
    }
    assert_composition(comp);
}

fn assert_compound_file(bytes: &[u8], small: bool) {
    let cf = craft_cfb::CompoundFile::open(bytes).unwrap();
    assert_eq!(cf.version, if small { 3 } else { 4 });
    assert_eq!(cf.root().clsid, ids::ROOT);
    let references = cf.read_path("referenced properties").unwrap();
    let pids: Vec<u16> = references[7..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert!(pids.windows(3).any(|w| w == path::DATA_DEFS));
    let header = cf.find("Header-2").unwrap();
    assert_eq!(cf.entries[header].clsid, cls::HEADER);
    assert!(cf.read_path("Header-2/properties").unwrap().starts_with(&[0x4C, 0x20]));
}

fn assert_header(header: &Obj) -> &Obj {
    for req in [pid::BYTE_ORDER, pid::LAST_MODIFIED, pid::CONTENT, pid::DICTIONARY, pid::VERSION, pid::IDENTIFICATION_LIST, pid::OBJECT_MODEL_VERSION]
    {
        assert!(header.get(req).is_some(), "Header property {req:#06x}");
    }
    assert_eq!(header.auid(pid::OPERATIONAL_PATTERN), Some(def::OP_EDIT_PROTOCOL));
    let ident = &header.objs(pid::IDENTIFICATION_LIST)[0];
    for req in [pid::COMPANY_NAME, pid::PRODUCT_NAME, pid::PRODUCT_VERSION_STRING, pid::PRODUCT_ID, pid::DATE, pid::GENERATION_AUID] {
        assert!(ident.get(req).is_some(), "Identification property {req:#06x}");
    }
    header.strong(pid::CONTENT).unwrap()
}

struct Definitions {
    data: HashSet<Vec<u8>>,
    operations: HashSet<Vec<u8>>,
    interpolation: HashSet<Vec<u8>>,
    containers: HashSet<Vec<u8>>,
    parameters: HashSet<Vec<u8>>,
}

fn assert_mob_set<'a>(content: &Obj, mobs: &'a [Obj]) -> &'a Obj {
    let mob_ids: Vec<[u8; 32]> = mobs.iter().map(|m| m.mob_id(pid::MOB_ID).unwrap()).collect();
    assert_eq!(mob_ids.iter().collect::<HashSet<_>>().len(), mob_ids.len(), "unique mob ids");
    assert!(matches!(content.get(pid::MOBS), Some(Value::StrongSet(_, k)) if *k == pid::MOB_ID));
    let compositions: Vec<&Obj> = mobs.iter().filter(|m| m.class == cls::COMPOSITION_MOB).collect();
    assert_eq!(compositions.len(), 1);
    assert_eq!(compositions[0].auid(pid::USAGE_CODE), Some(def::USAGE_TOP_LEVEL));
    assert_eq!(mobs.iter().filter(|m| m.class == cls::MASTER_MOB).count(), 1);
    assert_eq!(mobs.iter().filter(|m| m.class == cls::SOURCE_MOB).count(), 3, "picture file, sound file, tape");
    compositions[0]
}

fn assert_mob(mob: &Obj, mobs: &[Obj], definitions: &Definitions) {
    for req in [pid::MOB_ID, pid::MOB_NAME, pid::SLOTS, pid::MOB_LAST_MODIFIED, pid::MOB_CREATION_TIME] {
        assert!(mob.get(req).is_some(), "Mob property {req:#06x}");
    }
    assert_source_descriptor(mob, &definitions.containers);
    for slot in mob.objs(pid::SLOTS) {
        assert!(slot.get(pid::SLOT_ID).is_some() && slot.get(pid::SEGMENT).is_some());
        if slot.class == cls::TIMELINE_MOB_SLOT {
            assert!(slot.rational(pid::EDIT_RATE).is_some_and(|r| r.0 > 0 && r.1 > 0));
            assert!(slot.get(pid::ORIGIN).is_some());
        }
    }
    let mut all = Vec::new();
    walk(mob, &mut all);
    for component in all {
        assert_component(component, mobs, definitions);
    }
}

fn assert_source_descriptor(mob: &Obj, containers: &HashSet<Vec<u8>>) {
    if mob.class != cls::SOURCE_MOB {
        return;
    }
    let descriptor = mob.strong(pid::ESSENCE_DESCRIPTION).expect("SourceMob::EssenceDescription");
    if descriptor.class != cls::TAPE_DESCRIPTOR {
        for req in [pid::SAMPLE_RATE, pid::FILE_LENGTH, pid::CONTAINER_FORMAT] {
            assert!(descriptor.get(req).is_some(), "FileDescriptor property {req:#06x}");
        }
        assert!(containers.contains(descriptor.weak_key(pid::CONTAINER_FORMAT).unwrap()));
        let url = descriptor.objs(pid::LOCATOR)[0].string(pid::URL_STRING).unwrap();
        assert_eq!(url, "file:///m/a.mov");
    }
    if descriptor.class == cls::PCM_DESCRIPTOR {
        assert_eq!(descriptor.u32(pid::CHANNELS), Some(2));
        assert_eq!(descriptor.u32(pid::QUANTIZATION_BITS), Some(24));
        assert_eq!(descriptor.u16(pid::BLOCK_ALIGN), Some(6));
    }
}

fn assert_component(o: &Obj, mobs: &[Obj], definitions: &Definitions) {
    if is_component(o) {
        let dd = o.weak_key(pid::DATA_DEFINITION).expect("Component::DataDefinition");
        assert!(definitions.data.contains(dd), "data definition in the dictionary");
        let event_seq = o.class == cls::SEQUENCE && dd == ddef::DESCRIPTIVE_METADATA;
        assert!(event_seq || o.get(pid::LENGTH).is_some(), "Component::Length");
    }
    if o.class == cls::SOURCE_CLIP {
        assert_source_clip(o, mobs);
    } else if o.class == cls::OPERATION_GROUP {
        assert_operation_group(o, definitions);
    } else if o.class == cls::SEQUENCE && o.get(pid::LENGTH).is_some() {
        assert_sequence_length(o);
    }
}

fn is_component(o: &Obj) -> bool {
    [cls::FILLER, cls::SOURCE_CLIP, cls::SEQUENCE, cls::TRANSITION, cls::OPERATION_GROUP, cls::TIMECODE, cls::COMMENT_MARKER].contains(&o.class)
}

fn assert_source_clip(clip: &Obj, mobs: &[Obj]) {
    let id = clip.mob_id(pid::SOURCE_ID).unwrap();
    let slot = clip.u32(pid::SOURCE_MOB_SLOT_ID).unwrap();
    assert!(clip.get(pid::START_TIME).is_some());
    if id != [0; 32] {
        let target = mobs.iter().find(|m| m.mob_id(pid::MOB_ID) == Some(id)).expect("source clip target in the file");
        assert!(target.objs(pid::SLOTS).iter().any(|s| s.u32(pid::SLOT_ID) == Some(slot)), "target slot exists");
    }
}

fn assert_operation_group(group: &Obj, definitions: &Definitions) {
    assert!(definitions.operations.contains(group.weak_key(pid::OPERATION).unwrap()));
    for parameter in group.objs(pid::PARAMETERS) {
        assert!(definitions.parameters.contains(parameter.auid(pid::PARAMETER_DEFINITION).unwrap().as_slice()));
        if parameter.class == cls::VARYING_VALUE {
            assert!(definitions.interpolation.contains(parameter.weak_key(pid::INTERPOLATION).unwrap()));
            assert!(!parameter.objs(pid::POINT_LIST).is_empty());
        }
    }
}

fn assert_sequence_length(sequence: &Obj) {
    let components = sequence.objs(pid::COMPONENTS);
    let sum = components
        .iter()
        .enumerate()
        .map(|(i, component)| {
            let len = component.i64(pid::LENGTH).unwrap();
            if component.class == cls::TRANSITION {
                assert!(i > 0 && i + 1 < components.len(), "transition at a sequence end");
                assert!(components[i - 1].class != cls::TRANSITION && components[i + 1].class != cls::TRANSITION);
                assert!(components[i - 1].i64(pid::LENGTH).unwrap() >= len && components[i + 1].i64(pid::LENGTH).unwrap() >= len);
                let cut = component.i64(pid::CUT_POINT).unwrap();
                assert!((0..=len).contains(&cut));
                assert!(component.strong(pid::OPERATION_GROUP).is_some());
                -len
            } else {
                len
            }
        })
        .sum::<i64>();
    assert_eq!(sum, sequence.i64(pid::LENGTH).unwrap(), "sequence length = segments − transitions");
}

fn assert_composition(comp: &Obj) {
    let slots = comp.objs(pid::SLOTS);
    let tc = slots[0].strong(pid::SEGMENT).unwrap();
    assert_eq!(tc.class, cls::TIMECODE);
    assert_eq!(tc.u16(pid::TC_FPS), Some(24));
    let video = slots[1].strong(pid::SEGMENT).unwrap().objs(pid::COMPONENTS);
    assert_eq!(video.iter().map(|c| c.class).collect::<Vec<_>>(), vec![cls::SOURCE_CLIP, cls::TRANSITION, cls::SOURCE_CLIP]);
    assert_eq!(video[0].i64(pid::LENGTH), Some(54), "outgoing clip extends to the transition end");
    assert_eq!(video[2].i64(pid::LENGTH), Some(54), "incoming clip starts at the transition start");
    assert_eq!(video[2].i64(pid::START_TIME), Some(194));
    assert_eq!(video[1].i64(pid::CUT_POINT), Some(6));
    assert_eq!(video[1].strong(pid::OPERATION_GROUP).unwrap().weak_key(pid::OPERATION), Some(&def::VIDEO_DISSOLVE[..]));
    assert_audio_composition_slot(&slots[2]);
}

fn assert_audio_composition_slot(slot: &Obj) {
    let audio = slot.strong(pid::SEGMENT).unwrap().objs(pid::COMPONENTS);
    assert_eq!(slot.rational(pid::EDIT_RATE), Some((48_000, 1)));
    assert_eq!(audio[2].class, cls::OPERATION_GROUP);
    assert_eq!(audio[2].weak_key(pid::OPERATION), Some(&def::MONO_AUDIO_GAIN[..]));
    let amplitude = audio[2].objs(pid::PARAMETERS)[0].data(pid::CONSTANT_VALUE).unwrap();
    let (numerator, denominator) = store::rational_of(&amplitude[17..]).unwrap();
    assert!((numerator as f64 / denominator as f64 - 10f64.powf(-3.0 / 20.0)).abs() < 1e-4);
    assert_eq!(audio[1].strong(pid::OPERATION_GROUP).unwrap().weak_key(pid::OPERATION), Some(&def::MONO_AUDIO_DISSOLVE[..]));
}

#[test]
fn store_round_trips_every_stored_form() {
    let leaf = |n: u8| Obj::new([n; 16]).data_prop(0x1B01, vec![n; 16]);
    let root = Obj::new(ids::ROOT)
        .data_prop(0x0003, vec![1, 2, 3])
        .with(0x0004, Value::Strong(Box::new(leaf(1).with(0x0005, Value::StrongVec(vec![leaf(2), leaf(3)])))))
        .with(
            0x0002,
            Value::Strong(Box::new(
                Obj::new([9; 16])
                    .with(0x3B04, Value::Strong(Box::new(Obj::new([8; 16]).with(0x2605, Value::StrongSet(vec![leaf(4), leaf(5)], 0x1B01))))),
            )),
        )
        .with(0x0006, Value::Weak(path::DATA_DEFS.to_vec(), 0x1B01, vec![5; 16]))
        .with(0x0007, Value::WeakVec(path::DATA_DEFS.to_vec(), 0x1B01, vec![vec![4; 16], vec![5; 16]]))
        .with(0x0008, Value::Stream((0..10_000u32).map(|i| i as u8).collect()));
    for v in [craft_cfb::Version::V3, craft_cfb::Version::V4] {
        let bytes = store::write(&root, v).unwrap();
        assert_eq!(store::read(&bytes).unwrap(), root);
    }
    // a data value longer than a property can hold is an error, not a panic
    assert!(store::write(&Obj::new(ids::ROOT).data_prop(1, vec![0; 70_000]), craft_cfb::Version::V4).is_err());
}

/// The property `p` of `o` as a list of objects, to change.
fn objs_mut(o: &mut Obj, p: u16) -> &mut Vec<Obj> {
    match o.props.iter_mut().find(|(k, _)| *k == p).map(|(_, v)| v) {
        Some(Value::StrongVec(v)) | Some(Value::StrongSet(v, _)) => v,
        _ => panic!("no object list {p:#06x}"),
    }
}

fn strong_mut(o: &mut Obj, p: u16) -> &mut Obj {
    match o.props.iter_mut().find(|(k, _)| *k == p).map(|(_, v)| v) {
        Some(Value::Strong(v)) => v,
        _ => panic!("no object {p:#06x}"),
    }
}

fn is_picture(o: &Obj) -> bool {
    o.weak_key(pid::DATA_DEFINITION) == Some(&ddef::PICTURE[..])
}

/// How Premiere Pro 26.5.2 lays a sequence with a nested sequence out in AAF (seen in a file it
/// exported): every composition is tagged top-level, the nested one too; all video tracks of a
/// composition are in ONE slot, a nested scope with a segment per track, lowest first; a clip of
/// the nested sequence is a source clip that points at its composition. Our own file is rewritten
/// into that layout and must read back as the same edit.
#[test]
fn premiere_style_layers_and_nested_compositions_are_read() {
    let r = FrameRate::FPS_24;
    // "Outer": media on V1 and V3, the sequence "S" nested on V2 with its sound on A1
    let mut inner = document();
    let nested_start = 37_000;
    inner.compositions[0].start_tc = nested_start;
    let mut sources = inner.sources.clone();
    for kind in [CKind::Picture, CKind::Sound] {
        let mut nest = source("seq:2", "S", kind, r, 16, None);
        (nest.path, nest.nested, nest.length, nest.width, nest.height) = (None, Some(0), r.tick_of(96), 1920, 1080);
        sources.push(nest);
    }
    let gap = |frames: i64| CItem::Filler(r.tick_of(frames));
    let outer = composition(
        "Outer",
        r,
        vec![
            track(CKind::Picture, "V1", 1, vec![clip(r, 0, 5, 30, "a")]),
            track(CKind::Picture, "V2", 2, vec![gap(10), clip(r, 2, 12, 40, "S")]),
            track(CKind::Picture, "V3", 3, vec![gap(60), clip(r, 0, 100, 20, "a")]),
            track(CKind::Sound, "A1", 1, vec![gap(10), clip(r, 3, 12, 40, "S")]),
        ],
    );
    let ours = written(&Document { compositions: vec![outer], sources, nested: inner.compositions }, false);

    let mut root = store::read(&ours).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let mut compositions = 0;
    for mob in objs_mut(content, pid::MOBS).iter_mut().filter(|m| m.class == cls::COMPOSITION_MOB) {
        compositions += 1;
        mob.set(pid::USAGE_CODE, Value::Data(def::USAGE_TOP_LEVEL.to_vec()));
        let nested = mob.string(pid::MOB_NAME).as_deref() == Some("S");
        let slots = objs_mut(mob, pid::SLOTS);
        if nested {
            // Put the auxiliary clock first so choosing by slot order would return its time.
            let aux = auxiliary_clock(slots);
            slots.insert(0, aux);
        }
        let picture: Vec<usize> = slots.iter().enumerate().filter(|(_, s)| s.strong(pid::SEGMENT).is_some_and(is_picture)).map(|(i, _)| i).collect();
        let layers: Vec<Obj> = picture.iter().map(|&i| slots[i].strong(pid::SEGMENT).unwrap().clone()).collect();
        let length = layers.iter().filter_map(|l| l.i64(pid::LENGTH)).max().unwrap_or(0);
        let scope = Obj::new(cls::NESTED_SCOPE)
            .with(pid::DATA_DEFINITION, Value::Weak(path::DATA_DEFS.to_vec(), pid::IDENTIFICATION, ddef::PICTURE.to_vec()))
            .data_prop(pid::LENGTH, length.to_le_bytes().to_vec())
            .with(pid::NESTED_SLOTS, Value::StrongVec(layers));
        // the first video slot keeps its id (clips of the nested sequence point at it) and holds
        // every layer; the other video slots go
        slots[picture[0]].set(pid::SEGMENT, Value::Strong(Box::new(scope)));
        for &i in picture[1..].iter().rev() {
            slots.remove(i);
        }
    }
    assert_eq!(compositions, 2);
    let theirs = store::write(&root, craft_cfb::Version::V4).unwrap();
    assert_ne!(theirs, ours);

    let preview = preview::Preview::open(std::io::Cursor::new(theirs.clone()), &Default::default(), &mut Report::default()).unwrap();
    let doc = preview.document();
    let sound = doc.compositions[0].tracks.iter().find(|t| t.kind == CKind::Sound).unwrap();
    let nested = sound
        .items
        .iter()
        .find_map(|item| match item {
            CItem::Clip(c) => doc.sources[c.source].nested,
            _ => None,
        })
        .unwrap();
    let [addressed] = doc.nested[nested].tracks.as_slice() else { panic!("preview lost the addressed slot") };
    assert_eq!(addressed.kind, CKind::Sound);
    assert_eq!(doc.nested[nested].start_tc, nested_start);

    let want = read_clean(&ours);
    let got = read_clean(&theirs);
    // one edit; the nested composition is one it uses, not a second edit
    assert_eq!(got.compositions.len(), 1);
    assert_eq!(got.nested.len(), 1);
    // layers of one slot share its name and are all as long as the scope: the same edit apart
    // from picture track names and gaps after the last clip
    let edit = |mut doc: Document| {
        for t in doc.compositions.iter_mut().chain(&mut doc.nested).flat_map(|c| &mut c.tracks).filter(|t| t.kind == CKind::Picture) {
            t.name.clear();
            while matches!(t.items.last(), Some(CItem::Filler(_))) {
                t.items.pop();
            }
        }
        doc
    };
    assert_eq!(edit(got.clone()), edit(want));
    // and that edit is the one that was written: three video tracks, the nest on the second
    let q = &got.compositions[0];
    let picture: Vec<_> = q.tracks.iter().filter(|t| t.kind == CKind::Picture).collect();
    assert_eq!(picture.iter().map(|t| t.items.iter().filter(|i| matches!(i, CItem::Clip(_))).count()).collect::<Vec<_>>(), [1, 1, 1]);
    let nest_of = |kind: CKind| {
        let t = q.tracks.iter().filter(|t| t.kind == kind).nth(if kind == CKind::Picture { 1 } else { 0 }).unwrap();
        let [CItem::Filler(gap), CItem::Clip(c), ..] = &t.items[..] else { panic!("{:?}", t.items) };
        (*gap, c.len, c.start, got.sources[c.source].nested, got.sources[c.source].name.clone())
    };
    assert_eq!(nest_of(CKind::Picture), (r.tick_of(10), r.tick_of(40), r.tick_of(12), Some(0), "S".to_string()));
    assert_eq!(nest_of(CKind::Sound), nest_of(CKind::Picture));
    assert_eq!(got.nested[0].name, "S");
}

/// A slot's name is the track's name, whatever it starts with; a track without one reads back
/// without one.
#[test]
fn audio_tracks_keep_their_names() {
    for name in ["Dialogue.Dialogue-1", "Dialogue.Dialogue-1 L", "", "é", "音声", "🎤 Dialogue", "Ä1"] {
        let mut doc = document();
        doc.compositions[0].tracks[1].name = name.into();
        let back = read_clean(&written(&doc, false));
        assert_eq!(back.compositions[0].tracks[1].name, name);
    }
}

#[test]
fn unnamed_source_clip_uses_the_referenced_master_name() {
    let mut doc = crate::testdoc::sound_only(None);
    let name = doc.sources[0].name.clone();
    for item in &mut doc.compositions[0].tracks[0].items {
        if let CItem::Clip(clip) = item {
            clip.name = name.clone();
        }
    }
    let mut root = store::read(&written(&doc, false)).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let master = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    master.set(pid::MOB_NAME, Value::Data(store::utf16z("Master edit")));
    let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
    let back = read_clean(&bytes);
    let clip = back.compositions[0].tracks[0]
        .items
        .iter()
        .find_map(|item| match item {
            CItem::Clip(c) => Some(c),
            _ => None,
        })
        .unwrap();
    assert_eq!(clip.name, "Master edit");
}

#[test]
fn sound_source_offsets_use_audio_sample_rate_on_disk() {
    let doc = crate::testdoc::sound_only(None);
    let bytes = written(&doc, false);
    let root = store::read(&bytes).unwrap();
    let mut all = Vec::new();
    walk(&root, &mut all);
    let starts: Vec<i64> = all.iter().filter(|o| o.class == cls::SOURCE_CLIP).filter_map(|o| o.i64(pid::START_TIME)).collect();
    assert!(starts.contains(&19_200), "expected 0.4 seconds at 48 kHz: {starts:?}");
    let back = read_clean(&bytes);
    let clip = back.compositions[0].tracks[0]
        .items
        .iter()
        .find_map(|i| match i {
            CItem::Clip(c) => Some(c),
            _ => None,
        })
        .unwrap();
    assert_eq!(clip.start, craft_timeline::FrameRate::FPS_25.tick_of(10));
}

/// A sound-only edit of 44.1 kHz media whose sound slots are clocked at 25 fps and which carries
/// no sample-rate tag, as editors other than FilmCraft write it.
fn picture_clocked_sound(media_rate: u32) -> Obj {
    let mut doc = crate::testdoc::sound_only(None);
    doc.sources[0].sample_rate = media_rate;
    doc.compositions[0].sample_rate = 25;
    let mut root = store::read(&written(&doc, false)).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let comp = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    comp.props.retain(|(p, _)| *p != pid::MOB_USER_COMMENTS);
    root
}

fn read_with_report(root: &Obj) -> (Document, Report) {
    let mut report = Report::default();
    let doc = read(&store::write(root, craft_cfb::Version::V4).unwrap(), &mut report).unwrap();
    (doc, report)
}

#[test]
fn sound_slots_at_the_picture_rate_take_the_sample_rate_of_their_media() {
    let (doc, report) = read_with_report(&picture_clocked_sound(44_100));
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(doc.compositions[0].sample_rate, 44_100);
}

/// A WAVE descriptor has no AudioSamplingRate: its summary, the media file's own header, says the
/// rate, even when its SampleRate is the picture rate.
#[test]
fn a_wave_summary_gives_the_media_sample_rate() {
    let mut root = picture_clocked_sound(44_100);
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let file = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.strong(pid::ESSENCE_DESCRIPTION).is_some()).unwrap();
    let d = strong_mut(file, pid::ESSENCE_DESCRIPTION);
    d.class = cls::WAVE_DESCRIPTOR;
    d.props.retain(|(p, _)| {
        ![pid::AUDIO_SAMPLING_RATE, pid::CHANNELS, pid::QUANTIZATION_BITS, pid::BLOCK_ALIGN, pid::AVERAGE_BPS, pid::LOCKED].contains(p)
    });
    d.set(pid::SAMPLE_RATE, Value::Data(store::rational(25, 1)));
    d.set(pid::FILE_LENGTH, Value::Data(2500i64.to_le_bytes().to_vec()));
    d.set(pid::WAVE_SUMMARY, Value::Data(craft_audio::essence_pcm::wav_header(0, 2, 96_000, 24)));
    let (doc, report) = read_with_report(&root);
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(doc.sources[0].sample_rate, 96_000);
    assert_eq!(doc.compositions[0].sample_rate, 96_000);
}

/// A WAVE summary that ends after its format chunk, with no data chunk, still gives the rate.
#[test]
fn a_wave_summary_without_sample_data_gives_the_media_sample_rate() {
    let mut root = picture_clocked_sound(44_100);
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let file = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.strong(pid::ESSENCE_DESCRIPTION).is_some()).unwrap();
    let d = strong_mut(file, pid::ESSENCE_DESCRIPTION);
    d.class = cls::WAVE_DESCRIPTOR;
    d.props.retain(|(p, _)| {
        ![pid::AUDIO_SAMPLING_RATE, pid::CHANNELS, pid::QUANTIZATION_BITS, pid::BLOCK_ALIGN, pid::AVERAGE_BPS, pid::LOCKED].contains(p)
    });
    d.set(pid::SAMPLE_RATE, Value::Data(store::rational(25, 1)));
    d.set(pid::FILE_LENGTH, Value::Data(2500i64.to_le_bytes().to_vec()));
    let mut summary = craft_audio::essence_pcm::wav_header(0, 2, 96_000, 24);
    let data = summary.windows(4).position(|w| w == b"data").unwrap();
    summary.truncate(data);
    d.set(pid::WAVE_SUMMARY, Value::Data(summary));
    let (doc, report) = read_with_report(&root);
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(doc.compositions[0].sample_rate, 96_000);
}

/// A SampleRate at a picture rate such as 30000/1001 is not taken for the media's sample rate.
#[test]
fn a_picture_rate_sample_rate_is_not_an_audio_rate() {
    let mut root = picture_clocked_sound(44_100);
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let file = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.strong(pid::ESSENCE_DESCRIPTION).is_some()).unwrap();
    let d = strong_mut(file, pid::ESSENCE_DESCRIPTION);
    d.props.retain(|(p, _)| *p != pid::AUDIO_SAMPLING_RATE);
    d.set(pid::SAMPLE_RATE, Value::Data(store::rational(30_000, 1001)));
    let (doc, report) = read_with_report(&root);
    assert_eq!(doc.compositions[0].sample_rate, 48_000);
    assert!(report.to_string().contains("48 kHz assumed"), "{report}");
}

/// A whole SampleRate stored unreduced, such as 88200/2, is that many samples a second.
#[test]
fn an_unreduced_whole_sample_rate_is_an_audio_rate() {
    let mut root = picture_clocked_sound(44_100);
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let file = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.strong(pid::ESSENCE_DESCRIPTION).is_some()).unwrap();
    let d = strong_mut(file, pid::ESSENCE_DESCRIPTION);
    d.props.retain(|(p, _)| *p != pid::AUDIO_SAMPLING_RATE);
    d.set(pid::SAMPLE_RATE, Value::Data(store::rational(88_200, 2)));
    let (doc, report) = read_with_report(&root);
    assert!(!report.has_warnings(), "{report}");
    assert_eq!(doc.sources[0].sample_rate, 44_100);
    assert_eq!(doc.compositions[0].sample_rate, 44_100);
}

/// An RF64 or BW64 WAVE summary gives the media's rate, as a RIFF one does.
#[test]
fn rf64_and_bw64_wave_summaries_give_the_media_sample_rate() {
    for container in [b"RF64", b"BW64"] {
        let mut root = picture_clocked_sound(44_100);
        let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
        let file = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.strong(pid::ESSENCE_DESCRIPTION).is_some()).unwrap();
        let d = strong_mut(file, pid::ESSENCE_DESCRIPTION);
        d.class = cls::WAVE_DESCRIPTOR;
        d.props.retain(|(p, _)| {
            ![pid::AUDIO_SAMPLING_RATE, pid::CHANNELS, pid::QUANTIZATION_BITS, pid::BLOCK_ALIGN, pid::AVERAGE_BPS, pid::LOCKED].contains(p)
        });
        d.set(pid::SAMPLE_RATE, Value::Data(store::rational(25, 1)));
        d.set(pid::FILE_LENGTH, Value::Data(2500i64.to_le_bytes().to_vec()));
        let mut summary = craft_audio::essence_pcm::wav_header(0, 2, 96_000, 24);
        summary[..4].copy_from_slice(container);
        d.set(pid::WAVE_SUMMARY, Value::Data(summary));
        let (doc, _) = read_with_report(&root);
        assert_eq!(doc.compositions[0].sample_rate, 96_000, "{}", String::from_utf8_lossy(container));
    }
}

/// Embedded essence that is a whole 96 kHz WAVE file, behind a descriptor that only gives the
/// picture rate, sets the edit's rate in the preview, which leaves the essence unread, as in a
/// full read.
#[test]
fn the_preview_takes_the_rate_of_embedded_wave_essence() {
    let pcm = crate::testdoc::pcm_ramp(9_600, 2, 3);
    let mut doc = crate::testdoc::sound_only(Some(pcm.clone()));
    doc.sources[0].sample_rate = 25;
    doc.compositions[0].sample_rate = 25;
    let mut root = store::read(&written(&doc, false)).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let comp = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    comp.props.retain(|(p, _)| *p != pid::MOB_USER_COMMENTS);
    let file = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.strong(pid::ESSENCE_DESCRIPTION).is_some()).unwrap();
    let d = strong_mut(file, pid::ESSENCE_DESCRIPTION);
    d.props.retain(|(p, _)| *p != pid::AUDIO_SAMPLING_RATE);
    d.set(pid::SAMPLE_RATE, Value::Data(store::rational(25, 1)));
    let mut wave = craft_audio::essence_pcm::wav_header(pcm.len() as u32, 2, 96_000, 16);
    wave.extend_from_slice(&pcm);
    let essence = objs_mut(content, pid::ESSENCE_DATA).first_mut().unwrap();
    essence.set(pid::ESSENCE_STREAM, Value::Stream(wave));
    let (full, _) = read_with_report(&root);
    assert_eq!(full.compositions[0].sample_rate, 96_000, "a full read takes the essence's rate");
    let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
    let preview = preview::Preview::open(std::io::Cursor::new(bytes), &Default::default(), &mut Report::default()).unwrap();
    assert_eq!(preview.document().compositions[0].sample_rate, 96_000);
}

/// A sound slot clocked at a whole rate stored unreduced, such as 88200/2, gives the edit that
/// rate, as the same value on a descriptor does.
#[test]
fn a_sound_slot_at_an_unreduced_whole_rate_sets_the_edit_rate() {
    let mut root = picture_clocked_sound(25);
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let comp = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    for slot in objs_mut(comp, pid::SLOTS) {
        slot.set(pid::EDIT_RATE, Value::Data(store::rational(88_200, 2)));
    }
    let (doc, _) = read_with_report(&root);
    assert_eq!(doc.compositions[0].sample_rate, 44_100);
}

/// With no rate anywhere the edit still reads at 48 kHz, and the report says it was assumed.
#[test]
fn an_assumed_sample_rate_is_reported() {
    let (doc, report) = read_with_report(&picture_clocked_sound(25));
    assert_eq!(doc.compositions[0].sample_rate, 48_000);
    assert!(report.to_string().contains("48 kHz assumed"), "{report}");
}

/// A nested sequence with no known sample rate is read at an assumed 48 kHz, but that guess doesn't
/// outvote the 44.1 kHz media its parent's own sound clips play.
#[test]
fn a_nested_sequence_with_an_assumed_rate_does_not_set_its_parents_rate() {
    let r = FrameRate::FPS_25;
    let mut media = source("item:1", "/m/a.wav", CKind::Sound, r, 16, None);
    media.sample_rate = 44_100;
    // "S" plays media whose only rate is the picture rate, so its own rate is assumed
    let mut unknown = source("item:2", "/m/b.wav", CKind::Sound, r, 16, None);
    unknown.sample_rate = 25;
    let mut inner = composition("S", r, vec![track(CKind::Sound, "A1", 1, vec![clip(r, 1, 0, 40, "b")])]);
    inner.sample_rate = 25;
    let mut nest = source("seq:2", "S", CKind::Sound, r, 16, None);
    (nest.path, nest.nested, nest.length) = (None, Some(0), r.tick_of(40));
    // "Outer" plays the 44.1 kHz media once and the nested sequence twice
    let items = vec![clip(r, 0, 0, 20, "a"), clip(r, 2, 0, 20, "S"), clip(r, 2, 20, 20, "S")];
    let mut outer = composition("Outer", r, vec![track(CKind::Sound, "A1", 1, items)]);
    outer.sample_rate = 25;
    let doc = Document { compositions: vec![outer], sources: vec![media, unknown, nest], nested: vec![inner] };
    let mut root = store::read(&written(&doc, false)).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    for comp in objs_mut(content, pid::MOBS).iter_mut().filter(|m| m.class == cls::COMPOSITION_MOB) {
        comp.props.retain(|(p, _)| *p != pid::MOB_USER_COMMENTS);
    }
    let (doc, report) = read_with_report(&root);
    assert_eq!(doc.nested.len(), 1, "{report}");
    assert!(report.to_string().contains("48 kHz assumed"), "the nested sequence's rate is assumed: {report}");
    assert_eq!(doc.compositions[0].sample_rate, 44_100, "{report}");
}

#[test]
fn flattened_selectors_and_nested_scopes_are_reported() {
    for (class, property, message) in
        [(cls::SELECTOR, pid::SELECTED, "selector was flattened"), (cls::NESTED_SCOPE, pid::NESTED_SLOTS, "nested scope was flattened")]
    {
        let mut root = store::read(&written(&document(), false)).unwrap();
        let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
        let comp = objs_mut(content, pid::MOBS).iter_mut().find(|mob| mob.class == cls::COMPOSITION_MOB).unwrap();
        let slot = objs_mut(comp, pid::SLOTS)
            .iter_mut()
            .find(|slot| {
                slot.strong(pid::SEGMENT).is_some_and(|s| s.class == cls::SEQUENCE && s.weak_key(pid::DATA_DEFINITION) == Some(&ddef::SOUND[..]))
            })
            .unwrap();
        let segment = strong_mut(slot, pid::SEGMENT);
        let child = segment.clone();
        let mut wrapper = Obj::new(class)
            .with(pid::DATA_DEFINITION, child.get(pid::DATA_DEFINITION).unwrap().clone())
            .with(pid::LENGTH, child.get(pid::LENGTH).unwrap().clone());
        let value = if class == cls::SELECTOR { Value::Strong(Box::new(child)) } else { Value::StrongVec(vec![child]) };
        wrapper.set(property, value);
        *segment = wrapper;
        let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
        let mut report = Report::default();
        read(&bytes, &mut report).unwrap();
        assert!(report.mentions(message), "{report}");
    }
}

/// Generate the edit from our own sound fixture. Use the public AAF operation IDs
/// independently of the writer, including the pan ID older Craft writers used for gain.
#[test]
fn mono_gain_and_pan_preserve_the_underlying_edit() {
    let tail = [0x8a, 0x38, 0x00, 0x50, 0x04, 0x0e, 0xf7, 0xd2];
    let gain_id = ids::guid(0x9d2ea894, 0x0968, 0x11d3, tail);
    let pan_id = ids::guid(0x9d2ea893, 0x0968, 0x11d3, tail);
    let pan_parameter = ids::guid(0xe4962322, 0x2267, 0x11d3, [0x8a, 0x4c, 0, 0x50, 4, 0x0e, 0xf7, 0xd2]);
    let op = |id: store::Auid| Value::Weak(path::OPERATION_DEFS.to_vec(), pid::IDENTIFICATION, id.to_vec());
    let doc = crate::testdoc::sound_only(None);
    let bytes = written(&doc, false);
    let expected = read_clean(&bytes);
    for inner_id in [gain_id, pan_id] {
        let mut root = store::read(&bytes).unwrap();
        let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
        let comp = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
        let slot = objs_mut(comp, pid::SLOTS).iter_mut().find(|s| s.string(pid::SLOT_NAME).as_deref() == Some("A1")).unwrap();
        let inner = &mut objs_mut(strong_mut(slot, pid::SEGMENT), pid::COMPONENTS)[0];
        assert_eq!(inner.weak_key(pid::OPERATION), Some(gain_id.as_slice()), "writer must emit MonoAudioGain");
        inner.set(pid::OPERATION, op(inner_id));
        let mut pan = inner.clone();
        pan.set(pid::OPERATION, op(pan_id));
        let balance = &mut objs_mut(&mut pan, pid::PARAMETERS)[0];
        balance.set(pid::PARAMETER_DEFINITION, Value::Data(pan_parameter.to_vec()));
        balance.set(pid::CONSTANT_VALUE, Value::Data(write::indirect(def::TYPE_RATIONAL, &store::rational(0, 1))));
        pan.set(pid::INPUT_SEGMENTS, Value::StrongVec(vec![inner.clone()]));
        *inner = pan;
        let mut report = Report::default();
        let result = read(&store::write(&root, craft_cfb::Version::V4).unwrap(), &mut report).unwrap();
        assert_eq!(result.compositions, expected.compositions);
        assert_eq!(result.sources, expected.sources);
        assert!(report.has_warnings(), "pan is bypassed and must be reported");
    }
}

/// Nest two writer-generated gain groups around the first clip, using the legacy
/// operation ID for its inner gain. Both groups have the same edit length.
#[test]
fn nested_mono_gain_preserves_the_inner_edit() {
    use crate::model::Gain;
    let ramp = |end| Gain::Varying { linear: true, points: vec![(craft_timeline::Tick::ZERO, 0.0), (FrameRate::FPS_25.tick_of(55), end)] };
    for (inner, outer, expected, warn) in [
        (Gain::Constant(0.5), Gain::Constant(0.25), Gain::Constant(0.125), false),
        (ramp(1.0), Gain::Constant(0.5), ramp(0.5), false),
        (Gain::Constant(0.5), ramp(1.0), ramp(0.5), false),
        (ramp(1.0), ramp(0.5), ramp(1.0), true),
    ] {
        let mut doc = crate::testdoc::sound_only(None);
        let [CItem::Clip(first), _, CItem::Clip(last)] = doc.compositions[0].tracks[0].items.as_mut_slice() else { panic!("expected two clips") };
        first.gain = Some(inner);
        last.gain = Some(outer);
        let mut root = store::read(&written(&doc, false)).unwrap();
        let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
        let comp = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
        let slot = objs_mut(comp, pid::SLOTS).iter_mut().find(|s| s.string(pid::SLOT_NAME).as_deref() == Some("A1")).unwrap();
        let components = objs_mut(strong_mut(slot, pid::SEGMENT), pid::COMPONENTS);
        let mut wrapper = components[2].clone();
        components[0].set(pid::OPERATION, Value::Weak(path::OPERATION_DEFS.to_vec(), pid::IDENTIFICATION, def::MONO_AUDIO_PAN.to_vec()));
        wrapper.set(pid::INPUT_SEGMENTS, Value::StrongVec(vec![components[0].clone()]));
        components[0] = wrapper;

        let mut report = Report::default();
        let got = read(&store::write(&root, craft_cfb::Version::V4).unwrap(), &mut report).unwrap();
        let CItem::Clip(first) = &got.compositions[0].tracks[0].items[0] else { panic!("expected the nested clip") };
        assert_eq!(first.gain.as_ref(), Some(&expected));
        assert_eq!(report.has_warnings(), warn, "{report}");
    }
}

#[test]
fn relative_media_locator_round_trips_escaped_characters() {
    let mut doc = document();
    doc.sources[0].path = Some("Audio Files/100%20 #1.wav".into());
    let bytes = written(&doc, false);
    let got = read_clean(&bytes);
    assert!(got.sources.iter().any(|s| s.path.as_deref() == Some("Audio Files/100%20 #1.wav")));
}

#[test]
fn compatibility_options_keep_relative_paths_and_parent_rate() {
    let mut doc = crate::testdoc::sound_only(None);
    doc.compositions[0].sample_rate = 44_100;
    doc.sources[0].path = Some("Audio Files/100%20 #1.wav".into());
    let mut report = Report::default();
    let references = ReferenceOptions { source_slot_rate: false, encode_relative_locator: false };
    let bytes = write_with_references(&doc, &WriteOptions { identity: IDENTITY, small_sectors: false }, &references, &mut report).unwrap();
    let root = store::read(&bytes).unwrap();
    let mut all = Vec::new();
    walk(&root, &mut all);
    assert!(
        all.iter().filter(|o| o.class == cls::NETWORK_LOCATOR).any(|o| o.string(pid::URL_STRING).as_deref() == Some("Audio Files/100%20 #1.wav"))
    );
    let starts: Vec<i64> = all.iter().filter(|o| o.class == cls::SOURCE_CLIP).filter_map(|o| o.i64(pid::START_TIME)).collect();
    assert!(starts.contains(&17_640), "parent rate start: {starts:?}");
    let opts = ReadOptions {
        source_slot_rate: false,
        infer_clip_name: false,
        decode_relative_locator: false,
        report_flattening: false,
        permissive_pcm: true,
    };
    let back = read_with_options(&bytes, &opts, &mut report).unwrap();
    assert!(back.sources.iter().any(|s| s.path.as_deref() == Some("Audio Files/100%20 #1.wav")));
    let clip = back.compositions[0].tracks[0].items.iter().find_map(|i| if let CItem::Clip(c) = i { Some(c) } else { None }).unwrap();
    assert_eq!(clip.start, FrameRate::FPS_25.tick_of(10));
}

/// The fixture is generated entirely in memory from the crate's own PCM ramp. Check
/// both normal and mini streams, including an edit spanning a sector boundary.
#[test]
fn preview_skips_essence_and_reads_only_the_selected_pcm_frames() {
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    use std::ops::Range;
    use std::sync::{Arc, Mutex};

    struct Observed {
        file: Cursor<Vec<u8>>,
        reads: Arc<Mutex<Vec<Range<usize>>>>,
    }
    impl Read for Observed {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let start = self.file.position() as usize;
            let size = self.file.read(buf)?;
            self.reads.lock().unwrap().push(start..start + size);
            Ok(size)
        }
    }
    impl Seek for Observed {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.file.seek(to)
        }
    }

    for (frames, start, count) in [(400, 9, 100), (4000, 1011, 2111)] {
        let pcm = crate::testdoc::pcm_ramp(frames, 2, 17);
        let mut doc = crate::testdoc::sound_only(Some(pcm.clone()));
        let bytes = written(&doc, false);
        // The fixture writer lays each stream out contiguously.
        let at = bytes.windows(pcm.len()).position(|w| w == pcm).unwrap();
        let reads = Arc::new(Mutex::new(Vec::new()));
        let mut expected = read_clean(&bytes);
        let [source] = expected.sources.as_mut_slice() else { panic!("expected one source") };
        assert_eq!(source.embedded.take().unwrap(), pcm);
        let input = Observed { file: Cursor::new(bytes), reads: Arc::clone(&reads) };
        let preview = preview::Preview::open(input, &ReadOptions::default(), &mut Report::default()).unwrap();
        assert_eq!(preview.document(), &expected);
        assert!(reads.lock().unwrap().drain(..).all(|r| r.end <= at || r.start >= at + pcm.len()));
        assert!(preview.is_embedded(0));
        assert_eq!(preview.pcm(0).unwrap().frames, frames as u64);
        let mut audio = Vec::new();
        assert!(preview.copy_pcm(0, u64::MAX, 1, &mut audio).is_err());
        assert!(preview.copy_pcm(0, frames as u64, 1, &mut audio).is_err());
        preview.copy_pcm(0, frames as u64, 0, &mut audio).unwrap();
        assert!(audio.is_empty() && reads.lock().unwrap().is_empty());
        preview.copy_pcm(0, start, count, &mut audio).unwrap();
        let first = start as usize * 4;
        let end = first + count as usize * 4;
        assert_eq!(audio, pcm[first..end]);
        let mut next = at + first;
        for range in reads.lock().unwrap().drain(..) {
            assert_eq!(range.start, next);
            assert!(range.len() <= 4096);
            next = range.end;
        }
        assert_eq!(next, at + end);

        // The external reader must refuse embedded sound without reading even a mini stream.
        // One frame at 120 fps fits even the 400-sample fixture.
        doc.compositions[0].rate = FrameRate::FPS_120;
        doc.compositions[0].tracks[0].items = vec![clip(FrameRate::FPS_120, 0, 0, 1, "take")];
        let bytes = written(&doc, false);
        let at = bytes.windows(pcm.len()).position(|w| w == pcm).unwrap();
        let input = Observed { file: Cursor::new(bytes), reads: Arc::clone(&reads) };
        let error = turnover::read_from(input, None).err().unwrap().to_string();
        assert!(error.contains("Embedded essence unsupported"), "{error}");
        assert!(reads.lock().unwrap().iter().all(|r| r.end <= at || r.start >= at + pcm.len()));
    }
}

fn auxiliary_clock(slots: &mut [Obj]) -> Obj {
    let clock = slots.iter_mut().find(|s| s.strong(pid::SEGMENT).is_some_and(|g| g.class == cls::TIMECODE)).unwrap();
    clock.set(pid::PHYSICAL_TRACK_NUMBER, Value::Data(1u32.to_le_bytes().to_vec()));
    let mut aux = clock.clone();
    aux.set(pid::SLOT_ID, Value::Data(99u32.to_le_bytes().to_vec()));
    aux.set(pid::PHYSICAL_TRACK_NUMBER, Value::Data(2u32.to_le_bytes().to_vec()));
    strong_mut(&mut aux, pid::SEGMENT).set(pid::TC_START, Value::Data(123i64.to_le_bytes().to_vec()));
    aux
}

#[test]
fn preview_uses_the_primary_clock_when_auxiliary_clocks_follow() {
    let doc = document();
    let mut root = store::read(&written(&doc, false)).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let mob = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    let slots = objs_mut(mob, pid::SLOTS);
    let aux = auxiliary_clock(slots);
    slots.push(aux);
    let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
    let p = preview::Preview::open(std::io::Cursor::new(bytes), &Default::default(), &mut Report::default()).unwrap();
    assert_eq!(p.document().compositions[0].start_tc, doc.compositions[0].start_tc);
}

#[test]
fn preview_retains_embedded_source_with_incomplete_descriptor() {
    let pcm = crate::testdoc::pcm_ramp(400, 2, 17);
    let mut root = store::read(&written(&crate::testdoc::sound_only(Some(pcm)), false)).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let mob =
        objs_mut(content, pid::MOBS).iter_mut().find(|m| m.strong(pid::ESSENCE_DESCRIPTION).is_some_and(|d| d.class == cls::PCM_DESCRIPTOR)).unwrap();
    strong_mut(mob, pid::ESSENCE_DESCRIPTION).props.retain(|(p, _)| !matches!(*p, pid::SAMPLE_RATE | pid::LOCATOR));
    let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
    let eager = read_clean(&bytes);
    let preview = preview::Preview::open(std::io::Cursor::new(bytes), &Default::default(), &mut Report::default()).unwrap();
    assert_eq!(preview.document().compositions, eager.compositions);
    assert!(preview.is_embedded(0));
    assert!(preview.pcm(0).is_none());
}

/// Independently specified AAF MobID fields and MXF ST 330 bytes, including
/// nonzero instance bytes. The two mono files belong to the same editorial master.
fn turnover_audio_id(channel: u8) -> ([u8; 32], [u8; 32]) {
    let label = [6, 10, 43, 52, 1, 1, 1, 5, 1, 1, 15, 32, 19, 0, 1, channel];
    let mut aaf = [0; 32];
    aaf[..16].copy_from_slice(&label);
    aaf[16..].copy_from_slice(&[4, 3, 2, 1, 6, 5, 8, 7, 9, 10, 11, 12, 13, 14, 15, 16]);
    let mut mxf = [0; 32];
    mxf[..16].copy_from_slice(&label);
    mxf[16..].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
    (aaf, mxf)
}

#[test]
fn legacy_material_label_is_normalized_only_for_the_legacy_creation_method() {
    let (mut aaf, mut canonical) = turnover_audio_id(1);
    aaf[24..].copy_from_slice(&[6, 14, 43, 52, 0x7f, 0x7f, 42, 128]);
    canonical[24..].copy_from_slice(&aaf[24..]);
    assert_eq!(read::package_umid(aaf), canonical);
    aaf[11] = 0;
    canonical[11] = 0;
    canonical[16..].rotate_left(8);
    assert_eq!(read::package_umid(aaf), canonical);
}

/// Whole stereo and the left channel both use file slot 1. Only the latter selects physical track 1.
#[test]
fn linked_stereo_is_distinct_from_a_channel_of_the_same_file() {
    let rate = FrameRate::FPS_25;
    for channels in [[None, Some(0), Some(1)], [Some(0), Some(1), None]] {
        let mut doc = Document::default();
        let mut tracks = Vec::new();
        for (i, channel) in channels.into_iter().enumerate() {
            let mut wav = source("dialogue", "dialogue.wav", CKind::Sound, rate, 16, None);
            wav.channel = channel;
            let mut t = track(CKind::Sound, "Audio", i as u32 + 1, vec![clip(rate, i, 1, 3, "take")]);
            if channel.is_some() {
                wav.channels = 1;
                t.channels = 1;
            }
            doc.sources.push(wav);
            tracks.push(t);
        }
        doc.compositions.push(composition("Cut", rate, tracks));
        let bytes = written(&doc, false);
        let cut = turnover::read(&bytes, None).unwrap();
        assert_eq!(cut.tracks.len(), 3);
        for (track, channel) in cut.tracks.iter().zip(channels) {
            let file = &cut.sources[track.cuts[0].source];
            assert_eq!(file.physical_track, channel.map(|ch| ch + 1));
            assert_eq!(file.reference.source_slot, channel.unwrap_or(0) + 1);
            assert_eq!(file.channels, Some(2));
        }
        assert_eq!(cut.sources.len(), 3);
    }
}

fn audio_turnover() -> Vec<u8> {
    audio_turnover_with(|i, name| vec![clip(FrameRate::FPS_24, i, 0, 1, name)], None)
}

/// Two mono OP-Atom references with the given track items. `file_samples` overrides the
/// descriptors' declared file length (at 48 kHz), which may then be shorter than the master.
fn audio_turnover_with(items: impl Fn(usize, &str) -> Vec<CItem>, file_samples: Option<i64>) -> Vec<u8> {
    let rate = FrameRate::FPS_24;
    let names = ["left.mxf", "right.mxf"];
    let mut doc = Document::default();
    let mut tracks = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let mut mono = source("dialogue", name, CKind::Sound, rate, 24, None);
        mono.channels = 1;
        mono.file_channels = 1;
        doc.sources.push(mono);
        tracks.push(track(CKind::Sound, name, i as u32 + 1, items(i, name)));
    }
    doc.compositions.push(composition("Turnover", rate, tracks));
    let mut root = store::read(&written(&doc, false)).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let mobs = objs_mut(content, pid::MOBS);
    let mut replacements = std::collections::HashMap::new();
    for mob in mobs.iter_mut().filter(|m| m.class == cls::SOURCE_MOB) {
        let name = mob.string(pid::MOB_NAME).unwrap();
        let i = names.iter().position(|n| *n == name).unwrap();
        let (aaf, _) = turnover_audio_id(i as u8 + 1);
        replacements.insert(mob.mob_id(pid::MOB_ID).unwrap(), aaf);
        mob.set(pid::MOB_ID, Value::Data(aaf.to_vec()));
        if let Some(samples) = file_samples {
            strong_mut(mob, pid::ESSENCE_DESCRIPTION).set(pid::FILE_LENGTH, Value::Data(samples.to_le_bytes().to_vec()));
        }
    }
    let master = mobs.iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    for slot in objs_mut(master, pid::SLOTS) {
        let segment = strong_mut(slot, pid::SEGMENT);
        let id = replacements[&segment.mob_id(pid::SOURCE_ID).unwrap()];
        segment.set(pid::SOURCE_ID, Value::Data(id.to_vec()));
    }
    store::write(&root, craft_cfb::Version::V4).unwrap()
}

#[test]
fn legacy_aaf_matches_op_atom_in_either_order_without_changing_the_file_id() {
    use craft_media::mxf::{self, OpAtomPcm, PackageIds, TrackKind, Umid};
    let mut root = turnover_root();
    let (original, mut disk) = turnover_audio_id(1);
    let mut mob = original;
    for id in [&mut mob, &mut disk] {
        id[..13].copy_from_slice(&[6, 10, 43, 52, 1, 1, 1, 1, 1, 1, 15, 0, 19]);
        id[24..].copy_from_slice(&[6, 14, 43, 52, 127, 127, 1, 2]);
    }
    for m in turnover_mobs(&mut root) {
        if m.mob_id(pid::MOB_ID) == Some(original) {
            m.set(pid::MOB_ID, Value::Data(mob.to_vec()));
        }
        if m.class == cls::MASTER_MOB {
            for slot in objs_mut(m, pid::SLOTS) {
                let clip = strong_mut(slot, pid::SEGMENT);
                if clip.mob_id(pid::SOURCE_ID) == Some(original) {
                    clip.set(pid::SOURCE_ID, Value::Data(mob.to_vec()));
                }
            }
        }
    }
    let plan = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    let saved = plan.sources[0].reference.file_package_umid;
    let mut canonical = disk;
    canonical[16..].rotate_left(8);
    assert_eq!(saved, canonical);
    let matches = |uid, query| {
        let ids = PackageIds { file: Umid(uid), ..PackageIds::from_seed("legacy", "audio") };
        let options = OpAtomPcm { sample_rate: 48000, bits: 24, channels: 1, edit_rate: None, ids, timecode: None };
        let bytes = mxf::write_opatom_pcm(&options, &[7; 2000]).unwrap();
        let file = mxf::open(&bytes[..]).unwrap();
        assert_eq!(file.tracks[0].file_package_uid, Some(uid));
        file.op_atom_track_by_package(&query, TrackKind::Sound).is_some()
    };
    assert!(matches(disk, saved));
    assert!(matches(saved, disk));
    assert!(matches(saved, saved));
    let mut ambiguous = disk;
    ambiguous[16..22].copy_from_slice(&disk[24..30]);
    let mut swapped = ambiguous;
    swapped[16..].rotate_left(8);
    assert!(!matches(ambiguous, swapped));
    for index in [11, 24] {
        let mut different = disk;
        different[index] ^= 1;
        let mut rotated = different;
        rotated[16..].rotate_left(8);
        assert!(!matches(different, rotated));
        assert!(matches(different, different));
    }
}

#[test]
fn renamed_opatom_audio_matches_by_file_package_and_preserves_the_aaf_slot() {
    use craft_media::mxf::{self, OpAtomPcm, OperationalPattern, PackageIds, TrackKind, Umid};

    let dir = tempfile::tempdir().unwrap();
    let aaf = audio_turnover();
    let read = read_with_file_references(&aaf, &ReadOptions::default(), &mut Report::default()).unwrap();
    assert_eq!(read.document, read_clean(&aaf));
    assert_eq!(read.file_references.len(), 2);
    let left = dir.path().join("left.mxf");
    let right = dir.path().join("right.mxf");
    let moved = dir.path().join("stage-rename.mxf");
    let ids = PackageIds::from_seed("turnover", "dialogue");
    for (i, path) in [&left, &right].into_iter().enumerate() {
        let (_, uid) = turnover_audio_id(i as u8 + 1);
        let opts = OpAtomPcm {
            sample_rate: 48_000,
            bits: 24,
            channels: 1,
            edit_rate: None,
            ids: PackageIds { file: Umid(uid), ..ids.clone() },
            timecode: None,
        };
        std::fs::write(path, mxf::write_opatom_pcm(&opts, &vec![i as i32; 2_000]).unwrap()).unwrap();
    }
    let matches = |path: &std::path::Path, reference: FileReference| {
        let bytes = std::fs::read(path).unwrap();
        let file = mxf::open(&bytes[..]).unwrap();
        assert_eq!(file.operational_pattern, OperationalPattern::Atom);
        assert_eq!(file.material_package_uid, Some(ids.material.0));
        assert_eq!(reference.source_slot, 1);
        assert_ne!(file.tracks[0].track_id, reference.source_slot);
        assert!(file.op_atom_track_by_package(&ids.material.0, TrackKind::Sound).is_none());
        assert!(file.op_atom_track_by_package(&reference.file_package_umid, TrackKind::Picture).is_none());
        file.op_atom_track_by_package(&reference.file_package_umid, TrackKind::Sound).is_some()
    };
    let lookup = |suffix: &str| {
        let i = read.document.sources.iter().position(|s| s.path.as_deref().is_some_and(|p| p.ends_with(suffix))).unwrap();
        read.file_references[&i]
    };
    let first = lookup("left.mxf");
    let second = lookup("right.mxf");
    assert!(matches(&left, first) && matches(&right, second));
    std::fs::rename(&left, &moved).unwrap();
    std::fs::copy(&right, &left).unwrap();
    assert!(matches(&moved, first));
    assert!(!matches(&left, first));
    assert!(matches(&left, second));
}

/// FilmCraft writes linked audio with composition-rate source slots and literal relative locators.
#[test]
fn seekable_turnover_keeps_linked_wav_edits_from_a_picture_cut() {
    use turnover::Ratio;
    let rate = FrameRate::FPS_24;
    let mut doc = Document::default();
    doc.sources.push(source("picture", "video.mov", CKind::Picture, rate, 0, None));
    doc.sources.push(source("dialogue", "dialogue take.wav", CKind::Sound, rate, 24, None));
    let video = track(CKind::Picture, "V1", 1, vec![clip(rate, 0, 0, 24, "picture")]);
    let audio = track(CKind::Sound, "A1", 1, vec![CItem::Filler(rate.tick_of(6)), clip(rate, 1, 12, 18, "take")]);
    doc.compositions.push(composition("Cut", rate, vec![video, audio]));
    let refs = ReferenceOptions { source_slot_rate: false, encode_relative_locator: false };
    for small_sectors in [false, true] {
        let opts = WriteOptions { identity: IDENTITY, small_sectors };
        let bytes = write_with_references(&doc, &opts, &refs, &mut Report::default()).unwrap();
        let expected = turnover::read(&bytes, None).unwrap();
        let actual = turnover::read_from(std::io::Cursor::new(bytes), None).unwrap();
        assert_eq!(actual.timecode, expected.timecode);
        assert_eq!(actual.warnings, expected.warnings);
        let [track] = actual.tracks.as_slice() else { panic!("expected one audio track") };
        let [cut] = track.cuts.as_slice() else { panic!("expected one cut") };
        assert_eq!((cut.start, cut.end, cut.offset), (Ratio(1, 4), Ratio(1, 1), Ratio(1, 2)));
        let src = &actual.sources[cut.source];
        assert_eq!(src.reference, expected.sources[expected.tracks[0].cuts[0].source].reference);
        assert_eq!(src.locator.as_deref(), Some("dialogue take.wav"));
        assert_eq!(src.sample_rate, 48_000);
    }
}

#[test]
fn turnover_reader_retains_file_slots_and_accounts_for_aggregate_metadata() {
    let bytes = audio_turnover();
    let result = turnover::read(&bytes, None).unwrap();
    let references = read_with_file_references(&bytes, &ReadOptions::default(), &mut Report::default()).unwrap();
    assert_eq!(result.sources.len(), 2);
    for (i, src) in result.sources.iter().enumerate() {
        assert_eq!(src.reference, references.file_references[&i]);
        assert_eq!(src.reference.file_package_umid, turnover_audio_id(i as u8 + 1).1);
    }
    assert!(store::read_limited(&bytes, craft_cfb::Limits::default(), 1).is_err());
}

#[test]
fn turnover_marks_only_descriptors_in_the_mxf_container() {
    let mut root = store::read(&audio_turnover()).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let left = objs_mut(content, pid::MOBS)
        .iter_mut()
        .find(|m| m.class == cls::SOURCE_MOB && m.get(pid::ESSENCE_DESCRIPTION).is_some() && m.string(pid::MOB_NAME).as_deref() == Some("left.mxf"))
        .unwrap();
    strong_mut(left, pid::ESSENCE_DESCRIPTION)
        .set(pid::CONTAINER_FORMAT, Value::Weak(path::CONTAINER_DEFS.to_vec(), pid::IDENTIFICATION, def::CONTAINER_MXF.to_vec()));
    let result = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    let marked: Vec<_> = result.sources.iter().map(|s| (s.name.as_str(), s.mxf_container)).collect();
    assert!(marked.contains(&("left.mxf", true)), "{marked:?}");
    assert!(marked.contains(&("right.mxf", false)), "an external-container descriptor stays unmarked: {marked:?}");
}

#[test]
fn a_turnover_clip_with_no_source_reads_as_silence() {
    let bytes = audio_turnover();
    let mut root = store::read(&bytes).unwrap();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    let comp = objs_mut(content, pid::MOBS).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    let clip = objs_mut(comp, pid::SLOTS)
        .iter_mut()
        .filter_map(|s| s.get(pid::SEGMENT).is_some().then(|| strong_mut(s, pid::SEGMENT)))
        .filter(|seg| seg.class == cls::SEQUENCE)
        .find_map(|seg| objs_mut(seg, pid::COMPONENTS).iter_mut().find(|c| c.class == cls::SOURCE_CLIP))
        .unwrap();
    clip.set(pid::SOURCE_ID, Value::Data(vec![0; 32]));
    let before = turnover::read(&bytes, None).unwrap();
    let after = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    let cuts = |t: &turnover::Turnover| t.tracks.iter().map(|t| t.cuts.len()).sum::<usize>();
    assert_eq!(cuts(&after), cuts(&before) - 1, "the sourceless clip is not a cut");
    assert!(before.tracks.iter().zip(&after.tracks).all(|(b, a)| b.duration == a.duration), "track lengths are kept");
    assert!(after.warnings.iter().any(|w| w.contains("as silence")), "{:?}", after.warnings);
}

#[test]
fn a_turnover_composition_is_selected_by_its_urn_in_any_case() {
    let bytes = audio_turnover();
    let listed = turnover::read(&bytes, Some("urn:smpte:umid:none")).err().unwrap().to_string();
    let start = listed.find("urn:smpte:umid:").unwrap();
    let urn = &listed[start..start + listed[start..].find('"').unwrap()];
    assert!(turnover::read(&bytes, Some(&urn.to_uppercase())).is_ok());
    assert_eq!(turnover::read_from(std::io::Cursor::new(bytes.clone()), Some("urn:smpte:umid:none")).err().unwrap().to_string(), listed);
    assert!(turnover::read_from(std::io::Cursor::new(bytes), Some(&urn.to_uppercase())).is_ok());
}

/// Embedded audio stays embedded when a file derives its own classes from SourceClip and EssenceData.
#[test]
fn embedded_essence_of_an_extension_class_is_found() {
    // Four seconds of audio, so the first clip lies inside it; the turnover reader takes that clip with its gain removed.
    let mut doc = crate::testdoc::sound_only(Some(crate::testdoc::pcm_ramp(192_000, 2, 17)));
    let items = &mut doc.compositions[0].tracks[0].items;
    items.truncate(1);
    if let Some(CItem::Clip(c)) = items.first_mut() {
        c.gain = None;
    }
    let bytes = written(&doc, false);
    let mut root = store::read(&bytes).unwrap();
    let (clip, essence) = ([0xC1; 16], [0xE1; 16]);
    let definition = |id: store::Auid, parent: store::Auid| {
        Obj::new(ids::ul([0x06, 0x0E, 0x2B, 0x34, 0x02, 0x06, 0x01, 0x01, 0x0D, 0x01, 0x01, 0x01, 0x02, 0x01, 0x00, 0x00]))
            .data_prop(pid::META_IDENTIFICATION, id.to_vec())
            .with(
                pid::CLASS_PARENT,
                Value::Weak(vec![pid::ROOT_META_DICTIONARY, pid::META_CLASS_DEFINITIONS], pid::META_IDENTIFICATION, parent.to_vec()),
            )
    };
    let meta = strong_mut(&mut root, pid::ROOT_META_DICTIONARY);
    objs_mut(meta, pid::META_CLASS_DEFINITIONS).extend([definition(clip, cls::SOURCE_CLIP), definition(essence, cls::ESSENCE_DATA)]);
    let (mut clips, mut essences) = (0, 0);
    let mut stack: Vec<&mut Obj> = vec![&mut root];
    while let Some(o) = stack.pop() {
        if o.class == cls::SOURCE_CLIP {
            o.class = clip;
            clips += 1;
        } else if o.class == cls::ESSENCE_DATA {
            o.class = essence;
            essences += 1;
        }
        for (_, v) in o.props.iter_mut() {
            match v {
                Value::Strong(c) => stack.push(c),
                Value::StrongVec(v) | Value::StrongSet(v, _) => stack.extend(v.iter_mut()),
                _ => {}
            }
        }
    }
    assert!(clips > 0 && essences > 0);
    let extended = store::write(&root, craft_cfb::Version::V4).unwrap();
    let preview = preview::Preview::open(std::io::Cursor::new(extended.clone()), &Default::default(), &mut Report::default()).unwrap();
    assert_eq!(preview.document().compositions, read_clean(&bytes).compositions);
    assert!(preview.is_embedded(0));
    assert!(preview.pcm(0).is_some());
    let error = turnover::read(&extended, None).err().unwrap().to_string();
    assert!(error.contains("Embedded essence unsupported"), "{error}");
}

/// An object of a class unrelated to EssenceData that holds a stream under the essence stream's
/// property id is not essence, whether or not it also names a file: the file still opens, and no
/// source is taken for embedded.
#[test]
fn a_stream_on_an_unrelated_class_is_not_essence() {
    for keep_mob_id in [false, true] {
        let preview =
            preview::Preview::open(std::io::Cursor::new(essence_as_unrelated_class(keep_mob_id)), &Default::default(), &mut Report::default());
        let preview = preview.unwrap_or_else(|e| panic!("keep_mob_id {keep_mob_id}: {e:?}"));
        assert!(!preview.is_embedded(0), "keep_mob_id {keep_mob_id}: an unrelated class was taken for essence");
    }
}

fn essence_as_unrelated_class(keep_mob_id: bool) -> Vec<u8> {
    let bytes = written(&crate::testdoc::sound_only(Some(crate::testdoc::pcm_ramp(4_800, 2, 5))), false);
    let mut root = store::read(&bytes).unwrap();
    let mut found = 0;
    let mut stack: Vec<&mut Obj> = vec![&mut root];
    while let Some(o) = stack.pop() {
        if o.class == cls::ESSENCE_DATA {
            o.class = [0xD1; 16];
            if !keep_mob_id {
                o.props.retain(|(p, _)| *p != pid::ESSENCE_MOB_ID);
            }
            found += 1;
        }
        for (_, v) in o.props.iter_mut() {
            match v {
                Value::Strong(c) => stack.push(c),
                Value::StrongVec(v) | Value::StrongSet(v, _) => stack.extend(v.iter_mut()),
                _ => {}
            }
        }
    }
    assert!(found > 0);
    store::write(&root, craft_cfb::Version::V4).unwrap()
}

#[test]
fn a_turnover_with_embedded_audio_is_refused_as_embedded_however_large() {
    // Above the turnover profile's 32 MiB stream limit, so reading the essence would fail first.
    let pcm = crate::testdoc::pcm_ramp((33 << 20) / 4, 2, 3);
    let mut doc = crate::testdoc::sound_only(Some(pcm));
    let items = &mut doc.compositions[0].tracks[0].items;
    items.truncate(1);
    if let Some(CItem::Clip(c)) = items.first_mut() {
        c.gain = None;
    }
    let bytes = written(&doc, false);
    let error = turnover::read(&bytes, None).err().unwrap().to_string();
    assert_eq!(turnover::read_from(std::io::Cursor::new(bytes), None).err().unwrap().to_string(), error);
    assert!(error.contains("Embedded essence unsupported"), "{error}");
}

/// The audio turnover's object tree, to change before writing it back.
fn turnover_root() -> Obj {
    store::read(&audio_turnover()).unwrap()
}

fn turnover_mobs(root: &mut Obj) -> &mut Vec<Obj> {
    objs_mut(strong_mut(strong_mut(root, pid::ROOT_HEADER), pid::CONTENT), pid::MOBS)
}

/// The first composition track's sequence of components.
fn turnover_track(root: &mut Obj) -> &mut Obj {
    let comp = turnover_mobs(root).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    objs_mut(comp, pid::SLOTS)
        .iter_mut()
        .filter_map(|s| s.get(pid::SEGMENT).is_some().then(|| strong_mut(s, pid::SEGMENT)))
        .find(|seg| seg.class == cls::SEQUENCE && seg.objs(pid::COMPONENTS).iter().any(|c| c.class == cls::SOURCE_CLIP))
        .unwrap()
}

fn turnover_error(root: &Obj) -> String {
    turnover::read(&store::write(root, craft_cfb::Version::V4).unwrap(), None).err().map(|e| e.to_string()).unwrap_or_default()
}

#[test]
fn damaged_turnovers_never_panic() {
    let bytes = audio_turnover();
    for cut in (0..bytes.len()).step_by(97) {
        let _ = turnover::read(&bytes[..cut], None);
    }
    let mut seed = 0x5A5A_4321_8765_CBA9u64;
    for _ in 0..400 {
        let mut g = bytes.clone();
        for _ in 0..8 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let at = (seed as usize) % g.len();
            g[at] = (seed >> 40) as u8;
        }
        let _ = turnover::read(&g, None);
        let _ = turnover::read_with(&g, None, turnover::Options::with_mix());
        let _ = turnover::read_with(&g, None, turnover::Options::with_track_mix().keep_overruns());
        let _ = turnover::linked_files(std::io::Cursor::new(g.clone()));
        let _ = preview::Preview::open_with_track_mix(std::io::Cursor::new(g), &ReadOptions::default(), &mut Report::default());
    }
    // A gain as long as a length can be, in a slot with the slowest rate there is.
    let mut root = turnover_root();
    let clip = sound_component(cls::SOURCE_CLIP, i64::MAX);
    *turnover_track(&mut root) = audio_group(def::MONO_AUDIO_GAIN, i64::MAX, vec![clip]);
    let comp = turnover_mobs(&mut root).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    // (the timecode keeps its rate, or the file would be refused before its gain is read)
    let slot = objs_mut(comp, pid::SLOTS).iter_mut().find(|s| s.strong(pid::SEGMENT).is_some_and(|x| x.class == cls::OPERATION_GROUP)).unwrap();
    slot.set(pid::EDIT_RATE, Value::Data(store::rational(1, i64::from(i32::MAX))));
    let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
    let error = turnover::read_with(&bytes, None, turnover::Options::with_mix()).err().unwrap().to_string();
    assert!(!error.contains("timecode"), "{error}");
}

/// A gain line of another shape, or with a point that can't be read, is close to the stored one and
/// says so.
#[test]
fn a_gain_line_that_is_not_followed_exactly_is_named() {
    let point =
        |time: i64, value: Vec<u8>| Obj::new(cls::CONTROL_POINT).data_prop(pid::CP_TIME, store::rational(time, 2)).data_prop(pid::CP_VALUE, value);
    let level = |quarters: i64| write::indirect(def::TYPE_RATIONAL, &store::rational(quarters, 4));
    let mut other = def::INTERP_LINEAR;
    other[0] ^= 0xFF;
    for (shape, middle, rough) in [
        (def::INTERP_LINEAR, level(1), false),
        (def::INTERP_CONSTANT, level(1), false),
        (other, level(1), true),
        (def::INTERP_LINEAR, vec![0; 3], true),
    ] {
        let mut root = turnover_root();
        let cut = &mut objs_mut(turnover_track(&mut root), pid::COMPONENTS)[0];
        let line = Obj::new(cls::VARYING_VALUE)
            .data_prop(pid::PARAMETER_DEFINITION, def::PARAM_AMPLITUDE.to_vec())
            .with(pid::INTERPOLATION, Value::Weak(path::INTERPOLATION_DEFS.to_vec(), pid::IDENTIFICATION, shape.to_vec()))
            .with(pid::POINT_LIST, Value::StrongVec(vec![point(0, level(4)), point(1, middle), point(2, level(4))]));
        let group = audio_group(def::MONO_AUDIO_GAIN, cut.i64(pid::LENGTH).unwrap(), vec![cut.clone()]);
        *cut = group.with(pid::PARAMETERS, Value::StrongVec(vec![line]));
        let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
        let t = turnover::read_with(&bytes, None, turnover::Options::with_mix()).unwrap();
        let Some(Gain::Varying { points, .. }) = &t.tracks[0].cuts[0].mix.gain else { panic!("a line") };
        assert_eq!(points.len(), if rough && shape == def::INTERP_LINEAR { 2 } else { 3 });
        let named = t.warnings.iter().any(|w| w.contains("read a gain line as straight between the points that could be read"));
        assert_eq!(named, rough, "{:?}", t.warnings);
        assert!(!turnover::read(&bytes, None).unwrap().warnings.iter().any(|w| w.contains("straight between")));
    }
}

#[test]
fn a_master_clip_that_points_back_to_itself_is_refused() {
    let mut root = turnover_root();
    let master = turnover_mobs(&mut root).iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    let own = master.mob_id(pid::MOB_ID).unwrap();
    let slot = &mut objs_mut(master, pid::SLOTS)[0];
    let slot_id = slot.u32(pid::SLOT_ID).unwrap();
    let segment = strong_mut(slot, pid::SEGMENT);
    let clip = if segment.class == cls::SEQUENCE { &mut objs_mut(segment, pid::COMPONENTS)[0] } else { segment };
    clip.set(pid::SOURCE_ID, Value::Data(own.to_vec())).set(pid::SOURCE_MOB_SLOT_ID, Value::Data(slot_id.to_le_bytes().to_vec()));
    let error = turnover_error(&root);
    assert!(error.contains("Cyclic"), "{error}");
}

#[test]
fn audio_components_past_the_turnover_limit_are_refused() {
    let mut root = turnover_root();
    let track = turnover_track(&mut root);
    let components = objs_mut(track, pid::COMPONENTS);
    let filler = Obj::new(cls::FILLER)
        .with(pid::DATA_DEFINITION, components[0].get(pid::DATA_DEFINITION).unwrap().clone())
        .data_prop(pid::LENGTH, 1i64.to_le_bytes().to_vec());
    components.resize(100_001, filler);
    let error = turnover_error(&root);
    assert!(error.contains("Too many audio components"), "{error}");
}

#[test]
fn a_source_id_longer_than_a_mob_id_is_missing() {
    let mut root = turnover_root();
    let clip = objs_mut(turnover_track(&mut root), pid::COMPONENTS).iter_mut().find(|c| c.class == cls::SOURCE_CLIP).unwrap();
    let mut id = clip.mob_id(pid::SOURCE_ID).unwrap().to_vec();
    id.push(0);
    clip.set(pid::SOURCE_ID, Value::Data(id));
    let error = turnover_error(&root);
    assert!(error.contains("Missing source mob ID"), "{error}");
}

#[test]
fn the_turnover_profile_has_tighter_storage_limits_than_the_general_reader() {
    // `objects` extra objects, each with `props` unknown properties of 60,000 bytes (the most one
    // property holds), so each object's property stream is `props` × 60,000 bytes.
    let padded = |objects: usize, props: u16| {
        let mut root = turnover_root();
        let mut pad = Obj::new(cls::FILLER);
        for p in 0..props {
            pad.set(0xF000 + p, Value::Data(vec![0x5a; 60_000]));
        }
        let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
        content.set(0xF000, Value::StrongVec(vec![pad; objects]));
        store::write(&root, craft_cfb::Version::V4).unwrap()
    };
    let refused = |bytes: Vec<u8>| {
        assert!(store::read(&bytes).is_ok(), "the general reader accepts it");
        let error = turnover::read(&bytes, None).err().unwrap().to_string();
        assert_eq!(turnover::read_from(std::io::Cursor::new(bytes), None).err().unwrap().to_string(), error);
        error
    };
    // One 36 MB property stream: over the profile's 32 MiB stream limit.
    let error = refused(padded(1, 600));
    assert!(error.contains("limit"), "{error}");
    // Five 27 MB streams: each under that limit, together over the profile's 128 MiB budget.
    // (the remaining budget caps the fifth read, so the stream reader reports it)
    let error = refused(padded(5, 450));
    assert!(error.contains("limit"), "{error}");
    // Over 400,000 directory entries: each object is a storage and a property stream.
    let mut root = turnover_root();
    let content = strong_mut(strong_mut(&mut root, pid::ROOT_HEADER), pid::CONTENT);
    content.set(0xF000, Value::StrongVec(vec![Obj::new(cls::FILLER); 200_001]));
    let error = refused(store::write(&root, craft_cfb::Version::V4).unwrap());
    assert!(error.contains("limit"), "{error}");
}

#[test]
fn turnover_tracks_keep_trailing_filler_and_all_filler_length() {
    let rate = FrameRate::FPS_24;
    let bytes = audio_turnover_with(
        |i, name| if i == 0 { vec![clip(rate, i, 0, 24, name), CItem::Filler(rate.tick_of(24))] } else { vec![CItem::Filler(rate.tick_of(48))] },
        None,
    );
    let result = turnover::read(&bytes, None).unwrap();
    assert_eq!(result.tracks.len(), 2);
    assert_eq!(result.tracks[0].cuts.len(), 1);
    assert_eq!(result.tracks[0].cuts[0].end, turnover::Ratio(1, 1), "the cut ends after one second");
    assert_eq!(result.tracks[0].duration, turnover::Ratio(2, 1), "one second of cut and one of trailing filler");
    assert!(result.tracks[1].cuts.is_empty());
    assert_eq!(result.tracks[1].duration, turnover::Ratio(2, 1), "an all-filler track keeps its length");
}

#[test]
fn a_turnover_cut_past_its_files_declared_length_is_refused() {
    let rate = FrameRate::FPS_24;
    // Each file declares one second (48,000 samples); the master slot is longer.
    let inside = audio_turnover_with(|i, name| vec![clip(rate, i, 0, 24, name)], Some(48_000));
    assert!(turnover::read(&inside, None).is_ok(), "a cut ending exactly at the file's end is inside");
    let outside = audio_turnover_with(|i, name| vec![clip(rate, i, 48, 24, name)], Some(48_000));
    let error = turnover::read(&outside, None).err().expect("a cut two seconds into a one-second file");
    assert!(error.to_string().contains("exceeds file length"), "{error}");
}

/// A host that asks for them gets such cuts, and can tell them from the others.
#[test]
fn a_turnover_cut_past_its_files_declared_length_can_be_kept() {
    let rate = FrameRate::FPS_24;
    let bytes = audio_turnover_with(|i, name| vec![clip(rate, i, 0, 24, name), clip(rate, i, 1, 24, name)], Some(48_000));
    let kept = turnover::read_with(&bytes, None, turnover::Options::default().keep_overruns()).unwrap();
    for track in &kept.tracks {
        let holds: Vec<_> = track.cuts.iter().map(|c| kept.sources[c.source].holds(c)).collect();
        assert_eq!(holds, [true, false]);
    }
}

/// The files of a document's media items are listed with the item each belongs to, also when other
/// audio is embedded, which the turnover reader refuses.
#[test]
fn linked_files_are_listed_beside_embedded_audio() {
    let bytes = audio_turnover();
    let want: Vec<_> = turnover::read(&bytes, None).unwrap().sources.iter().map(|s| s.reference).collect();
    let mut root = store::read(&bytes).unwrap();
    let master = turnover_mobs(&mut root).iter().find(|m| m.class == cls::MASTER_MOB).and_then(|m| m.mob_id(pid::MOB_ID)).unwrap();
    let of = |bytes: Vec<u8>| -> Vec<_> {
        let files = turnover::linked_files(std::io::Cursor::new(bytes)).unwrap();
        files.into_iter().filter(|f| f.item == master).map(|f| f.file.reference).collect()
    };
    let mut listed = of(bytes);
    listed.sort_by_key(|r| want.iter().position(|w| w == r));
    assert_eq!(listed, want);

    let rate = FrameRate::FPS_24;
    let mut inside = source("inside", "inside.wav", CKind::Sound, rate, 24, None);
    (inside.path, inside.embedded) = (None, Some(vec![0; 4 * 48_000]));
    let outside = source("outside", "outside.wav", CKind::Sound, rate, 24, None);
    let items = |i: usize| vec![clip(rate, i, 0, 1, "cut")];
    let tracks = vec![track(CKind::Sound, "In", 1, items(0)), track(CKind::Sound, "Out", 2, items(1))];
    let doc = Document { compositions: vec![composition("Both", rate, tracks)], sources: vec![inside, outside], ..Default::default() };
    let bytes = written(&doc, false);
    assert!(turnover::read(&bytes, None).is_err());
    let files = turnover::linked_files(std::io::Cursor::new(bytes)).unwrap();
    assert!(files.iter().any(|f| f.file.locator.as_deref().is_some_and(|l| l.ends_with("outside.wav"))));
}

fn sound_component(class: store::Auid, length: i64) -> Obj {
    Obj::new(class)
        .with(pid::DATA_DEFINITION, Value::Weak(path::DATA_DEFS.to_vec(), pid::IDENTIFICATION, ddef::SOUND.to_vec()))
        .data_prop(pid::LENGTH, length.to_le_bytes().to_vec())
}
fn audio_group(op: store::Auid, length: i64, inputs: Vec<Obj>) -> Obj {
    sound_component(cls::OPERATION_GROUP, length)
        .with(pid::OPERATION, Value::Weak(path::OPERATION_DEFS.to_vec(), pid::IDENTIFICATION, op.to_vec()))
        .with(pid::INPUT_SEGMENTS, Value::StrongVec(inputs))
}

#[test]
fn turnover_cuts_at_asymmetric_dissolve_and_keeps_selected_silence() {
    use turnover::Ratio;
    let mut root = store::read(&audio_turnover_with(|i, name| vec![clip(FrameRate::FPS_24, i, 0, 12, name)], None)).unwrap();
    let track = turnover_track(&mut root);
    let src = track.objs(pid::COMPONENTS)[0].clone();
    let n = src.i64(pid::LENGTH).unwrap();
    let transition = sound_component(cls::TRANSITION, n / 2)
        .data_prop(pid::CUT_POINT, (n / 6).to_le_bytes().to_vec())
        .with(pid::OPERATION_GROUP, Value::Strong(Box::new(audio_group(def::MONO_AUDIO_DISSOLVE, n / 2, vec![]))));
    let mute = sound_component(cls::SELECTOR, n).with(pid::SELECTED, Value::Strong(Box::new(sound_component(cls::FILLER, n))));
    let seq = sound_component(cls::SEQUENCE, 5 * n / 2)
        .with(pid::COMPONENTS, Value::StrongVec(vec![audio_group(def::MONO_AUDIO_GAIN, n, vec![src.clone()]), transition, src, mute]));
    *track = audio_group(def::MONO_AUDIO_PAN, 5 * n / 2, vec![seq]);
    let result = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    let t = &result.tracks[0];
    assert_eq!(t.cuts.len(), 2);
    assert_eq!(t.cuts[0].end, Ratio(1, 3));
    assert_eq!(t.cuts[1].start, t.cuts[0].end);
    assert_eq!(t.cuts[1].offset, Ratio(1, 12));
    assert_eq!(t.cuts[1].end, Ratio(3, 4));
    assert_eq!(t.duration, Ratio(5, 4));
    for warning in ["bypassed", "hard cuts", "selected silence"] {
        assert!(result.warnings.iter().any(|s| s.contains(warning)));
    }
}

/// Asked for the mix, a turnover gives each cut the gain and dissolves an editor gave it, and the
/// composition's markers. The edits are the same ones either way.
#[test]
fn a_turnover_returns_gain_dissolves_and_markers_when_asked() {
    use turnover::{Options, Ratio};
    let rate = FrameRate::FPS_24;
    let mut doc = Document::default();
    doc.sources.push(source("dialogue", "take.wav", CKind::Sound, rate, 24, None));
    let with_gain = |item: CItem, gain: Gain| match item {
        CItem::Clip(c) => CItem::Clip(CClip { gain: Some(gain), ..c }),
        other => other,
    };
    let fade =
        |len: i64, cut: i64, effect: &str| CItem::Transition(CTransition { len: rate.tick_of(len), cut: rate.tick_of(cut), effect: effect.into() });
    let line = Gain::Varying { linear: true, points: vec![(Tick::ZERO, 0.0), (rate.tick_of(12), 1.0)] };
    let items = vec![
        with_gain(clip(rate, 0, 0, 12, "a"), Gain::Constant(0.5)),
        fade(6, 2, "linear"),
        with_gain(clip(rate, 0, 0, 12, "b"), line),
        fade(4, 2, "constant_power"),
        clip(rate, 0, 0, 12, "c"),
    ];
    let mut comp = composition("Cut", rate, vec![track(CKind::Sound, "A1", 1, items)]);
    let marker = CMarker { start: rate.tick_of(6), duration: rate.tick_of(12), name: "Fix".into(), comment: "too loud".into(), color: None };
    comp.markers = vec![marker.clone()];
    doc.compositions.push(comp);
    let bytes = written(&doc, false);

    let dry = turnover::read(&bytes, None).unwrap();
    let mixed = turnover::read_with(&bytes, None, Options::with_mix()).unwrap();
    let edits = |t: &turnover::Turnover| t.tracks[0].cuts.iter().map(|c| (c.start, c.end, c.offset)).collect::<Vec<_>>();
    assert_eq!(edits(&dry), edits(&mixed));
    assert!(dry.markers.is_empty() && dry.tracks[0].cuts.iter().all(|c| c.mix == Default::default()));
    for lost in ["bypassed", "hard cuts"] {
        assert!(dry.warnings.iter().any(|w| w.contains(lost)), "{:?}", dry.warnings);
        assert!(!mixed.warnings.iter().any(|w| w.contains(lost)), "{:?}", mixed.warnings);
    }

    assert_eq!(mixed.markers, [marker]);
    let [a, b, c] = mixed.tracks[0].cuts.as_slice() else { panic!("expected three cuts") };
    assert_eq!(a.mix.gain, Some(Gain::Constant(0.5)));
    assert_eq!((&a.mix.fade_in, &c.mix.fade_out, &c.mix.gain), (&None, &None, &None));
    let first = a.mix.fade_out.as_ref().unwrap();
    assert_eq!((first.before, first.after, first.effect.as_str()), (Ratio(1, 12), Ratio(1, 6), "linear"));
    assert_eq!(b.mix.fade_in.as_ref(), Some(first), "both clips have the dissolve between them");
    assert_eq!(b.mix.fade_out.as_ref().unwrap().effect, "constant_power");
    // `b` is silent where its dissolve begins, two frames before its cut point.
    let Some(Gain::Varying { linear: true, points }) = &b.mix.gain else { panic!("expected a gain line") };
    assert_eq!(points[0], (Tick(-rate.tick_of(2).0), 0.0));
}

/// A track's fader and pan come back apart from its clips' gain, from the same file through both
/// readers, and callers that don't ask for them read what they did.
#[test]
fn a_track_keeps_its_own_gain_and_pan() {
    use crate::model::TrackMix;
    use turnover::Options;
    let rate = FrameRate::FPS_24;
    let mut doc = Document::default();
    doc.sources.push(source("dialogue", "take.wav", CKind::Sound, rate, 48, None));
    let gained = |start: i64| match clip(rate, 0, start, 12, "a") {
        CItem::Clip(c) => CItem::Clip(CClip { gain: Some(Gain::Constant(0.5)), ..c }),
        other => other,
    };
    let two = track(CKind::Sound, "Ride", 1, vec![gained(0), clip(rate, 0, 12, 12, "b")]);
    let one = track(CKind::Sound, "Fader", 2, vec![gained(0)]);
    let plain = track(CKind::Sound, "Plain", 3, vec![gained(0)]);
    doc.compositions.push(composition("Cut", rate, vec![two, one, plain]));
    let ride = |from: f64, to: f64| Some(Gain::Varying { linear: true, points: vec![(Tick::ZERO, from), (rate.tick_of(24), to)] });
    let mixes = [TrackMix::new(ride(1.0, 0.25), ride(0.0, 1.0)), TrackMix::new(Some(Gain::Constant(0.25)), Some(Gain::Constant(0.75)))];
    let mut report = Report::default();
    let bytes = write_with_track_mix(&doc, &WriteOptions { identity: IDENTITY, small_sectors: false }, &mixes, &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");

    let half = Some(Gain::Constant(0.5));
    let t = turnover::read_with(&bytes, None, Options::with_track_mix()).unwrap();
    let read: Vec<_> = t.tracks.iter().map(|t| t.mix.clone()).collect();
    assert_eq!(read, [mixes[0].clone(), mixes[1].clone(), TrackMix::default()]);
    let gains: Vec<Vec<_>> = t.tracks.iter().map(|t| t.cuts.iter().map(|c| c.mix.gain.clone()).collect()).collect();
    assert_eq!(gains, [vec![half.clone(), None], vec![half.clone()], vec![half.clone()]]);
    assert!(!t.warnings.iter().any(|w| w.contains("bypassed")), "{:?}", t.warnings);
    // Without the option, a level goes to the clips and the rest is named.
    let t = turnover::read_with(&bytes, None, Options::with_mix()).unwrap();
    assert!(t.tracks.iter().all(|t| t.mix == TrackMix::default()));
    assert_eq!(t.tracks[1].cuts[0].mix.gain, Some(Gain::Constant(0.125)));
    assert!(t.warnings.iter().any(|w| w.contains("Ride: bypassed gain")) && t.warnings.iter().any(|w| w.contains("(pan or plug-ins)")));

    let clips = |doc: &Document| -> Vec<Vec<Option<Gain>>> {
        let gain = |i: &CItem| if let CItem::Clip(c) = i { c.gain.clone() } else { None };
        doc.compositions[0].tracks.iter().map(|t| t.items.iter().map(gain).collect()).collect()
    };
    let mut report = Report::default();
    let p = preview::Preview::open_with_track_mix(std::io::Cursor::new(bytes.clone()), &ReadOptions::default(), &mut report).unwrap();
    assert!(!report.has_warnings(), "{report}");
    assert_eq!([p.track_mix(0, 0), p.track_mix(0, 1), p.track_mix(0, 2)], [Some(&mixes[0]), Some(&mixes[1]), None]);
    assert_eq!(clips(p.document()), [vec![half.clone(), None], vec![half.clone()], vec![half.clone()]]);
    let mut report = Report::default();
    let p = preview::Preview::open(std::io::Cursor::new(bytes), &ReadOptions::default(), &mut report).unwrap();
    assert_eq!(p.track_mix(0, 0), None);
    assert_eq!(clips(p.document())[1], [Some(Gain::Constant(0.125))]);
    assert!(report.to_string().contains("audio gain around several clips was not imported"), "{report}");
}

/// A track's line of another shape comes back as straight lines, and both readers say so.
#[test]
fn a_track_line_that_is_not_followed_exactly_is_named() {
    let point = |time: i64| {
        let value = write::indirect(def::TYPE_RATIONAL, &store::rational(time, 1));
        Obj::new(cls::CONTROL_POINT).data_prop(pid::CP_TIME, store::rational(time, 1)).data_prop(pid::CP_VALUE, value)
    };
    let mut other = def::INTERP_LINEAR;
    other[0] ^= 0xFF;
    for (op, parameter) in [(def::MONO_AUDIO_PAN, def::PARAM_PAN), (def::MONO_AUDIO_GAIN, def::PARAM_AMPLITUDE)] {
        for (shape, rough) in [(def::INTERP_LINEAR, false), (other, true)] {
            let mut root = turnover_root();
            let track = turnover_track(&mut root);
            let line = Obj::new(cls::VARYING_VALUE)
                .data_prop(pid::PARAMETER_DEFINITION, parameter.to_vec())
                .with(pid::INTERPOLATION, Value::Weak(path::INTERPOLATION_DEFS.to_vec(), pid::IDENTIFICATION, shape.to_vec()))
                .with(pid::POINT_LIST, Value::StrongVec(vec![point(0), point(1)]));
            *track = audio_group(op, track.i64(pid::LENGTH).unwrap(), vec![track.clone()]).with(pid::PARAMETERS, Value::StrongVec(vec![line]));
            let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
            let t = turnover::read_with(&bytes, None, turnover::Options::with_track_mix()).unwrap();
            let mut report = Report::default();
            let p = preview::Preview::open_with_track_mix(std::io::Cursor::new(bytes), &ReadOptions::default(), &mut report).unwrap();
            assert_eq!(p.track_mix(0, 0), Some(&t.tracks[0].mix));
            assert!(matches!([&t.tracks[0].mix.gain, &t.tracks[0].mix.pan], [Some(Gain::Varying { .. }), None] | [None, Some(Gain::Varying { .. })]));
            assert_eq!(t.warnings.iter().any(|w| w.contains("as straight between")), rough, "{:?}", t.warnings);
            assert_eq!(report.to_string().contains("as straight between"), rough, "{report}");
        }
    }
}

/// Operations around a track can each hold a sequence of their own, and a length that doesn't fit
/// its input's is left to the general reading.
#[test]
fn a_track_mix_is_read_through_sequences_of_one() {
    let level = |op, parameter: store::Auid, n: i64, quarters: i64, input: Obj| {
        let value = Obj::new(cls::CONSTANT_VALUE)
            .data_prop(pid::PARAMETER_DEFINITION, parameter.to_vec())
            .data_prop(pid::CONSTANT_VALUE, write::indirect(def::TYPE_RATIONAL, &store::rational(quarters, 4)));
        audio_group(op, n, vec![input]).with(pid::PARAMETERS, Value::StrongVec(vec![value]))
    };
    let gain = |n, quarters, input| level(def::MONO_AUDIO_GAIN, def::PARAM_AMPLITUDE, n, quarters, input);
    let pan = |n, input| level(def::MONO_AUDIO_PAN, def::PARAM_PAN, n, 1, input);
    let one = |n, item| sound_component(cls::SEQUENCE, n).with(pid::COMPONENTS, Value::StrongVec(vec![item]));
    let open = |root: &Obj| {
        let bytes = store::write(root, craft_cfb::Version::V4).unwrap();
        let mut report = Report::default();
        let p = preview::Preview::open_with_track_mix(std::io::Cursor::new(bytes.clone()), &ReadOptions::default(), &mut report).unwrap();
        (bytes, p, report)
    };
    let mut root = turnover_root();
    let track = turnover_track(&mut root);
    let n = track.i64(pid::LENGTH).unwrap();
    let half = |c: &Obj| {
        let mut c = c.clone();
        c.set(pid::LENGTH, Value::Data((n / 2).to_le_bytes().to_vec()));
        c
    };
    let clip = half(&track.objs(pid::COMPONENTS)[0]);
    let two = sound_component(cls::SEQUENCE, n).with(pid::COMPONENTS, Value::StrongVec(vec![clip.clone(), clip.clone()]));
    *track = pan(n, one(n, gain(n, 2, two.clone())));
    let (bytes, p, report) = open(&root);
    assert!(!report.has_warnings(), "{report}");
    let t = turnover::read_with(&bytes, None, turnover::Options::with_track_mix()).unwrap();
    assert_eq!(t.tracks[0].cuts.len(), 2);
    assert_eq!((&t.tracks[0].mix.gain, &t.tracks[0].mix.pan), (&Some(Gain::Constant(0.5)), &Some(Gain::Constant(0.25))));
    assert_eq!(p.track_mix(0, 0), Some(&t.tracks[0].mix));
    let tracks_only = turnover::read_with(&bytes, None, turnover::Options { tracks: true, ..Default::default() }).unwrap();
    assert_eq!(tracks_only.tracks[0].mix, t.tracks[0].mix);
    // One clip with a gain of its own under the track's pan keeps it.
    let mut root = turnover_root();
    let clip = turnover_track(&mut root).objs(pid::COMPONENTS)[0].clone();
    let n = clip.i64(pid::LENGTH).unwrap();
    *turnover_track(&mut root) = pan(n, one(n, gain(n, 2, clip)));
    let (bytes, p, _) = open(&root);
    let t = turnover::read_with(&bytes, None, turnover::Options::with_track_mix()).unwrap();
    assert_eq!((&t.tracks[0].mix.gain, &t.tracks[0].cuts[0].mix.gain), (&None, &Some(Gain::Constant(0.5))));
    assert_eq!(p.track_mix(0, 0), Some(&t.tracks[0].mix));
    // The operation is half as long as what it is around: the track is as long as without the option.
    let mut root = turnover_root();
    let track = turnover_track(&mut root);
    let n = track.i64(pid::LENGTH).unwrap();
    *track = gain(n / 2, 2, track.clone());
    let (bytes, p, _) = open(&root);
    let plain = read(&bytes, &mut Report::default()).unwrap();
    assert_eq!(p.track_mix(0, 0), None);
    assert_eq!(format!("{:?}", p.document().compositions[0].tracks[0].items), format!("{:?}", plain.compositions[0].tracks[0].items));
}

/// A day at a high sample rate has more samples than a point's time has bits for.
#[test]
fn a_line_over_a_very_long_track_keeps_its_times() {
    use crate::model::TrackMix;
    let rate = FrameRate::FPS_24;
    let hour = |h: i64| rate.tick_of(h * 3600 * 24);
    let mut doc = Document::default();
    doc.sources.push(source("dialogue", "take.wav", CKind::Sound, rate, 48, None));
    doc.compositions.push(composition("Cut", rate, vec![track(CKind::Sound, "A1", 1, vec![CItem::Filler(hour(20)), clip(rate, 0, 0, 24, "a")])]));
    let line = Some(Gain::Varying { linear: true, points: vec![(Tick::ZERO, 1.0), (hour(16), 0.5), (hour(20), 0.0)] });
    let options = WriteOptions { identity: IDENTITY, small_sectors: false };
    let bytes = write_with_track_mix(&doc, &options, &[TrackMix::new(line, Some(Gain::Constant(3.0)))], &mut Report::default()).unwrap();
    let p = preview::Preview::open_with_track_mix(std::io::Cursor::new(bytes), &ReadOptions::default(), &mut Report::default()).unwrap();
    let mix = p.track_mix(0, 0).unwrap();
    assert_eq!(mix.pan, Some(Gain::Constant(1.0)), "a pan stays between the sides");
    let Some(Gain::Varying { points, .. }) = &mix.gain else { panic!("a line") };
    for (point, want) in points.iter().zip([0, 16, 20]) {
        assert!((point.0.0 - hour(want).0).abs() < rate.tick_of(1).0 / 100, "{point:?}");
    }
}

/// The operations around a track refer to definitions the file has.
#[test]
fn a_written_track_mix_has_its_definitions() {
    use crate::model::TrackMix;
    let options = WriteOptions { identity: IDENTITY, small_sectors: false };
    let mix = [TrackMix::default(), TrackMix::new(Some(Gain::Constant(0.5)), Some(Gain::Constant(0.25)))];
    let bytes = write_with_track_mix(&document(), &options, &mix, &mut Report::default()).unwrap();
    let mut root = store::read(&bytes).unwrap();
    let dict = root.strong(pid::ROOT_HEADER).unwrap().strong(pid::DICTIONARY).unwrap();
    let definitions = Definitions {
        data: keys(dict, pid::DATA_DEFINITIONS),
        operations: keys(dict, pid::OPERATION_DEFINITIONS),
        interpolation: keys(dict, pid::INTERPOLATION_DEFINITIONS),
        containers: keys(dict, pid::CONTAINER_DEFINITIONS),
        parameters: keys(dict, pid::PARAMETER_DEFINITIONS),
    };
    assert!(definitions.parameters.contains(&def::PARAM_PAN[..]));
    let mobs = turnover_mobs(&mut root).clone();
    for mob in &mobs {
        assert_mob(mob, &mobs, &definitions);
    }
    let pans = mobs.iter().flat_map(|m| m.objs(pid::SLOTS)).filter_map(|s| s.strong(pid::SEGMENT));
    assert_eq!(pans.filter(|s| s.weak_key(pid::OPERATION) == Some(&def::MONO_AUDIO_PAN)).count(), 1);
}

/// Of a pan inside another the outer one applies, and a position off either side isn't one.
#[test]
fn a_nested_or_impossible_track_pan_is_bypassed() {
    let mut root = turnover_root();
    let track = turnover_track(&mut root).clone();
    let n = track.i64(pid::LENGTH).unwrap();
    let pan = |position: i64, input: Obj| {
        let value = Obj::new(cls::CONSTANT_VALUE)
            .data_prop(pid::PARAMETER_DEFINITION, def::PARAM_PAN.to_vec())
            .data_prop(pid::CONSTANT_VALUE, write::indirect(def::TYPE_RATIONAL, &store::rational(position, 4)));
        audio_group(def::MONO_AUDIO_PAN, n, vec![input]).with(pid::PARAMETERS, Value::StrongVec(vec![value]))
    };
    for (segment, want) in [
        (pan(1, pan(3, track.clone())), Some(Gain::Constant(0.25))),
        (pan(5, track.clone()), None),
        (pan(-1, track.clone()), None),
        (pan(5, pan(3, track.clone())), None),
    ] {
        let mut root = turnover_root();
        *turnover_track(&mut root) = segment;
        let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
        let t = turnover::read_with(&bytes, None, turnover::Options::with_track_mix()).unwrap();
        assert_eq!(t.tracks[0].mix.pan, want);
        assert!(t.warnings.iter().any(|w| w.contains("bypassed")), "{:?}", t.warnings);
        let mut report = Report::default();
        let p = preview::Preview::open_with_track_mix(std::io::Cursor::new(bytes), &ReadOptions::default(), &mut report).unwrap();
        assert_eq!(p.track_mix(0, 0).and_then(|m| m.pan.clone()), want);
        assert!(report.to_string().contains("bypassed"), "{report}");
    }
}

/// Operations around a whole track or inside the recording's own chain: static gain multiplies in,
/// and what has no single gain line is left out and said.
#[test]
fn a_turnover_combines_nested_gains_and_says_what_it_leaves_out() {
    let mut root = turnover_root();
    let track = turnover_track(&mut root);
    let clip = track.objs(pid::COMPONENTS)[0].clone();
    let n = clip.i64(pid::LENGTH).unwrap();
    let gain = |value: Option<(i64, i64)>, input: Obj| {
        let length = input.i64(pid::LENGTH).unwrap();
        let group = audio_group(def::MONO_AUDIO_GAIN, length, vec![input]);
        let Some((num, den)) = value else { return group };
        let data = write::indirect(def::TYPE_RATIONAL, &store::rational(num, den));
        let parameter =
            Obj::new(cls::CONSTANT_VALUE).data_prop(pid::PARAMETER_DEFINITION, def::PARAM_AMPLITUDE.to_vec()).data_prop(pid::CONSTANT_VALUE, data);
        group.with(pid::PARAMETERS, Value::StrongVec(vec![parameter]))
    };
    let seq = |items: Vec<Obj>| sound_component(cls::SEQUENCE, n * items.len() as i64).with(pid::COMPONENTS, Value::StrongVec(items));
    let read = |segment: Obj| {
        let mut root = turnover_root();
        *turnover_track(&mut root) = segment;
        turnover::read_with(&store::write(&root, craft_cfb::Version::V4).unwrap(), None, turnover::Options::with_mix()).unwrap()
    };
    let bypassed = |t: &turnover::Turnover| t.warnings.iter().any(|w| w.contains("bypassed"));

    let t = read(gain(Some((1, 2)), seq(vec![gain(Some((1, 2)), clip.clone()), clip.clone()])));
    let gains: Vec<_> = t.tracks[0].cuts.iter().map(|c| c.mix.gain.clone()).collect();
    assert_eq!(gains, [Some(Gain::Constant(0.25)), Some(Gain::Constant(0.5))]);
    assert!(!bypassed(&t), "{:?}", t.warnings);

    for value in [None, Some((-1, 2))] {
        let t = read(seq(vec![gain(value, clip.clone())]));
        assert!(t.tracks[0].cuts[0].mix.gain.is_none() && bypassed(&t), "{value:?}: {:?}", t.warnings);
    }
    let t = read(audio_group(def::MONO_AUDIO_PAN, n, vec![clip.clone()]));
    assert!(t.tracks[0].cuts[0].mix.gain.is_none() && bypassed(&t), "pan is not gain: {:?}", t.warnings);
    let mut older = gain(Some((1, 2)), clip.clone());
    older.set(pid::OPERATION, Value::Weak(path::OPERATION_DEFS.to_vec(), pid::IDENTIFICATION, def::MONO_AUDIO_PAN.to_vec()));
    let t = read(older);
    assert!(t.tracks[0].cuts[0].mix.gain == Some(Gain::Constant(0.5)) && !bypassed(&t), "unless an older file says so: {:?}", t.warnings);

    // A gain on the recording itself, under one on the clip.
    let mut root = turnover_root();
    let master = turnover_mobs(&mut root).iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    for slot in objs_mut(master, pid::SLOTS) {
        let segment = strong_mut(slot, pid::SEGMENT);
        *segment = gain(Some((1, 2)), segment.clone());
    }
    *turnover_track(&mut root) = gain(Some((1, 2)), clip);
    let t = turnover::read_with(&store::write(&root, craft_cfb::Version::V4).unwrap(), None, turnover::Options::with_mix()).unwrap();
    assert_eq!(t.tracks[0].cuts[0].mix.gain, Some(Gain::Constant(0.25)));
}

/// A slot of markers is only markers when everything in it is one: sound in it isn't passed over.
#[test]
fn a_turnover_checks_what_else_a_marker_slot_holds() {
    let read = |items: Vec<Obj>, mix: bool| {
        let mut root = turnover_root();
        let mobs = turnover_mobs(&mut root);
        let comp = mobs.iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
        let slot = Obj::new(cls::EVENT_MOB_SLOT)
            .data_prop(pid::SLOT_ID, 90u32.to_le_bytes().to_vec())
            .data_prop(pid::EVENT_EDIT_RATE, store::rational(24, 1))
            .with(pid::SEGMENT, Value::Strong(Box::new(sound_component(cls::SEQUENCE, 24).with(pid::COMPONENTS, Value::StrongVec(items)))));
        let mut slots = comp.objs(pid::SLOTS).to_vec();
        slots.push(slot);
        comp.set(pid::SLOTS, Value::StrongVec(slots));
        let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
        let options = if mix { turnover::Options::with_mix() } else { turnover::Options::default() };
        turnover::read_with(&bytes, None, options).map(|t| t.markers.len())
    };
    let marker = || Obj::new(cls::COMMENT_MARKER).data_prop(pid::POSITION, 5i64.to_le_bytes().to_vec());
    assert_eq!(read(vec![marker(), marker()], true).unwrap(), 2);
    let sound = || sound_component(cls::FILLER, 24);
    assert!(read(vec![marker(), sound()], false).is_err(), "the dry read refuses it");
    assert!(read(vec![marker(), sound()], true).is_err(), "so asking for markers does too");
}

/// A dissolve longer than a clip beside it, or that runs into the clip's other dissolve, can't be
/// played, so it stays a hard cut and is said to.
#[test]
fn a_turnover_dissolve_too_long_for_its_clips_stays_a_hard_cut() {
    let source = store::read(&audio_turnover_with(|i, name| vec![clip(FrameRate::FPS_24, i, 0, 12, name)], None)).unwrap();
    let mut root = source.clone();
    let whole = turnover_track(&mut root).objs(pid::COMPONENTS)[0].clone();
    let frame = whole.i64(pid::LENGTH).unwrap() / 12;
    // Clips of these lengths in frames, with a dissolve of (length, cut point) after each but the last.
    let fades = |lengths: &[i64], dissolves: &[(i64, i64)]| {
        let mut items = Vec::new();
        let mut total = 0;
        for (i, n) in lengths.iter().enumerate() {
            let mut clip = whole.clone();
            clip.set(pid::LENGTH, Value::Data((n * frame).to_le_bytes().to_vec()));
            items.push(clip);
            total += n;
            if let Some((n, cut)) = dissolves.get(i) {
                let group = audio_group(def::MONO_AUDIO_DISSOLVE, n * frame, vec![]);
                items.push(
                    sound_component(cls::TRANSITION, n * frame)
                        .data_prop(pid::CUT_POINT, (cut * frame).to_le_bytes().to_vec())
                        .with(pid::OPERATION_GROUP, Value::Strong(Box::new(group))),
                );
                total -= n;
            }
        }
        let mut root = source.clone();
        *turnover_track(&mut root) = sound_component(cls::SEQUENCE, total * frame).with(pid::COMPONENTS, Value::StrongVec(items));
        let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
        let t = turnover::read_with(&bytes, None, turnover::Options::with_mix()).unwrap();
        let hard = t.warnings.iter().any(|w| w.contains("hard cuts"));
        (t.tracks[0].cuts.iter().map(|c| (c.mix.fade_in.is_some(), c.mix.fade_out.is_some())).collect::<Vec<_>>(), hard)
    };
    assert_eq!(fades(&[12, 6, 12], &[(3, 1), (3, 1)]), (vec![(false, true), (true, true), (true, false)], false), "meeting ones are kept");
    assert_eq!(fades(&[12, 3, 12], &[(6, 0)]), (vec![(false, false); 3], true), "longer than the clip after it");
    assert_eq!(fades(&[4, 12], &[(6, 6)]), (vec![(false, false); 2], true), "longer than the clip before it");
    assert_eq!(fades(&[12, 12, 12], &[(10, 5), (10, 5)]), (vec![(false, false); 3], true), "overlapping");
    assert_eq!(fades(&[12, 10, 4], &[(8, 4), (6, 2)]), (vec![(false, false); 3], true), "running past the hard cut after the clip");
    assert_eq!(fades(&[12, 12, 4], &[(8, 4), (6, 2)]), (vec![(false, true), (true, false), (false, false)], true), "ending at that hard cut");
    assert_eq!(fades(&[4, 10, 12], &[(6, 4), (8, 4)]), (vec![(false, false); 3], true), "running into what a hard cut took off the clip");
}

/// A song that uses a nested composition is the only one to choose from, and a file with only
/// recordings says so.
#[test]
fn a_turnover_takes_the_only_composition_that_nothing_else_uses() {
    let mut root = turnover_root();
    let mobs = turnover_mobs(&mut root);
    let mut nested = mobs.iter().find(|m| m.class == cls::COMPOSITION_MOB).unwrap().clone();
    let id = [7; 32];
    nested.set(pid::MOB_ID, Value::Data(id.to_vec()));
    let sound = nested
        .objs(pid::SLOTS)
        .iter()
        .find(|s| s.strong(pid::SEGMENT).is_some_and(|s| s.objs(pid::COMPONENTS).iter().any(|c| c.class == cls::SOURCE_CLIP)));
    let slot = sound.unwrap().u32(pid::SLOT_ID).unwrap();
    mobs.push(nested);
    assert!(turnover_error(&root).contains("Choose exactly one composition"), "two songs that don't use each other");

    let clip = &mut objs_mut(turnover_track(&mut root), pid::COMPONENTS)[0];
    clip.set(pid::SOURCE_ID, Value::Data(id.to_vec()));
    clip.set(pid::SOURCE_MOB_SLOT_ID, Value::Data(slot.to_le_bytes().to_vec()));
    let read = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    assert_eq!(read.tracks.iter().map(|t| t.cuts.len()).collect::<Vec<_>>(), [1, 1]);

    turnover_mobs(&mut root).retain(|m| m.class != cls::COMPOSITION_MOB);
    assert!(turnover_error(&root).contains("no composition"));
}

/// Clips that are only grouped in a sequence of their own play as if they weren't.
#[test]
fn a_turnover_opens_sequences_that_only_group_clips() {
    let rate = FrameRate::FPS_24;
    let flat = store::read(&audio_turnover_with(|i, name| vec![clip(rate, i, 0, 12, name), clip(rate, i, 24, 12, name)], None)).unwrap();
    let cuts = |root: &Obj| {
        let t = turnover::read(&store::write(root, craft_cfb::Version::V4).unwrap(), None).unwrap();
        t.tracks[0].cuts.iter().map(|c| (c.start, c.end, c.offset)).collect::<Vec<_>>()
    };
    let mut grouped = flat.clone();
    let track = turnover_track(&mut grouped);
    let inner = track.clone();
    let n = track.i64(pid::LENGTH).unwrap();
    let one = sound_component(cls::SEQUENCE, n).with(pid::COMPONENTS, Value::StrongVec(vec![inner]));
    track.set(pid::COMPONENTS, Value::StrongVec(vec![one]));
    assert_eq!(cuts(&flat).len(), 2);
    assert_eq!(cuts(&grouped), cuts(&flat));
}

/// A group beside a dissolve is not opened, also when it is the only thing in another group: a dissolve longer than
/// its last clip would refuse the whole song.
#[test]
fn a_group_beside_a_dissolve_is_left_out_alone_however_deep_it_is() {
    let rate = FrameRate::FPS_24;
    let clips = |i: usize, name: &str| vec![clip(rate, i, 0, 12, name), clip(rate, i, 24, 12, name), clip(rate, i, 0, 48, name)];
    let root = store::read(&audio_turnover_with(clips, None)).unwrap();
    let kept = |levels: usize| {
        let mut root = root.clone();
        let track = turnover_track(&mut root);
        let items = objs_mut(track, pid::COMPONENTS);
        let last = items.remove(2);
        let (short, long) = (items[1].i64(pid::LENGTH).unwrap(), last.i64(pid::LENGTH).unwrap());
        let mut inside = std::mem::take(items);
        for _ in 0..levels {
            inside = vec![sound_component(cls::SEQUENCE, 2 * short).with(pid::COMPONENTS, Value::StrongVec(inside))];
        }
        let n = short + 2;
        let dissolve = sound_component(cls::TRANSITION, n)
            .data_prop(pid::CUT_POINT, 0i64.to_le_bytes().to_vec())
            .with(pid::OPERATION_GROUP, Value::Strong(Box::new(audio_group(def::MONO_AUDIO_DISSOLVE, n, vec![]))));
        inside.extend([dissolve, last]);
        track.set(pid::COMPONENTS, Value::StrongVec(inside));
        track.set(pid::LENGTH, Value::Data((2 * short + long - n).to_le_bytes().to_vec()));
        let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
        turnover::read_with(&bytes, None, turnover::Options::with_mix().leave_out_unreadable()).unwrap().tracks[0].cuts.len()
    };
    assert_eq!((kept(1), kept(2)), (1, 1));
}

/// Some programs count every slot in samples, the timecode's too, put the one clip of a media item between two
/// empty fillers, and give a clip without automation a gain line with no points.
#[test]
fn a_turnover_reads_the_timecode_and_media_items_of_programs_that_count_in_samples() {
    let mut root = turnover_root();
    let before = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    for mob in turnover_mobs(&mut root) {
        let (item, song) = (mob.class == cls::MASTER_MOB, mob.class == cls::COMPOSITION_MOB);
        for slot in objs_mut(mob, pid::SLOTS).iter_mut().filter(|s| s.get(pid::SEGMENT).is_some()) {
            let segment = strong_mut(slot, pid::SEGMENT);
            if item {
                let empty = || sound_component(cls::FILLER, 0);
                let n = segment.i64(pid::LENGTH).unwrap();
                let clip = segment.clone();
                *segment = sound_component(cls::SEQUENCE, n).with(pid::COMPONENTS, Value::StrongVec(vec![empty(), clip, empty()]));
            } else if song && segment.class == cls::TIMECODE {
                segment.set(pid::TC_START, Value::Data(96_000i64.to_le_bytes().to_vec()));
                segment.set(pid::TC_FPS, Value::Data(24u16.to_le_bytes().to_vec()));
                slot.set(pid::EDIT_RATE, Value::Data(store::rational(48_000, 1)));
            } else if song && segment.class == cls::SEQUENCE {
                let clip = &mut objs_mut(segment, pid::COMPONENTS)[0];
                let line = Obj::new(cls::VARYING_VALUE).data_prop(pid::PARAMETER_DEFINITION, def::PARAM_AMPLITUDE.to_vec());
                let group = audio_group(def::MONO_AUDIO_GAIN, clip.i64(pid::LENGTH).unwrap(), vec![clip.clone()]);
                *clip = group.with(pid::PARAMETERS, Value::StrongVec(vec![line.with(pid::POINT_LIST, Value::StrongVec(vec![]))]));
            }
        }
    }
    let read = turnover::read_with(&store::write(&root, craft_cfb::Version::V4).unwrap(), None, turnover::Options::with_mix()).unwrap();
    assert_eq!(read.timecode, Some((turnover::Ratio(2, 1), turnover::Ratio(24, 1), false)));
    let cuts = |t: &turnover::Turnover| t.tracks.iter().flat_map(|t| &t.cuts).map(|c| (c.start, c.end, c.offset)).collect::<Vec<_>>();
    assert_eq!(cuts(&read), cuts(&before));
    assert!(read.tracks.iter().flat_map(|t| &t.cuts).all(|c| c.mix.gain.is_none()));
    assert!(read.warnings.iter().any(|w| w.contains("counted in samples")), "{:?}", read.warnings);
    assert!(!read.warnings.iter().any(|w| w.contains("gain")), "{:?}", read.warnings);
}

/// A clip in frames of another length than its recording's can end a fraction of a frame past it.
#[test]
fn a_turnover_cut_that_rounding_makes_too_long_ends_with_its_file() {
    let bytes = |samples| {
        let mut root = store::read(&audio_turnover_with(|i, name| vec![clip(FrameRate::FPS_24, i, 0, 24, name)], Some(samples))).unwrap();
        let comp = turnover_mobs(&mut root).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
        for slot in objs_mut(comp, pid::SLOTS).iter_mut().filter(|s| s.strong(pid::SEGMENT).is_some_and(|s| s.class == cls::SEQUENCE)) {
            slot.set(pid::EDIT_RATE, Value::Data(store::rational(24, 1)));
            let track = strong_mut(slot, pid::SEGMENT);
            track.set(pid::LENGTH, Value::Data(24i64.to_le_bytes().to_vec()));
            objs_mut(track, pid::COMPONENTS)[0].set(pid::LENGTH, Value::Data(24i64.to_le_bytes().to_vec()));
        }
        store::write(&root, craft_cfb::Version::V4).unwrap()
    };
    // The files end half a frame before the clip does, then two frames before.
    let read = turnover::read(&bytes(47_000), None).unwrap();
    for track in &read.tracks {
        let cut = &track.cuts[0];
        assert!(read.sources[cut.source].holds(cut));
        assert_ne!(cut.end, track.duration);
    }
    assert!(turnover::read(&bytes(44_000), None).is_err());
}

/// Asked to, a turnover leaves out what it can't read, says so, and keeps every other clip in place.
#[test]
fn a_turnover_can_leave_out_a_clip_it_cannot_read() {
    let rate = FrameRate::FPS_24;
    let clips = |i: usize, name: &str| vec![clip(rate, i, 0, 12, name), clip(rate, i, 24, 12, name), clip(rate, i, 48, 12, name)];
    let mut root = store::read(&audio_turnover_with(clips, None)).unwrap();
    let whole = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    let track = turnover_track(&mut root);
    let first = &mut objs_mut(track, pid::COMPONENTS)[1];
    let n = first.i64(pid::LENGTH).unwrap();
    *first = audio_group([0xEE; 16], n, vec![first.clone()]);
    let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
    assert!(turnover::read(&bytes, None).is_err(), "refused unless asked");
    let left = turnover::read_with(&bytes, None, turnover::Options::default().leave_out_unreadable()).unwrap();
    let places = |t: &turnover::Turnover, i: usize| t.tracks[i].cuts.iter().map(|c| (c.start, c.offset)).collect::<Vec<_>>();
    let mut kept = places(&whole, 0);
    kept.remove(1);
    assert_eq!(places(&left, 0), kept);
    assert_eq!(places(&left, 1), places(&whole, 1));
    assert_eq!(left.tracks[0].duration, whole.tracks[0].duration);
    assert!(left.warnings.iter().any(|w| w.contains("left out 1 clip")), "{:?}", left.warnings);
}

/// A file that only a left-out clip used is not listed, so nobody is asked to find it.
#[test]
fn a_recording_of_another_kind_is_left_out_with_its_file() {
    let mut root = turnover_root();
    let mob = turnover_mobs(&mut root).iter_mut().find(|m| m.class == cls::SOURCE_MOB).unwrap();
    strong_mut(mob, pid::ESSENCE_DESCRIPTION).class = [0xDD; 16];
    let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
    assert!(turnover::read(&bytes, None).is_err());
    let left = turnover::read_with(&bytes, None, turnover::Options::default().leave_out_unreadable()).unwrap();
    assert_eq!(left.tracks.iter().map(|t| t.cuts.len()).sum::<usize>(), 1);
    assert_eq!(left.sources.len(), 1);
    assert!(left.warnings.iter().any(|w| w.contains("not a WAV or MXF")));
}

#[test]
fn turnover_handles_single_clip_sequences_inside_gain_and_pan() {
    for op in [def::MONO_AUDIO_GAIN, def::MONO_AUDIO_PAN] {
        let mut root = turnover_root();
        let track = turnover_track(&mut root);
        let src = track.objs(pid::COMPONENTS)[0].clone();
        let n = src.i64(pid::LENGTH).unwrap();
        let seq = sound_component(cls::SEQUENCE, n).with(pid::COMPONENTS, Value::StrongVec(vec![src]));
        objs_mut(track, pid::COMPONENTS)[0] = audio_group(op, n, vec![seq]);
        let result = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
        assert_eq!(result.tracks[0].cuts.len(), 1);
        assert!(result.warnings.iter().any(|s| s.contains("bypassed")));
    }
}

#[test]
fn turnover_preserves_silent_channel_positions() {
    for silent in [0, 1] {
        let mut root = turnover_root();
        let track = turnover_track(&mut root);
        let src = track.objs(pid::COMPONENTS)[0].clone();
        let n = src.i64(pid::LENGTH).unwrap();
        let mut pair = vec![src.clone(), src];
        pair[silent].set(pid::SOURCE_ID, Value::Data(vec![0; 32]));
        objs_mut(track, pid::COMPONENTS)[0] = audio_group(def::CHANNEL_COMBINER, n, pair);
        let result = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
        assert_eq!(result.tracks.len(), 3);
        assert!(result.tracks[silent].cuts.is_empty());
        assert_eq!(result.tracks[1 - silent].cuts.len(), 1);
        assert_eq!(result.tracks[0].duration, result.tracks[1].duration);
        assert!(result.warnings.iter().any(|s| s.contains("no source")));
    }
}

#[test]
fn turnover_preserves_channel_order_and_refuses_ambiguous_inputs() {
    let mut root = turnover_root();
    let comp = turnover_mobs(&mut root).iter().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    let pair: Vec<_> = comp
        .objs(pid::SLOTS)
        .iter()
        .filter_map(|s| s.strong(pid::SEGMENT))
        .flat_map(|s| s.objs(pid::COMPONENTS))
        .filter(|x| x.class == cls::SOURCE_CLIP)
        .cloned()
        .collect();
    let n = pair[0].i64(pid::LENGTH).unwrap();
    let track = turnover_track(&mut root);
    objs_mut(track, pid::COMPONENTS)[0] = audio_group(def::CHANNEL_COMBINER, n, pair);
    let result = turnover::read(&store::write(&root, craft_cfb::Version::V4).unwrap(), None).unwrap();
    assert_eq!(result.tracks.len(), 3);
    for (i, t) in result.tracks[..2].iter().enumerate() {
        assert_eq!(result.sources[t.cuts[0].source].reference.file_package_umid, turnover_audio_id(i as u8 + 1).1);
    }
    // The pair keeps the track's gain, but one pan doesn't fit both of its channels.
    for (place, warned) in [(1, true), (2, false)] {
        let mut root = root.clone();
        let track = objs_mut(turnover_mobs(&mut root).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap(), pid::SLOTS)
            .iter_mut()
            .map(|s| strong_mut(s, pid::SEGMENT))
            .find(|s| s.objs(pid::COMPONENTS).iter().any(|x| x.class == cls::OPERATION_GROUP))
            .unwrap();
        for (op, param, quarters) in [(def::MONO_AUDIO_GAIN, def::PARAM_AMPLITUDE, 3), (def::MONO_AUDIO_PAN, def::PARAM_PAN, place)] {
            let value = Obj::new(cls::CONSTANT_VALUE)
                .data_prop(pid::PARAMETER_DEFINITION, param.to_vec())
                .data_prop(pid::CONSTANT_VALUE, write::indirect(def::TYPE_RATIONAL, &store::rational(quarters, 4)));
            *track = audio_group(op, track.i64(pid::LENGTH).unwrap(), vec![track.clone()]).with(pid::PARAMETERS, Value::StrongVec(vec![value]));
        }
        let bytes = store::write(&root, craft_cfb::Version::V4).unwrap();
        let t = turnover::read_with(&bytes, None, turnover::Options::with_track_mix()).unwrap();
        for half in &t.tracks[..2] {
            assert_eq!((&half.mix.gain, &half.mix.pan), (&Some(Gain::Constant(0.75)), &None));
        }
        assert_eq!(t.warnings.iter().any(|w| w.contains("bypassed the pan of a split channel pair")), warned, "{:?}", t.warnings);
    }
    let comp = turnover_mobs(&mut root).iter_mut().find(|m| m.class == cls::COMPOSITION_MOB).unwrap();
    let seq = objs_mut(comp, pid::SLOTS)
        .iter_mut()
        .map(|s| strong_mut(s, pid::SEGMENT))
        .find(|s| s.objs(pid::COMPONENTS).iter().any(|x| x.class == cls::OPERATION_GROUP))
        .unwrap();
    let op = &mut objs_mut(seq, pid::COMPONENTS)[0];
    objs_mut(op, pid::INPUT_SEGMENTS)[1].set(pid::LENGTH, Value::Data((n + 1).to_le_bytes().to_vec()));
    assert!(turnover_error(&root).contains("channel combination"));
}

#[test]
fn turnover_follows_a_single_composition_source_but_rejects_extra_recordings() {
    let mut root = turnover_root();
    let mobs = turnover_mobs(&mut root);
    let main = mobs.iter().find(|m| m.class == cls::COMPOSITION_MOB).unwrap().mob_id(pid::MOB_ID).unwrap();
    let master = mobs.iter_mut().find(|m| m.class == cls::MASTER_MOB).unwrap();
    master.class = cls::COMPOSITION_MOB;
    let seg = strong_mut(&mut objs_mut(master, pid::SLOTS)[0], pid::SEGMENT);
    *seg = audio_group(def::MONO_AUDIO_PAN, seg.i64(pid::LENGTH).unwrap(), vec![seg.clone()]);
    let seq = turnover_track(&mut root);
    let n = seq.i64(pid::LENGTH).unwrap();
    let clip = seq.objs(pid::COMPONENTS)[0].clone();
    let scope = sound_component(cls::SCOPE_REFERENCE, n)
        .data_prop(pid::RELATIVE_SLOT, 1u32.to_le_bytes().to_vec())
        .data_prop(pid::RELATIVE_SCOPE, 1u32.to_le_bytes().to_vec());
    let insert =
        |input| audio_group(def::MULTIBAND_EQ, n, vec![sound_component(cls::SEQUENCE, n).with(pid::COMPONENTS, Value::StrongVec(vec![input]))]);
    let dry = seq.clone();
    *seq = audio_group(def::TRACK_EFFECTS, n, vec![dry.clone(), insert(scope)]);
    let read = |root: &Obj| turnover::read(&store::write(root, craft_cfb::Version::V4).unwrap(), Some(&turnover::urn(main)));
    let result = read(&root).unwrap();
    assert_eq!(result.sources.len(), 2);
    let main = turnover_mobs(&mut root).iter_mut().find(|m| m.mob_id(pid::MOB_ID) == Some(main)).unwrap();
    let seg = objs_mut(main, pid::SLOTS).iter_mut().map(|s| strong_mut(s, pid::SEGMENT)).find(|s| s.class == cls::OPERATION_GROUP).unwrap();
    *seg = audio_group(def::TRACK_EFFECTS, n, vec![dry, insert(clip)]);
    assert!(read(&root).err().unwrap().to_string().contains("OperationGroup"));
}
