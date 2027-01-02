//! Reading and querying the xref table of a PDF file.

use crate::crypto::{DecryptionError, DecryptionTarget, Decryptor, get};
use crate::data::Data;
use crate::metadata::Metadata;
use crate::object::Name;
use crate::object::Number;
use crate::object::ObjectIdentifier;
use crate::object::Stream;
use crate::object::dict::keys::{
    AUTHOR, CREATION_DATE, CREATOR, ENCRYPT, FIRST, ID, INDEX, INFO, KEYWORDS, MOD_DATE, N,
    OCPROPERTIES, PAGES, PREV, PRODUCER, ROOT, SIZE, SUBJECT, TITLE, TYPE, VERSION, W, XREF_STM,
};
use crate::object::dict::{DictCache, probe_dict};
use crate::object::indirect::{Chain, IndirectObject, UnrecordedObject};
use crate::object::{Array, MaybeRef, ObjRef};
use crate::object::{DateTime, Dict};
use crate::object::{Object, ObjectLike};
use crate::pdf::PdfVersion;
use crate::reader::Reader;
use crate::reader::{Readable, ReaderContext, ReaderExt};
use crate::sync::{Arc, FxHashMap, Mutex, RwLock, RwLockExt};
use crate::trivia::{is_eol_character, is_regular_character, is_white_space_character};
use crate::util::findr_needle;
use crate::{DecodeLimits, PdfData, object};
use alloc::borrow::Cow;
use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::max;
use core::iter;
use core::ops::Deref;

pub(crate) const XREF_ENTRY_LEN: usize = 20;

/// PdfCraft patch: (hayro-syntax (33)) how many references a read follows through objects that hold
/// nothing else. Past it, as any cycle goes, the object reads as a missing one.
const MAX_REFERENCE_HOPS: usize = 32;

/// PdfCraft patch: (hayro-syntax (33)) what [`XRef::fetch`] found at an object's place.
enum Fetched<T> {
    Object(T),
    /// All the object holds is a reference to this one.
    Reference(ObjectIdentifier),
}

#[derive(Debug, Copy, Clone)]
pub(crate) enum XRefError {
    Unknown,
    Encryption(DecryptionError),
}

/// Parse the "root" xref from the PDF.
#[cfg(test)]
pub(crate) fn root_xref(data: PdfData, password: &[u8], limits: DecodeLimits) -> Result<(XRef, bool), XRefError> {
    root_xref_controlled(data, password, limits, None)
}

/// PdfCraft patch: (hayro-syntax (45)) also whether the table was rebuilt because the newest
/// section cuts off the page tree (see below).
pub(crate) fn root_xref_controlled(data: PdfData, password: &[u8], limits: DecodeLimits, control: Option<crate::cancel::Control>) -> Result<(XRef, bool), XRefError> {
    let mut xref_map = FxHashMap::default();
    let xref_pos = find_last_xref_pos_controlled(data.as_ref(), control.as_ref()).ok_or(XRefError::Unknown)?;
    let trailer = populate_xref_controlled(data.as_ref(), xref_pos, &mut xref_map, limits, control.clone()).ok_or(XRefError::Unknown)?;
    // PdfCraft patch: (hayro-syntax (45)) whether the newest section names an earlier one. Its
    // `/XRefStm` (a hybrid file's stream, §7.5.8.4) belongs to the same update and doesn't count,
    // as `pdfcraft-cos` doesn't count it.
    let linked = Reader::new(trailer)
        .read_with_context::<Dict<'_>>(&ReaderContext::dummy())
        .is_some_and(|newest| prev_offset(data.as_ref(), &newest, &XrefMap::default()).is_some());

    let map = MapRepr { xref_map, repaired: false, entries_left_out: false };
    let xref = XRef::new(data.clone(), map, XRefInput::TrailerDictData(trailer), password, limits, control)?;
    // PdfCraft patch: (hayro-syntax (45)) an update whose section has no `/Prev` (ISO 32000-2
    // §7.5.6, §7.5.8.2) cuts off the revisions before it, and with them the page tree its catalog
    // names (the signed files of PDFBOX-2720 and PDFBOX-2942). The table is rebuilt by scanning
    // the file, as for a broken one, so the page tree is found rather than whatever page
    // dictionaries `Pages::new_brute_force` turns up. Only when that section names no earlier
    // one, the file holds another `startxref`, and the page tree can't be read: the conditions
    // `pdfcraft-cos` rebuilds under, so the two agree on the pages.
    let cut_off = !linked
        && xref.get::<Dict<'_>>(xref.trailer_data().pages_ref).is_none()
        && more_than_one_startxref(data.as_ref());
    if cut_off {
        warn!("the newest xref section has no Prev and the page tree is unreachable; rebuilding the xref table");
        xref.repair();
    }
    Ok((xref, cut_off))
}

/// PdfCraft patch: (hayro-syntax (45)) whether `data` holds an earlier `startxref` than its last.
fn more_than_one_startxref(data: &[u8]) -> bool {
    let needle = b"startxref";
    findr_needle(data, needle)
        .and_then(|last| data.get(..last))
        .is_some_and(|before| crate::util::find_needle(before, needle).is_some())
}

/// Try to manually parse the PDF to build an xref table and trailer dictionary.
pub(crate) fn fallback_controlled(data: PdfData, password: &[u8], limits: DecodeLimits, control: Option<crate::cancel::Control>) -> Result<XRef, XRefError> {
    crate::cancel::check(control.as_ref()).ok_or(XRefError::Unknown)?;
    warn!("xref table was invalid, trying to manually build xref table");
    let (map, xref_input) = fallback_xref_map(&data, password, limits, control.clone());

    if let Some(xref_input) = xref_input {
        warn!("rebuild xref table with {} entries", map.xref_map.len());

        XRef::new(data.clone(), map, xref_input, password, limits, control)
    } else {
        warn!("couldn't find trailer dictionary, failed to rebuild xref table");

        Err(XRefError::Unknown)
    }
}

/// PdfCraft patch: an `N G obj` header for the repair scan, taking a generation number that
/// cannot be read as 0.
///
/// A generation number is at most 65,535 (ISO 32000-2 §7.5.4), so `3 18446744073709551616 obj` is
/// malformed and [`ObjectIdentifier::read`] is right to refuse it everywhere else. This scan runs
/// only when a file's cross-reference table is unusable and its objects are being recovered by
/// reading the file, where refusing the header drops the object and whatever it holds (#5580).
/// Before #427 the digits wrapped, and 2^64 wrapped to exactly 0, which is the only reason such a
/// file used to open.
///
/// Only here: reading numbers anywhere else is unchanged.
fn read_object_header<'a>(r: &mut Reader<'a>, ctx: &ReaderContext<'a>) -> Option<ObjectIdentifier> {
    let mut strict = r.clone();
    if let Some(obj_id) = strict.read::<ObjectIdentifier>(ctx) {
        *r = strict;
        return Some(obj_id);
    }
    // On a clone as well, so a header that isn't one leaves `r` where it was for the caller.
    let mut lenient = r.clone();
    let obj_number = lenient.read_without_context::<i32>()?;
    lenient.skip_white_spaces_and_comments();
    // Any number at all in the generation position, including one no generation may be.
    lenient.skip::<Number>(false)?;
    lenient.skip_white_spaces_and_comments();
    lenient.forward_tag(b"obj")?;
    *r = lenient;
    Some(ObjectIdentifier::new(obj_number, 0))
}

/// PdfCraft patch: the body of the object at `offset` whose `N G obj` header cannot be read
/// strictly, for a table rebuilt by scanning the file (#5580). The steps are
/// `IndirectObject::read`'s, with [`read_object_header`] in place of the strict identifier.
fn read_repaired_body<'a, T>(
    data: &'a [u8],
    offset: usize,
    id: ObjectIdentifier,
    ctx: &ReaderContext<'a>,
    chain: Chain,
) -> Option<T>
where
    T: ObjectLike<'a>,
{
    let mut r = Reader::new(data);
    r.jump(offset);
    // The number is what identifies the object; the generation is what could not be read.
    if read_object_header(&mut r, ctx)?.obj_number != id.obj_number {
        return None;
    }
    let mut ctx = ctx.clone();
    chain.enter(&mut ctx, id)?;
    r.skip_white_spaces_and_comments();
    r.read_with_context::<T>(&ctx)
}

fn fallback_xref_map<'a>(data: &'a PdfData, password: &[u8], limits: DecodeLimits, control: Option<crate::cancel::Control>) -> (MapRepr, Option<XRefInput<'a>>) {
    fallback_xref_map_inner(data, ReaderContext::dummy_with_control(limits, control), true, password)
}


fn fallback_xref_map_inner<'a>(
    data: &'a PdfData,
    mut dummy_ctx: ReaderContext<'a>,
    recurse: bool,
    password: &[u8],
) -> (MapRepr, Option<XRefInput<'a>>) {
    let mut xref_map = FxHashMap::default();
    // PdfCraft patch: the generation-0 keys below that stand in for a header with another
    // generation, so a later header can replace one while a real `N 0 obj` is never displaced
    // (noted in review of #5580).
    let mut aliases: rustc_hash::FxHashSet<ObjectIdentifier> = rustc_hash::FxHashSet::default();
    let mut trailer_dicts = vec![];
    let mut root_ref = None;
    let max_entries = dummy_ctx.decode_limits().max_xref_entries();
    let mut entries_left_out = false;

    let mut r= Reader::new(data.as_ref());
    r.set_control(dummy_ctx.control().cloned());

    let mut last_obj_num = None;

    'scan: loop {
        if crate::cancel::check(dummy_ctx.control()).is_none() {
            return (MapRepr::rebuilt(XrefMap::default(), false), None);
        }
        let cur_pos = r.offset();

        let mut old_r = r.clone();

        // First try to check if we have an object identifier.
        if r.peek_byte().is_some_and(|b: u8| b.is_ascii_digit()) {
            if let Some(obj_id) = read_object_header(&mut r, &dummy_ctx) {
                let mut cloned = r.clone();
                // Check that the object following it is actually valid before inserting it.
                cloned.skip_white_spaces_and_comments();
                if cloned.skip::<Object<'_>>(false).is_none() {
                    // Not an object: the scan goes on after the header.
                } else if !insert_entry_if_room(&mut xref_map, obj_id, EntryType::Normal(cur_pos), max_entries) {
                    // Craft patch: the dictionary that follows is of an object the table does not
                    // have, so it is neither the catalog nor an object stream of the one before.
                    entries_left_out = true;
                    last_obj_num = None;
                } else {
                    // PdfCraft patch: also reachable by object number alone, so a reference that
                    // names a different generation than the header still finds it. A rebuilt
                    // table has no revision history to tell two generations apart, and a file
                    // that needs rebuilding references everything as `N 0 R` whatever its headers
                    // say: `poppler-85140-0.pdf` has one page whose header reads
                    // `3 18446744073709551616 obj` with a page tree pointing at `3 0 R`, so the
                    // page was lost and the file did not open at all (#5580).
                    let by_number = ObjectIdentifier::new(obj_id.obj_number, 0);
                    if obj_id.gen_number == 0 {
                        // A real `N 0 obj`: it owns the key from here on, and the last one wins
                        // as every other entry does.
                        aliases.remove(&by_number);
                    } else if !xref_map.contains_key(&by_number) || aliases.contains(&by_number) {
                        // Stand in for it, and let a later header for the same number replace the
                        // stand-in -- the exact key moves on, so an alias left behind would send
                        // `N 0 R` to a body the exact key no longer names (noted in review).
                        if insert_entry_if_room(&mut xref_map, by_number, EntryType::Normal(cur_pos), max_entries) {
                            aliases.insert(by_number);
                        } else {
                            entries_left_out = true;
                        }
                    }
                    last_obj_num = Some(obj_id);
                    dummy_ctx.set_obj_number(obj_id);
                }
            } else {
                // There must be a white space before the next object number.
                r.forward_while(|b| !is_white_space_character(b));
            }
        } else {
            // Then, try to check whether we have a dictionary, in particular a trailer
            // dictionary.
            let mut probe_reader = r.clone();
            if r.peek_bytes(2).is_some_and(|b| b == b"<<")
                && let Some(probe) =
                    { probe_dict(&mut probe_reader, &dummy_ctx, Some(b"<<"), b">>") }
            {
                r = probe_reader;
                if probe.has_root || probe.has_type {
                    let mut dict_reader = Reader::new(probe.data);
                    if let Some(dict) = dict_reader.read_with_context::<Dict<'_>>(&dummy_ctx) {
                        if probe.has_root && dict.contains_key(ROOT) {
                            trailer_dicts.push(dict.clone());
                        }

                        if dict
                            .get::<Name<'_>>(TYPE)
                            .is_some_and(|n| n.as_str() == "Catalog")
                        {
                            root_ref = last_obj_num.or(root_ref);
                        }

                        if let Some(last_obj_num) = last_obj_num
                            && let Some(stream) = old_r.read::<Stream<'_>>(&dummy_ctx)
                            && dict.get::<Name<'_>>(TYPE).as_deref() == Some(b"ObjStm")
                            && let Some(data) = stream.decoded().ok()
                            && let Some(obj_stream) = ObjectStream::new(stream, &data, &dummy_ctx)
                        {
                            for (idx, (obj_num, _)) in obj_stream.offsets.iter().enumerate() {
                                if crate::cancel::check(dummy_ctx.control()).is_none() {
                                    continue 'scan;
                                }
                                let id = ObjectIdentifier::new(*obj_num as i32, 0);
                                // If we already found an entry for that object number that was not
                                // inside an object stream. Somewhat arbitrary and maybe
                                // we can do better, but that seems to work for the current
                                // set of tests.
                                if xref_map
                                    .get(&id)
                                    .is_none_or(|e| !matches!(e, &EntryType::Normal(_)))
                                {
                                    let entry = EntryType::ObjStream(last_obj_num.obj_number as u32, idx as u32);
                                    // Craft patch: a later member can replace an object that is
                                    // there, also when the table is full.
                                    if !insert_entry_if_room(&mut xref_map, id, entry, max_entries) {
                                        entries_left_out = true;
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                // We can skip everything until the next white space character,
                // as there cannot possibly be any new dictionary/object identifier
                // until then.
                let old_pos = r.offset;
                r.forward_while(|b| !is_white_space_character(b));
                if r.offset == old_pos {
                    r.read_byte();
                }
            }
        }

        if r.at_end() {
            break;
        }
    }

    if entries_left_out {
        warn!("the file has more objects than the limit of {max_entries}; the rest read as missing");
    }

    // Try to choose the right trailer dict by doing basic validation.
    let mut trailer_dict = None;

    for dict in trailer_dicts {
        if let Some(root_id) = dict.get_raw::<Dict<'_>>(ROOT) {
            let check = |dict: &Dict<'_>| -> bool { dict.contains_key(PAGES) };

            match root_id {
                MaybeRef::Ref(r) => match xref_map.get(&r.into()) {
                    Some(EntryType::Normal(offset)) => {
                        let mut reader = Reader::new(&data.as_ref()[*offset..]);

                        if let Some(obj) =
                            reader.read_with_context::<IndirectObject<Dict<'_>>>(&dummy_ctx)
                            && {
                                let obj = obj.get();
                                check(&obj)
                            }
                        {
                            trailer_dict = Some(dict);
                        }
                    }
                    Some(EntryType::ObjStream(obj_num, idx)) => {
                        if let Some(EntryType::Normal(offset)) =
                            xref_map.get(&ObjectIdentifier::new(*obj_num as i32, 0))
                        {
                            let mut reader = Reader::new(&data.as_ref()[*offset..]);

                            if let Some(stream) =
                                reader.read_with_context::<IndirectObject<Stream<'_>>>(&dummy_ctx)
                                && {
                                    let stream = stream.get();
                                    if let Some(data) = stream.decoded().ok()
                                        && let Some(object_stream) =
                                            ObjectStream::new(stream, &data, &dummy_ctx)
                                        && let Some(obj) = object_stream.get::<Dict<'_>>(*idx)
                                    {
                                        check(&obj)
                                    } else {
                                        false
                                    }
                                }
                            {
                                trailer_dict = Some(dict);
                            }
                        }
                    }
                    _ => {}
                },
                MaybeRef::NotRef(d) => {
                    if check(&d) {
                        trailer_dict = Some(dict);
                    }
                }
            }
        }
    }

    let has_encryption = trailer_dict
        .as_ref()
        .is_some_and(|t| t.contains_key(ENCRYPT));

    if has_encryption && recurse {
        // The problem is that in this case, we have used a dummy reader context which does not have
        // a decryptor. Therefore, we were unable to decrypt any of the object streams and missed
        // all objects that are inside of such a stream. Therefore, we need to redo the process
        // using a `ReaderContext` that does have the ability to decrypt.
        if let Ok(xref) = XRef::new(
            data.clone(),
            MapRepr::rebuilt(xref_map.clone(), entries_left_out),
            XRefInput::TrailerDictData(trailer_dict.as_ref().map(|d| d.data()).unwrap()),
            password,
            dummy_ctx.decode_limits(),
            dummy_ctx.control().cloned(),
        ) {
            let ctx = ReaderContext::new(&xref, false);
            let (patched_map, _) = fallback_xref_map_inner(data, ctx, false, password);
            xref_map = patched_map.xref_map;
            entries_left_out = patched_map.entries_left_out;
        }
    }

    let input = trailer_dict.map(|d| XRefInput::TrailerDictData(d.data())).or(root_ref.map(XRefInput::RootRef));
    (MapRepr::rebuilt(xref_map, entries_left_out), input)
}

const DUMMY_XREF: XRef = XRef(Inner::Dummy);

/// An xref table.
#[derive(Debug, Clone)]
pub struct XRef(Inner);

impl XRef {
    // PdfCraft patch: keep the bounded dictionary-index cache local to this PDF.
    pub(crate) fn with_dict_cache<T>(&self, f: impl FnOnce(&mut DictCache) -> T) -> Option<T> {
        let Inner::Some(repr) = &self.0 else {
            return None;
        };
        #[cfg(feature = "std")]
        let mut cache = repr
            .dict_cache
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        #[cfg(not(feature = "std"))]
        let mut cache = repr.dict_cache.try_borrow_mut().ok()?;
        Some(f(&mut cache))
    }

    fn new(data: PdfData, map: MapRepr, input: XRefInput<'_>, password: &[u8], limits: DecodeLimits, control: Option<crate::cancel::Control>) -> Result<Self, XRefError> {
        crate::cancel::check(control.as_ref()).ok_or(XRefError::Unknown)?;
        // This is a bit hacky, but the problem is we can't read the resolved trailer dictionary
        // before we actually created the xref struct. So we first create it using dummy data
        // and then populate the data.
        let trailer_data = TrailerData::dummy();

        let mut xref = Self(Inner::Some(Arc::new(SomeRepr {
            data: Arc::new(Data::new(data)),
            map: Arc::new(RwLock::new(map)),
            decryptor: Arc::new(Decryptor::None),
            has_ocgs: false,
            metadata: Arc::new(Metadata::default()),
            trailer_data,
            password: password.to_vec(),
            limits,
            control,
            dict_cache: Arc::new(Mutex::new(DictCache::default())),
        })));

        // We read the trailer twice, once to determine the encryption used and then a second
        // time to resolve the catalog dictionary, etc. This allows us to support catalog dictionaries
        // that are stored in an encrypted object stream.

        let decryptor = {
            match input {
                XRefInput::TrailerDictData(trailer_dict_data) => {
                    let mut r = Reader::new(trailer_dict_data);

                    let trailer_dict = r
                        .read_with_context::<Dict<'_>>(&ReaderContext::new(&xref, false))
                        .ok_or(XRefError::Unknown)?;

                    get_decryptor(&trailer_dict, password, &xref)?
                }
                XRefInput::RootRef(_) => Decryptor::None,
            }
        };

        match &mut xref.0 {
            Inner::Dummy => unreachable!(),
            Inner::Some(r) => {
                let mutable = Arc::make_mut(r);
                mutable.decryptor = Arc::new(decryptor.clone());
            }
        }

        let (trailer_data, has_ocgs, metadata) = match input {
            XRefInput::TrailerDictData(trailer_dict_data) => {
                let mut r = Reader::new(trailer_dict_data);

                let trailer_dict = r
                    .read_with_context::<Dict<'_>>(&ReaderContext::new(&xref, false))
                    .ok_or(XRefError::Unknown)?;

                let root_ref = trailer_dict.get_ref(ROOT).ok_or(XRefError::Unknown)?;
                let root = trailer_dict
                    .get::<Dict<'_>>(ROOT)
                    .ok_or(XRefError::Unknown)?;
                let metadata = trailer_dict
                    .get::<Dict<'_>>(INFO)
                    .map(|d| parse_metadata(&d))
                    .unwrap_or_default();
                let pages_ref = root.get_ref(PAGES).ok_or(XRefError::Unknown)?;
                let has_ocgs = root.get::<Dict<'_>>(OCPROPERTIES).is_some();
                let version = root
                    .get::<Name<'_>>(VERSION)
                    .and_then(|v| PdfVersion::from_bytes(v.deref()));

                let td = TrailerData {
                    pages_ref: pages_ref.into(),
                    root_ref: root_ref.into(),
                    info_ref: trailer_dict.get_ref(INFO).map(Into::into),
                    encrypted: trailer_dict.contains_key(ENCRYPT),
                    version,
                };

                (td, has_ocgs, metadata)
            }
            XRefInput::RootRef(root_ref) => {
                let root = xref.get::<Dict<'_>>(root_ref).ok_or(XRefError::Unknown)?;
                let pages_ref = root.get_ref(PAGES).ok_or(XRefError::Unknown)?;

                let td = TrailerData {
                    pages_ref: pages_ref.into(),
                    root_ref,
                    info_ref: None,
                    encrypted: false,
                    version: None,
                };

                (td, false, Metadata::default())
            }
        };

        match &mut xref.0 {
            Inner::Dummy => unreachable!(),
            Inner::Some(r) => {
                let mutable = Arc::make_mut(r);
                mutable.trailer_data = trailer_data;
                mutable.decryptor = Arc::new(decryptor);
                mutable.has_ocgs = has_ocgs;
                mutable.metadata = Arc::new(metadata);
            }
        }

        Ok(xref)
    }

    pub(crate) fn dummy() -> &'static Self {
        &DUMMY_XREF
    }

    /// Craft patch: the decode limits of this table's document, as
    /// [`Pdf::decode_limits`](crate::Pdf::decode_limits) returns them.
    pub fn decode_limits(&self) -> DecodeLimits {
        match &self.0 {
            Inner::Dummy => DecodeLimits::default(),
            Inner::Some(repr) => repr.limits,
        }
    }

    pub(crate) fn control(&self) -> Option<&crate::cancel::Control> {
        match &self.0 {
            Inner::Dummy => None,
            Inner::Some(repr) => repr.control.as_ref().filter(|c| c.active()),
        }
    }

    pub(crate) fn len(&self) -> usize {
        match &self.0 {
            Inner::Dummy => 0,
            Inner::Some(r) => r.map.get().xref_map.len(),
        }
    }

    pub(crate) fn trailer_data(&self) -> &TrailerData {
        match &self.0 {
            Inner::Dummy => unreachable!(),
            Inner::Some(r) => &r.trailer_data,
        }
    }

    pub(crate) fn metadata(&self) -> &Metadata {
        match &self.0 {
            Inner::Dummy => unreachable!(),
            Inner::Some(r) => &r.metadata,
        }
    }

    /// Return the object ID of the root dictionary.
    pub fn root_id(&self) -> ObjectIdentifier {
        self.trailer_data().root_ref
    }

    /// Return the document information dictionary reference from the resolved trailer, if any.
    pub fn info_id(&self) -> Option<ObjectIdentifier> {
        self.trailer_data().info_ref
    }

    /// Whether the resolved trailer has an `/Encrypt` entry.
    pub fn is_encrypted(&self) -> bool {
        self.trailer_data().encrypted
    }

    /// Whether the PDF has optional content groups.
    pub fn has_optional_content_groups(&self) -> bool {
        match &self.0 {
            Inner::Dummy => false,
            Inner::Some(r) => r.has_ocgs,
        }
    }

    pub(crate) fn bounded_direct_objects(
        &self,
        max_entries: usize,
        max_bytes: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Vec<(ObjectIdentifier, Object<'_>)>> {
        let Inner::Some(repr) = &self.0 else { return None };
        let data = repr.data.get().as_ref();
        if data.len() > max_bytes || self.is_encrypted() || cancelled() {
            return None;
        }
        let mut entries = {
            let map = repr.map.get();
            if map.repaired || map.xref_map.len() > max_entries {
                return None;
            }
            let mut entries = Vec::with_capacity(map.xref_map.len());
            for (&id, entry) in &map.xref_map {
                let EntryType::Normal(offset) = *entry else { return None };
                entries.push((offset, id));
            }
            entries
        };
        let end = find_last_xref_pos_controlled(data, None)?;
        complete_direct_snapshot_tail(data, end, max_entries, &cancelled)?;
        let object_data = data.get(..end)?;
        // Disjoint spans bound parse work and prevent a damaged stream from consuming the next
        // indexed object. A gap containing another object also makes this proof ineligible.
        entries.sort_unstable_by_key(|&(offset, _)| offset);
        let mut prefix = Reader::new(object_data.get(..entries.first()?.0)?);
        prefix.skip_white_spaces_and_comments();
        if !prefix.at_end() {
            return None;
        }
        let mut objects = Vec::with_capacity(entries.len());
        for (i, &(offset, id)) in entries.iter().enumerate() {
            if cancelled() || !starts_after_line_end(data, offset) {
                return None;
            }
            let next = entries.get(i + 1).map_or(end, |&(next, _)| next);
            let span = object_data.get(offset..next)?;
            objects.push((id, direct_object_in_span(span, id)?));
        }
        (!cancelled()).then_some(objects)
    }

    pub(crate) fn objects(&self) -> impl IntoIterator<Item = Object<'_>> + '_ {
        match &self.0 {
            Inner::Dummy => unimplemented!(),
            Inner::Some(r) => {
                let locked = r.map.get();
                let control = self.control();
                let mut elements = locked
                    .xref_map
                    .iter()
                    .map_while(|(id, e)| {
                        crate::cancel::check(control)?;
                        let offset = match e {
                            EntryType::Normal(o) => (*o, 0),
                            EntryType::ObjStream(id, index) => {
                                if let Some(EntryType::Normal(offset)) =
                                    locked.xref_map.get(&ObjectIdentifier::new(*id as i32, 0))
                                {
                                    (*offset, *index)
                                } else {
                                    (usize::MAX, 0)
                                }
                            }
                        };

                        Some((*id, offset))
                    })
                    .collect::<Vec<_>>();

                // Try to yield in the order the objects appeared in the
                // PDF.
                if let Some(control) = control {
                    let mut sorted = alloc::collections::BTreeMap::new();
                    for (order, (id, offset)) in elements.drain(..).enumerate() {
                        if control.check().is_none() {
                            break;
                        }
                        sorted.insert((offset, order), (id, offset));
                    }
                    elements.extend(sorted.into_values().map_while(|entry| control.check().map(|_| entry)));
                } else {
                    elements.sort_by(|e1, e2| e1.1.cmp(&e2.1));
                }
                // PdfCraft patch: one object per location. A rebuilt table can hold two keys for
                // one object -- its own generation and the generation-0 stand-in (#5580) -- and
                // enumeration yielded the object once for each, so a document recovered by
                // `Pages::new_brute_force` reported the page twice (noted in review). Both keys
                // stay for lookups; only this walk is deduplicated. The object number is part of
                // the key: an object stream at (offset, 0) and its first member, also
                // (offset, 0), are two objects.
                elements.dedup_by(|a, b| a.1 == b.1 && a.0.obj_number == b.0.obj_number);
                let mut iter = elements.into_iter();

                iter::from_fn(move || {
                    for next in iter.by_ref() {
                        crate::cancel::check(control)?;
                        // PdfCraft patch: (hayro-syntax (33)) an object that only refers to another
                        // isn't one of its own: followed, that one came out once more for each.
                        if let Some(Fetched::Object(obj)) =
                            self.fetch(next.0, &ReaderContext::new(self, false), Chain::Recorded)
                        {
                            return Some(obj);
                        } else {
                            // Skip invalid objects.
                            continue;
                        }
                    }

                    None
                })
            }
        }
    }

    pub(crate) fn repair(&self) {
        let Inner::Some(r) = &self.0 else {
            return;
        };

        // All callers release read guards before following references/repairing.
        // Fallback reconstruction uses its own dummy/temporary xref, never this
        // locked map. Serialize the one repair and let concurrent readers wait.
        let mut locked = r.map.put();
        if locked.repaired {
            return;
        }
        // Set first so an unwinding fallback cannot trigger a reparse storm.
        // Assignment below publishes a complete replacement atomically.
        locked.repaired = true;
        if crate::cancel::check(self.control()).is_none() {
            return;
        }
        let (map, _) = fallback_xref_map(r.data.get(), &r.password, r.limits, self.control().cloned());
        *locked = map;
    }

    /// Craft patch: whether the table was rebuilt without some of the file's objects, as
    /// [`Pdf::objects_left_out_at_limit`](crate::Pdf::objects_left_out_at_limit) tells.
    pub(crate) fn entries_left_out(&self) -> bool {
        match &self.0 {
            Inner::Dummy => false,
            Inner::Some(r) => r.map.get().entries_left_out,
        }
    }

    /// PdfCraft patch: (hayro-syntax (43)) whether objects read through this table are
    /// decrypted.
    pub(crate) fn has_decryptor(&self) -> bool {
        match &self.0 {
            Inner::Dummy => false,
            Inner::Some(r) => !matches!(r.decryptor.as_ref(), Decryptor::None),
        }
    }

    #[inline]
    pub(crate) fn needs_decryption(&self, ctx: &ReaderContext<'_>) -> bool {
        match &self.0 {
            Inner::Dummy => false,
            Inner::Some(r) => {
                if matches!(r.decryptor.as_ref(), Decryptor::None) {
                    false
                } else {
                    !ctx.in_content_stream() && !ctx.in_object_stream()
                }
            }
        }
    }

    #[inline]
    pub(crate) fn decrypt(
        &self,
        id: ObjectIdentifier,
        data: &[u8],
        target: DecryptionTarget<'_>,
    ) -> Option<Vec<u8>> {
        match &self.0 {
            Inner::Dummy => Some(data.to_vec()),
            Inner::Some(r) => r.decryptor.decrypt(id, data, target),
        }
    }

    /// Return the object with the given identifier.
    #[allow(private_bounds)]
    pub fn get<'a, T>(&'a self, id: ObjectIdentifier) -> Option<T>
    where
        T: ObjectLike<'a>,
    {
        let ctx = ReaderContext::new(self, false);
        self.get_with(id, &ctx)
    }

    /// Return the object with the given identifier.
    ///
    /// PdfCraft patch: (hayro-syntax (33)) an object that holds only a reference stands for what
    /// that names. Read as a number it was the reference's own object number, and as anything else
    /// it was lost. This is a loop, so a long chain takes no stack.
    #[allow(private_bounds)]
    pub(crate) fn get_with<'a, T>(
        &'a self,
        id: ObjectIdentifier,
        ctx: &ReaderContext<'a>,
    ) -> Option<T>
    where
        T: ObjectLike<'a>,
    {
        self.get_in_chain(id, ctx, Chain::Recorded)
    }

    /// Craft patch (shared resources): [`Self::get_with`], with `chain` for the object that `id`
    /// leads to.
    pub(crate) fn get_in_chain<'a, T>(
        &'a self,
        id: ObjectIdentifier,
        ctx: &ReaderContext<'a>,
        chain: Chain,
    ) -> Option<T>
    where
        T: ObjectLike<'a>,
    {
        crate::cancel::check(ctx.control())?;
        let mut id = id;
        for _ in 0..=MAX_REFERENCE_HOPS {
            match self.fetch::<T>(id, ctx, chain)? {
                Fetched::Object(object) => return Some(object),
                Fetched::Reference(next) => id = next,
            }
        }
        warn!("references lead on past the limit, or in a cycle: {id:?}");

        None
    }

    /// PdfCraft patch: (hayro-syntax (33)) the object stream `id`. It has to be a stream stored as
    /// that object (ISO 32000-2 7.5.7), so this follows no reference: the check of where it is stored
    /// is of that object, and one reached through a reference could be a stream stored inside
    /// another.
    pub(crate) fn object_stream<'a>(
        &'a self,
        id: ObjectIdentifier,
        ctx: &ReaderContext<'a>,
    ) -> Option<Stream<'a>> {
        match self.fetch::<Stream<'a>>(id, ctx, Chain::Recorded)? {
            Fetched::Object(stream) => Some(stream),
            Fetched::Reference(_) => None,
        }
    }

    /// What is stored at the object with the given identifier.
    fn fetch<'a, T>(&'a self, id: ObjectIdentifier, ctx: &ReaderContext<'a>, chain: Chain) -> Option<Fetched<T>>
    where
        T: ObjectLike<'a>,
    {
        let Inner::Some(repr) = &self.0 else {
            return None;
        };

        let locked = repr.map.get();

        let mut r = Reader::new(repr.data.get().as_ref());

        let entry = *locked.xref_map.get(&id).or({
            // An indirect reference to an undefined object shall not be considered an error by a PDF processor; it
            // shall be treated as a reference to the null object.
            None
        })?;
        let repaired = locked.repaired;
        drop(locked);

        let mut ctx = ctx.clone();
        ctx.set_obj_number(id);
        ctx.set_in_content_stream(false);

        match entry {
            EntryType::Normal(offset) => {
                ctx.set_in_object_stream(false);
                r.jump(offset);

                if let Some(next) = held_reference(r.clone(), id) {
                    return Some(Fetched::Reference(next));
                }

                let object = match chain {
                    Chain::Recorded => r.read_with_context::<IndirectObject<T>>(&ctx),
                    Chain::Unrecorded => r.read_with_context::<UnrecordedObject<T>>(&ctx).map(|o| o.0),
                };
                if let Some(object) = object {
                    // PdfCraft patch: in a table rebuilt by scanning the file, the object number
                    // is what identifies an object. There is no revision history to tell two
                    // generations apart, the scan already files objects found in object streams
                    // under generation 0, and a malformed generation in a header would otherwise
                    // make the object unreadable through the reference that names it (#5580). A
                    // table read from the file's own xref keeps the exact match.
                    if object.id() == &id || (repaired && object.id().obj_number == id.obj_number) {
                        return Some(Fetched::Object(object.get()));
                    }
                } else {
                    // PdfCraft patch: the strict read of the header failed. In a table rebuilt by
                    // scanning the file that can be a generation number no generation may be --
                    // `3 18446744073709551616 obj` -- and refusing it loses the object the
                    // reference names (#5580). The object number still has to be the one asked
                    // for; only an unreadable generation is tolerated, and only here.
                    if repaired
                        && let Some(object) =
                            read_repaired_body::<T>(repr.data.get().as_ref(), offset, id, &ctx, chain)
                    {
                        return Some(Fetched::Object(object));
                    }
                    // There is a valid object at the offset, it's just not of the type the caller
                    // expected, which is fine.
                    if r.skip::<IndirectObject<Object<'_>>>(false).is_some() {
                        return None;
                    }
                };

                // The xref table is broken, try to repair if not already repaired.
                if repaired {
                    error!(
                        "attempt was made at repairing xref, but object {id:?} still couldn't be read"
                    );

                    None
                } else {
                    warn!("broken xref, attempting to repair");

                    self.repair();

                    // Now try reading again.
                    self.fetch::<T>(id, &ctx, chain)
                }
            }
            EntryType::ObjStream(obj_stram_gen_num, index) => {
                // Generation number is implicitly 0.
                let obj_stream_id = ObjectIdentifier::new(obj_stram_gen_num as i32, 0);

                if obj_stream_id == id {
                    warn!("cycle detected in object stream");

                    return None;
                }

                // Stream objects cannot themselves be stored in object streams
                // (PDF 7.5.7). Reject malformed chains before recursively loading
                // them, including A-in-B/B-in-A and arbitrarily deep chains.
                let read = || {
                    let stream_entry = repr.map.get().xref_map.get(&obj_stream_id).copied();
                    let Some(EntryType::Normal(stream_offset)) = stream_entry else {
                        return None;
                    };
                    // Craft patch (repaired object streams): what was read before a repair is of the
                    // copy at the offset the table had then.
                    let stored = (obj_stream_id, stream_offset);

                    let data = repr.data.get_with(stored, &ctx)?;
                    // PdfCraft patch: the offset table is parsed once per stream (see Data).
                    let offsets = repr.data.object_offsets(stored, || {
                        let _loading = repr.data.enter_loading(obj_stream_id)?;
                        let Fetched::Object(dict) = self.fetch::<Dict<'_>>(obj_stream_id, &ctx, Chain::Recorded)? else {
                            return None;
                        };
                        let num_objects = dict.get::<usize>(N)?;
                        let first_offset = dict.get::<usize>(FIRST)?;
                        read_object_stream_index(num_objects, first_offset, data, ctx.control())
                    })?;
                    Some((data, offsets))
                };
                let read = read();
                // Craft patch (repaired object streams): this read or another thread repaired the table
                // since `index` was taken from it, and the copy that was found can have another member there.
                if !repaired && repr.map.get().repaired {
                    return self.fetch::<T>(id, &ctx, chain);
                }
                let (data, offsets) = read?;
                // A later copy of this stream can have a different member at a recovered index.
                if repaired
                    && offsets
                        .get(index as usize)
                        .is_none_or(|&(number, _)| number as i32 != id.obj_number)
                {
                    return None;
                }
                let object_stream = ObjectStream::with_offsets(offsets, data, &ctx);
                if let Some(next) = object_stream.reference(index) {
                    return Some(Fetched::Reference(next));
                }
                object_stream.get(index).map(Fetched::Object)
            }
        }
    }
}

fn direct_object_in_span(span: &[u8], id: ObjectIdentifier) -> Option<Object<'_>> {
    let mut reader = Reader::new(span);
    let SnapshotInteger(object_number) = reader.read_without_context()?;
    reader.skip_white_spaces_and_comments();
    let SnapshotInteger(generation) = reader.read_without_context()?;
    reader.skip_white_spaces_and_comments();
    reader.forward_tag(b"obj")?;
    if ObjectIdentifier::new(object_number, generation) != id
        || reader.peek_byte().is_some_and(is_regular_character)
    {
        return None;
    }
    reader.skip_white_spaces_and_comments();
    let start = reader.offset();
    // A dummy context prevents stream lengths and other values from fetching or repairing the
    // live xref. Alias objects and streams without direct lengths are ineligible.
    let MaybeRef::NotRef(object) = reader.read_without_context::<MaybeRef<Object<'_>>>()? else { return None };
    let body = span.get(start..reader.offset())?;
    match &object {
        Object::Null(_) if body != b"null" => return None,
        Object::Stream(stream) => {
            let dict = stream.dict();
            if dict.contains_key(TYPE)
                && !matches!(dict.get_raw::<Name<'_>>(TYPE), Some(MaybeRef::NotRef(kind)) if !matches!(kind.as_ref(), b"XRef" | b"ObjStm"))
            {
                return None;
            }
            let MaybeRef::NotRef(SnapshotInteger(length)) = dict.get_raw(b"Length")? else {
                return None;
            };
            let before_marker = body.strip_suffix(b"endstream")?;
            let Cow::Borrowed(raw) = stream.raw_data() else { return None };
            // A missing marker can leave the reader at the end of the payload. Require a
            // separate marker after the declared bytes.
            if raw.len() != usize::try_from(length).ok()?
                || raw.as_ptr_range().end > before_marker.as_ptr_range().end
            {
                return None;
            }
        }
        _ => {}
    }
    if matches!(&object, Object::Null(_) | Object::Number(_) | Object::Boolean(_))
        && reader.peek_byte().is_some_and(is_regular_character)
    {
        return None;
    }
    reader.skip_white_spaces_and_comments();
    reader.forward_tag(b"endobj")?;
    reader.skip_white_spaces_and_comments();
    reader.at_end().then_some(object)
}

struct SnapshotInteger(i32);

impl Readable<'_> for SnapshotInteger {
    fn read(reader: &mut Reader<'_>, _: &ReaderContext<'_>) -> Option<Self> {
        let start = reader.offset();
        let value = reader.read_without_context::<i32>()?;
        let token = reader.range(start..reader.offset())?;
        let digits = token.strip_prefix(b"+").or_else(|| token.strip_prefix(b"-")).unwrap_or(token);
        (!digits.is_empty() && digits.iter().all(u8::is_ascii_digit)).then_some(Self(value))
    }
}

fn starts_after_line_end(data: &[u8], offset: usize) -> bool {
    offset.checked_sub(1).and_then(|at| data.get(at).copied()).is_some_and(is_eol_character)
}

fn snapshot_line_end(reader: &mut Reader<'_>) -> Option<()> {
    reader.forward_while(|byte| matches!(byte, b' ' | b'\t'));
    reader.forward_tag(b"\r\n").or_else(|| reader.forward_if(is_eol_character))
}

fn complete_direct_snapshot_tail(
    data: &[u8],
    offset: usize,
    mut remaining: usize,
    cancelled: &impl Fn() -> bool,
) -> Option<()> {
    if !starts_after_line_end(data, offset) {
        return None;
    }
    let mut reader = Reader::new(data.get(offset..)?);
    reader.forward_tag(b"xref")?;
    snapshot_line_end(&mut reader)?;
    reader.skip_white_spaces();
    let mut subsections = alloc::collections::BTreeMap::new();
    while let Some(SnapshotInteger(start)) = reader.read_without_context() {
        reader.forward_while_1(|byte| matches!(byte, b' ' | b'\t'))?;
        let SnapshotInteger(count) = reader.read_without_context()?;
        snapshot_line_end(&mut reader)?;
        let start = u32::try_from(start).ok()?;
        let count = u32::try_from(count).ok()?;
        let end = start + count;
        if count == 0
            || end > i32::MAX as u32 + 1
            || subsections.range(..end).next_back().is_some_and(|(_, &previous_end)| previous_end > start)
        {
            return None;
        }
        remaining = remaining.checked_sub(count as usize)?;
        subsections.insert(start, end);
        for number in start..end {
            if cancelled() {
                return None;
            }
            let row = reader.read_bytes(XREF_ENTRY_LEN)?;
            let entry = XRefEntry::read(row)?;
            if row[10] != b' '
                || row[16] != b' '
                || !matches!(row[17], b'n' | b'f')
                || !matches!(&row[18..], b" \n" | b" \r" | b"\r\n")
                || entry.gen_number > i32::from(u16::MAX)
                || (number == 0 && entry.used)
            {
                return None;
            }
        }
        reader.skip_white_spaces();
    }
    reader.forward_tag(b"trailer")?;
    reader.skip_white_spaces();
    let trailer = reader.read_without_context::<Dict<'_>>()?;
    if [PREV, XREF_STM, ENCRYPT].into_iter().any(|key| trailer.contains_key(key)) {
        return None;
    }
    reader.skip_white_spaces_and_comments();
    reader.forward_tag(b"startxref")?;
    snapshot_line_end(&mut reader)?;
    reader.skip_white_spaces();
    let SnapshotInteger(declared) = reader.read_without_context()?;
    if usize::try_from(declared).ok()? != offset {
        return None;
    }
    snapshot_line_end(&mut reader)?;
    reader.skip_white_spaces();
    reader.forward_tag(b"%%EOF")?;
    reader.skip_white_spaces();
    reader.at_end().then_some(())
}

/// An input that is passed to the xref constructor so that we can fully resolve
/// the PDF.
#[derive(Debug, Copy, Clone)]
pub(crate) enum XRefInput<'a> {
    /// This option is going to be uesd in 99.999% of the case. It contains the
    /// raw data of the trailer dictionary which is then going to be processed.
    TrailerDictData(&'a [u8]),
    /// In case the trailer dictionary could not be read (for example because
    /// it is cut-off), we just pass the object ID of the root dictionary
    /// in case we have found one, and try our best to build the PDF just
    /// with the information we have there.
    ///
    /// Note that this won't work if the document is encrypted, as we
    /// can't access the crypto dictionary.
    RootRef(ObjectIdentifier),
}

#[cfg(test)]
pub(crate) fn find_last_xref_pos(data: &[u8]) -> Option<usize> {
    find_last_xref_pos_controlled(data, None)
}

fn find_last_xref_pos_controlled(data: &[u8], control: Option<&crate::cancel::Control>) -> Option<usize> {
    let needle = b"startxref";
    let pos = if control.is_some() {
        let mut found = None;
        for i in (0..data.len().div_ceil(64 * 1024)).rev() {
            crate::cancel::check(control)?;
            let start = i * 64 * 1024;
            let end = (start + 64 * 1024 + needle.len() - 1).min(data.len());
            if let Some(at) = findr_needle(data.get(start..end)?, needle) {
                found = Some(start + at);
                break;
            }
        }
        found?
    } else {
        findr_needle(data, needle)?
    };
    let mut finder = Reader::new(data);
    finder.set_control(control.cloned());
    finder.jump(pos);
    finder.forward_tag(needle)?;
    finder.skip_white_spaces_and_comments();
    // Craft patch: the offset is read as `usize`, not `i32`: a file past 2 GiB (2147483647 bytes) has a
    // `startxref` that an `i32` refuses, and the file was then taken for damaged and rebuilt by
    // scanning all of it.
    finder.read_without_context::<usize>()
}

const STARTXREF_TAIL: usize = 4096;

/// PdfCraft patch: (hayro-syntax (43)) whether the last update of the file was cut off before its
/// own cross-reference section and trailer: the last `startxref` is not near the end of the file
/// and objects follow it. That section would supersede the older ones (ISO 32000-2 §7.5.6), so
/// the update's objects are the document; reading the older table the last `startxref` names
/// shows a revision the document model (`pdfcraft-cos`, which rebuilds such a file from its
/// object headers) does not have. A `startxref` near the end, or one followed only by other data
/// (trailing junk), is no cut-off update.
pub(crate) fn cut_off_update_follows(data: &[u8]) -> bool {
    let needle = b"startxref";
    findr_needle(data, needle).is_some_and(|pos| {
        pos < data.len().saturating_sub(STARTXREF_TAIL)
            && data
                .get(pos.saturating_add(needle.len())..)
                .is_some_and(has_object_header)
    })
}

/// PdfCraft patch: (hayro-syntax (43)) whether `data` holds an `N G obj` header: two runs of
/// digits and the keyword, separated by white space, at the start of the data or after white
/// space or `>`, the keyword ended by white space, a delimiter or the end of the data (ISO
/// 32000-2 §7.2.3, Table 2), as the document model's repair scan reads it: `1 0 obj_name` is
/// no header, and neither is one whose object number doesn't fit 32 bits (`4294967296 0 obj`),
/// which that scan skips too. One linear pass, no allocation.
fn has_object_header(data: &[u8]) -> bool {
    let digits = |from: usize| {
        data.get(from..).map_or(0, |rest| {
            rest.iter().take_while(|b| b.is_ascii_digit()).count()
        })
    };
    let spaces = |from: usize| {
        data.get(from..).map_or(0, |rest| {
            rest.iter()
                .take_while(|&&b| is_white_space_character(b))
                .count()
        })
    };
    let mut i = 0;
    while i < data.len() {
        let at_start = i
            .checked_sub(1)
            .and_then(|prev| data.get(prev))
            .is_none_or(|&b| is_white_space_character(b) || b == b'>');
        let n = if at_start { digits(i) } else { 0 };
        if n == 0 {
            i += 1;
            continue;
        }
        let mut at = i + n;
        let s1 = spaces(at);
        at += s1;
        let g = digits(at);
        at += g;
        let s2 = spaces(at);
        at += s2;
        // The object number as the model reads it, a 32-bit unsigned integer.
        let number_fits = data
            .get(i..i + n)
            .and_then(|d| core::str::from_utf8(d).ok())
            .is_some_and(|d| d.parse::<u32>().is_ok());
        if number_fits
            && s1 > 0
            && g > 0
            && s2 > 0
            && data.get(at..).is_some_and(|rest| rest.starts_with(b"obj"))
            && data.get(at + 3).is_none_or(|&b| {
                is_white_space_character(b)
                    || matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
            })
        {
            return true;
        }
        // Past the digits read: none of them starts a header.
        i += n;
    }
    false
}

/// A type of xref entry.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum EntryType {
    /// An indirect object that is at a specific offset in the original data.
    Normal(usize),
    /// An indirect object that is part of an object stream. First number indicates the object
    /// number of the _object stream_ (the generation number is always 0), the second number indicates
    /// the index in the object stream.
    ObjStream(u32, u32),
}

type XrefMap = FxHashMap<ObjectIdentifier, EntryType>;

/// PdfCraft patch: the default of [`DecodeLimits::max_xref_entries`], the PDF 32000-1 (Annex C)
/// limit on indirect objects. An xref-stream entry can be one decoded byte, so a stream at the
/// decode limit could otherwise become hundreds of millions of map entries (gigabytes of map).
pub(crate) const MAX_XREF_ENTRIES: usize = 8_388_607;

/// PdfCraft patch: insert an entry unless that would take `map` past `max_entries`
/// ([`DecodeLimits::max_xref_entries`]).
fn insert_entry(map: &mut XrefMap, id: ObjectIdentifier, entry: EntryType, max_entries: usize) -> Option<()> {
    let inserted = insert_entry_if_room(map, id, entry, max_entries);
    if !inserted {
        warn!("xref holds more than {max_entries} entries");
    }

    inserted.then_some(())
}

/// Craft patch: [`insert_entry`] without a warning, for the rebuild, which goes on after an entry
/// that has no room and warns once. Returns whether `map` has the entry.
fn insert_entry_if_room(map: &mut XrefMap, id: ObjectIdentifier, entry: EntryType, max_entries: usize) -> bool {
    if map.len() >= max_entries && !map.contains_key(&id) {
        return false;
    }
    map.insert(id, entry);

    true
}

/// Craft patch: add the entries of an older section to `map`, refusing a result past
/// `max_entries`. An object that `map` already locates keeps its newer entry.
fn merge_older_entries(map: &mut XrefMap, older: XrefMap, max_entries: usize, control: Option<&crate::cancel::Control>) -> Option<()> {
    for (id, entry) in older {
        crate::cancel::check(control)?;
        if !map.contains_key(&id) {
            insert_entry(map, id, entry, max_entries)?;
        }
    }

    Some(())
}

/// Representation of a proper xref table.
#[derive(Debug)]
struct MapRepr {
    xref_map: XrefMap,
    repaired: bool,
    /// Craft patch: the rebuild found more objects than [`DecodeLimits::max_xref_entries`].
    entries_left_out: bool,
}

impl MapRepr {
    /// The table of a file whose objects were found by reading it.
    fn rebuilt(xref_map: XrefMap, entries_left_out: bool) -> Self {
        Self { xref_map, repaired: true, entries_left_out }
    }
}

#[derive(Debug, Copy, Clone)]
pub(crate) struct TrailerData {
    pub(crate) pages_ref: ObjectIdentifier,
    pub(crate) root_ref: ObjectIdentifier,
    pub(crate) info_ref: Option<ObjectIdentifier>,
    pub(crate) encrypted: bool,
    pub(crate) version: Option<PdfVersion>,
}

impl TrailerData {
    pub(crate) fn dummy() -> Self {
        Self {
            pages_ref: ObjectIdentifier::new(0, 0),
            root_ref: ObjectIdentifier::new(0, 0),
            info_ref: None,
            encrypted: false,
            version: None,
        }
    }
}

#[derive(Debug, Clone)]
struct SomeRepr {
    dict_cache: Arc<Mutex<DictCache>>,
    data: Arc<Data>,
    map: Arc<RwLock<MapRepr>>,
    metadata: Arc<Metadata>,
    decryptor: Arc<Decryptor>,
    has_ocgs: bool,
    password: Vec<u8>,
    limits: DecodeLimits,
    control: Option<crate::cancel::Control>,
    trailer_data: TrailerData,
}

#[derive(Debug, Clone)]
enum Inner {
    /// A dummy xref table that doesn't have any entries.
    Dummy,
    /// A proper xref table.
    Some(Arc<SomeRepr>),
}

#[derive(Debug)]
struct XRefEntry {
    offset: usize,
    gen_number: i32,
    used: bool,
}

impl XRefEntry {
    pub(crate) fn read(data: &[u8]) -> Option<Self> {
        #[inline(always)]
        fn parse_u32(data: &[u8]) -> Option<u32> {
            let mut accum = 0_u32;

            for byte in data {
                accum = accum.checked_mul(10)?;

                match *byte {
                    b'0'..=b'9' => accum = accum.checked_add((*byte - b'0') as u32)?,
                    _ => return None,
                }
            }

            Some(accum)
        }

        let offset = parse_u32(&data[0..10])? as usize;
        let gen_number = i32::try_from(parse_u32(&data[11..16])?).ok()?;

        let used = data[17] == b'n';

        Some(Self {
            offset,
            gen_number,
            used,
        })
    }
}

#[cfg(test)]
fn populate_xref_impl<'a>(data: &'a [u8], pos: usize, xref_map: &mut XrefMap, limits: DecodeLimits) -> Option<&'a [u8]> {
    populate_xref_controlled(data, pos, xref_map, limits, None)
}

/// Read the section at `pos` and every section it leads to into `xref_map`, and return the trailer
/// dictionary of the one at `pos`.
///
/// Craft patch: a loop from the newest section to the oldest. The stack does not grow with the
/// number of sections, which a caller can raise ([`DecodeLimits::with_max_xref_sections`]), and
/// only one section's entries are held beside `xref_map`.
fn populate_xref_controlled<'a>(data: &'a [u8], pos: usize, xref_map: &mut XrefMap, limits: DecodeLimits, control: Option<crate::cancel::Control>) -> Option<&'a [u8]> {
    let mut visited = BTreeSet::new();
    let mut newest_trailer = None;
    let mut pending = vec![pos];

    while let Some(pos) = pending.pop() {
        crate::cancel::check(control.as_ref())?;
        if !visited.insert(pos) {
            warn!("circular xref PREV chain detected at offset {}", pos);

            return None;
        }

        if visited.len() > limits.max_xref_sections() {
            warn!("xref PREV chain has more than {} sections", limits.max_xref_sections());

            return None;
        }

        let section = read_xref_section(data, pos, limits, control.clone())?;
        merge_older_entries(xref_map, section.own, limits.max_xref_entries(), control.as_ref())?;
        newest_trailer.get_or_insert(section.trailer);

        // In hybrid files, entries in `XRefStm` have a higher priority than those of `Prev`, so that
        // stream is read first.
        pending.extend(section.prev);
        pending.extend(section.xref_stm);
    }

    newest_trailer
}

/// The offset of the previous xref section (`Prev`).
// PdfCraft patch: (PdfCraft #2400) some writers give `Prev` as a reference `N G R`. When this
// section's own entries (`own`) place that object and it holds an offset (iText's
// `indirectPrev.pdf`), that is the offset; otherwise its object number is (tiff2pdf, in JHOVE's
// PDF-HUL-157 files), as other readers take it.
fn prev_offset(data: &[u8], trailer: &Dict<'_>, own: &XrefMap) -> Option<usize> {
    // Craft patch: as for `startxref`, an offset past 2 GiB is an offset (`i64`, then `usize`).
    if let Some(prev) = trailer.get::<i64>(PREV) {
        return usize::try_from(prev).ok();
    }

    let r = trailer.get_ref(PREV)?;
    let id = ObjectIdentifier::new(r.obj_number, r.gen_number);
    let held = match own.get(&id) {
        Some(EntryType::Normal(at)) => {
            let mut reader = Reader::new(data);
            reader.jump(*at);
            reader
                .read_with_context::<IndirectObject<i64>>(&ReaderContext::dummy_with_control(trailer.ctx().decode_limits(), trailer.ctx().control().cloned()))
                .filter(|o| o.id() == &id)
                .map(|o| o.get())
                .filter(|p| *p >= 0)
        }
        _ => None,
    };

    usize::try_from(held.unwrap_or(i64::from(r.obj_number))).ok()
}

/// The default of [`DecodeLimits::max_xref_sections`].
pub(crate) const MAX_XREF_SECTIONS: usize = 256;

/// Craft patch: one cross-reference section, and where the sections it names start.
struct XrefSection<'a> {
    own: XrefMap,
    /// The older section (`Prev`).
    prev: Option<usize>,
    /// The cross-reference stream of a hybrid file (`XRefStm`).
    xref_stm: Option<usize>,
    /// The bytes of the trailer dictionary.
    trailer: &'a [u8],
}

fn read_xref_section<'a>(data: &'a [u8], pos: usize, limits: DecodeLimits, control: Option<crate::cancel::Control>) -> Option<XrefSection<'a>> {
    let mut reader = Reader::new(data);
    reader.set_control(control);
    reader.jump(pos);
    // In case the position points to before the object number of a xref stream.
    reader.skip_white_spaces_and_comments();

    if reader.clone().read_without_context::<ObjectIdentifier>().is_some() {
        read_xref_stream_section(data, &mut reader, limits)
    } else {
        read_xref_table_section(data, &mut reader, limits)
    }
}

pub(super) struct SubsectionHeader {
    pub(super) start: u32,
    pub(super) num_entries: u32,
}

impl Readable<'_> for SubsectionHeader {
    fn read(r: &mut Reader<'_>, _: &ReaderContext<'_>) -> Option<Self> {
        r.skip_white_spaces();
        let start = r.read_without_context::<u32>()?;
        r.skip_white_spaces();
        let num_entries = r.read_without_context::<u32>()?;
        r.skip_white_spaces();

        Some(Self { start, num_entries })
    }
}

/// Read the section of a classic xref table.
fn read_xref_table_section<'a>(data: &'a [u8], reader: &mut Reader<'a>, limits: DecodeLimits) -> Option<XrefSection<'a>> {
    let trailer = {
        let mut reader = reader.clone();
        let ctx = ReaderContext::dummy_with_control(limits, reader.control().cloned());
        read_xref_table_trailer(&mut reader, &ctx)?
    };

    reader.skip_white_spaces();
    reader.forward_tag(b"xref")?;
    reader.skip_white_spaces();

    let mut max_obj = 0;
    // PdfCraft patch: (PdfCraft #2400) this section's entries are read first, for `prev_offset`.
    let mut own = XrefMap::default();

    while let Some(header) = reader.read_without_context::<SubsectionHeader>() {
        reader.skip_white_spaces();

        let start = header.start;
        let end = start.checked_add(header.num_entries)?;

        for obj_number in start..end {
            max_obj = max(max_obj, obj_number);
            let bytes = reader.read_bytes(XREF_ENTRY_LEN)?;
            let entry = XRefEntry::read(bytes)?;

            // Specification says we should ignore any object number > SIZE, but probably
            // not important?
            if entry.used {
                insert_entry(
                    &mut own,
                    ObjectIdentifier::new(obj_number as i32, entry.gen_number),
                    EntryType::Normal(entry.offset),
                    limits.max_xref_entries(),
                )?;
            }
        }
    }

    let prev = prev_offset(data, &trailer, &own);

    Some(XrefSection { own, prev, xref_stm: xref_stm_offset(&trailer), trailer: trailer.data() })
}

/// The offset of a hybrid file's cross-reference stream (`/XRefStm`). It is read as `i64`, as
/// `startxref` and `/Prev` are, so an offset past 2 GiB is read and not skipped. A negative or too
/// large one is `usize::MAX`: no section is there, and reading it fails as an out-of-range offset does.
fn xref_stm_offset(trailer: &Dict<'_>) -> Option<usize> {
    trailer.get::<i64>(XREF_STM).map(|offset| usize::try_from(offset).unwrap_or(usize::MAX))
}

/// Read the section of a cross-reference stream.
fn read_xref_stream_section<'a>(data: &'a [u8], reader: &mut Reader<'a>, limits: DecodeLimits) -> Option<XrefSection<'a>> {
    let ctx = ReaderContext::dummy_with_control(limits, reader.control().cloned());
    let stream = reader.read_with_context::<IndirectObject<Stream<'_>>>(&ctx)?.get();

    let size = stream.dict().get::<u32>(SIZE)?;

    let [f1_len, f2_len, f3_len] = stream.dict().get::<[u8; 3]>(W)?;

    // PdfCraft patch: the type field may be wider than one byte (upstream behaviour); bound it.
    if f1_len > size_of::<u64>() as u8 || f2_len > size_of::<u64>() as u8 {
        error!("xref field length is larger than the allowed limit");

        return None;
    }

    let xref_data = stream.decoded().ok()?;
    // PdfCraft patch: (PdfCraft #2400) this section's entries are read first, for `prev_offset`.
    let mut own = XrefMap::default();
    let mut xref_reader = Reader::new(xref_data.as_ref());
    xref_reader.set_control(reader.control().cloned());

    if let Some(arr) = stream.dict().get::<Array<'_>>(INDEX) {
        let iter = arr.iter::<(u32, u32)>();

        for (start, num_elements) in iter {
            xref_stream_subsection(
                &mut xref_reader,
                start,
                num_elements,
                f1_len,
                f2_len,
                f3_len,
                &mut own,
                limits.max_xref_entries(),
            )?;
        }
    } else {
        xref_stream_subsection(&mut xref_reader, 0, size, f1_len, f2_len, f3_len, &mut own, limits.max_xref_entries())?;
    }

    let prev = prev_offset(data, stream.dict(), &own);

    Some(XrefSection { own, prev, xref_stm: None, trailer: stream.dict().data() })
}

fn xref_stream_num(data: &[u8]) -> Option<u32> {
    Some(match data.len() {
        0 => return None,
        1 => u8::from_be(data[0]) as u32,
        2 => u16::from_be_bytes(data[0..2].try_into().ok()?) as u32,
        3 => u32::from_be_bytes([0, data[0], data[1], data[2]]),
        4 => u32::from_be_bytes(data[0..4].try_into().ok()?),
        8 => {
            if let Ok(num) = u32::try_from(u64::from_be_bytes(data[0..8].try_into().ok()?)) {
                return Some(num);
            } else {
                warn!("xref stream number is too large");

                return None;
            }
        }
        _n => {
            warn!("invalid xref stream number {_n}");

            return None;
        }
    })
}

fn xref_stream_subsection<'a>(
    xref_reader: &mut Reader<'a>,
    start: u32,
    num_elements: u32,
    f1_len: u8,
    f2_len: u8,
    f3_len: u8,
    insert_map: &mut XrefMap,
    max_entries: usize,
) -> Option<()> {
    // PdfCraft patch: every entry must be backed by stream bytes. With all widths zero an entry
    // reads nothing, so a tiny stream could declare billions of entries; and a count past the
    // decoded data is refused before any of it is inserted.
    let width = f1_len as usize + f2_len as usize + f3_len as usize;
    if width == 0 {
        warn!("xref stream entries have no width");

        return None;
    }
    let available = xref_reader.len().saturating_sub(xref_reader.offset());
    if (num_elements as usize).checked_mul(width).is_none_or(|need| need > available) {
        warn!("xref stream subsection declares more entries than its data holds");

        return None;
    }

    for i in 0..num_elements {
        // A zero-width type field defaults to 1 (PDF 32000-1, 7.5.8.2).
        let f_type = if f1_len == 0 {
            1
        } else {
            let bytes = xref_reader.read_bytes(f1_len as usize)?;
            bytes.iter().fold(0u64, |acc, b| (acc << 8) | *b as u64)
        };

        // PdfCraft patch: object numbers are stored as `i32`; a subsection running past
        // `i32::MAX` is refused instead of overflowing or turning negative.
        let obj_number = i32::try_from(start.checked_add(i)?).ok()?;

        match f_type {
            // We don't care about free objects.
            0 => {
                xref_reader.skip_bytes(f2_len as usize + f3_len as usize)?;
            }
            1 => {
                let offset = if f2_len > 0 {
                    let data = xref_reader.read_bytes(f2_len as usize)?;
                    xref_stream_num(data)?
                } else {
                    0
                };

                let gen_number = if f3_len > 0 {
                    let data = xref_reader.read_bytes(f3_len as usize)?;
                    xref_stream_num(data)?
                } else {
                    0
                };

                insert_entry(
                    insert_map,
                    ObjectIdentifier::new(obj_number, gen_number as i32),
                    EntryType::Normal(offset as usize),
                    max_entries,
                )?;
            }
            2 => {
                let obj_stream_number = {
                    let data = xref_reader.read_bytes(f2_len as usize)?;
                    xref_stream_num(data)?
                };
                let gen_number = 0;
                let index = if f3_len > 0 {
                    let data = xref_reader.read_bytes(f3_len as usize)?;
                    xref_stream_num(data)?
                } else {
                    0
                };

                insert_entry(
                    insert_map,
                    ObjectIdentifier::new(obj_number, gen_number),
                    EntryType::ObjStream(obj_stream_number, index),
                    max_entries,
                )?;
            }
            _ => {
                warn!("xref has unknown field type {f_type}");

                return None;
            }
        }
    }

    Some(())
}

fn read_xref_table_trailer<'a>(
    reader: &mut Reader<'a>,
    ctx: &ReaderContext<'a>,
) -> Option<Dict<'a>> {
    reader.skip_white_spaces();
    reader.forward_tag(b"xref")?;
    reader.skip_white_spaces();

    while let Some(header) = reader.read_without_context::<SubsectionHeader>() {
        let len = XREF_ENTRY_LEN.checked_mul(header.num_entries as usize)?;
        reader.jump(reader.offset().checked_add(len)?);
    }

    reader.skip_white_spaces();
    reader.forward_tag(b"trailer")?;
    reader.skip_white_spaces();

    reader.read_with_context::<Dict<'_>>(ctx)
}

fn get_decryptor(
    trailer_dict: &Dict<'_>,
    password: &[u8],
    xref: &XRef,
) -> Result<Decryptor, XRefError> {
    if let Some(encryption_dict) = trailer_dict.get::<Dict<'_>>(ENCRYPT) {
        let id = if let Some(id) = trailer_dict
            .get::<Array<'_>>(ID)
            .and_then(|a| a.flex_iter().next::<object::String<'_>>())
        {
            id.to_vec()
        } else {
            // Assume an empty ID entry.
            vec![]
        };

        get(&encryption_dict, &id, password).map_err(XRefError::Encryption)
    } else {
        // Resolving /Encrypt can rebuild the table and leave its dictionary out.
        if trailer_dict.contains_key(ENCRYPT) && xref.entries_left_out() {
            return Err(XRefError::Unknown);
        }
        Ok(Decryptor::None)
    }
}

/// The `(object number, offset)` pairs at the start of an object stream's decoded `data`, the
/// offsets measured from the start of `data`. `None` when the pairs don't parse, or when `control`
/// cancels the read. Reads no further than the data holds, whatever `/N` claims.
fn read_object_stream_index(
    num_objects: usize,
    first_offset: usize,
    data: &[u8],
    control: Option<&crate::cancel::Control>,
) -> Option<Vec<(u32, usize)>> {
    let mut r = Reader::new(data);
    r.set_control(control.cloned());

    let mut offsets = vec![];

    for _ in 0..num_objects {
        crate::cancel::check(control)?;
        r.skip_white_spaces_and_comments();
        // Skip object number
        let obj_num = r.read_without_context::<u32>()?;
        r.skip_white_spaces_and_comments();
        let relative_offset = r.read_without_context::<usize>()?;
        // PdfCraft patch: (hayro-syntax (22)) an offset past `usize` is malformed (it wrapped).
        offsets.push((obj_num, first_offset.checked_add(relative_offset)?));
    }

    Some(offsets)
}

struct ObjectStream<'a> {
    data: &'a [u8],
    ctx: ReaderContext<'a>,
    offsets: Arc<Vec<(u32, usize)>>,
}

impl<'a> ObjectStream<'a> {
    fn new(inner: Stream<'_>, data: &'a [u8], ctx: &ReaderContext<'a>) -> Option<Self> {
        Some(Self::with_offsets(Arc::new(Self::offsets(inner, data)?), data, ctx))
    }

    fn with_offsets(offsets: Arc<Vec<(u32, usize)>>, data: &'a [u8], ctx: &ReaderContext<'a>) -> Self {
        let mut ctx = ctx.clone();
        ctx.set_in_object_stream(true);

        Self { data, ctx, offsets }
    }

    /// The `/N` pairs of object number and absolute offset at the start of `data`.
    fn offsets(inner: Stream<'_>, data: &[u8]) -> Option<Vec<(u32, usize)>> {
        let num_objects = inner.dict().get::<usize>(N)?;
        let first_offset = inner.dict().get::<usize>(FIRST)?;
        read_object_stream_index(num_objects, first_offset, data, inner.dict().ctx().control())
    }

    fn get<T>(&self, index: u32) -> Option<T>
    where
        T: ObjectLike<'a>,
    {
        let offset = self.offsets.get(index as usize)?.1;
        let mut r = Reader::new(self.data);
        r.set_control(self.ctx.control().cloned());
        r.jump(offset);
        r.skip_white_spaces_and_comments();

        r.read_with_context::<T>(&self.ctx)
    }

    /// PdfCraft patch: (hayro-syntax (33)) what the object at `index` refers to, when a reference is
    /// all it holds.
    fn reference(&self, index: u32) -> Option<ObjectIdentifier> {
        let offset = self.offsets.get(index as usize)?.1;
        let mut r = Reader::new(self.data);
        r.jump(offset);
        r.skip_white_spaces_and_comments();

        Some(r.read_without_context::<ObjRef>()?.into())
    }
}

/// PdfCraft patch: (hayro-syntax (33)) what the indirect object `id` at `r` refers to, when a
/// reference is all it holds.
fn held_reference(mut r: Reader<'_>, id: ObjectIdentifier) -> Option<ObjectIdentifier> {
    if r.read_without_context::<ObjectIdentifier>()? != id {
        return None;
    }
    r.skip_white_spaces_and_comments();

    Some(r.read_without_context::<ObjRef>()?.into())
}

fn parse_metadata(info_dict: &Dict<'_>) -> Metadata {
    Metadata {
        creation_date: info_dict
            .get::<object::String<'_>>(CREATION_DATE)
            .and_then(|c| DateTime::from_bytes(&c)),
        modification_date: info_dict
            .get::<object::String<'_>>(MOD_DATE)
            .and_then(|c| DateTime::from_bytes(&c)),
        title: info_dict
            .get::<object::String<'_>>(TITLE)
            .map(|t| t.to_vec()),
        author: info_dict
            .get::<object::String<'_>>(AUTHOR)
            .map(|t| t.to_vec()),
        subject: info_dict
            .get::<object::String<'_>>(SUBJECT)
            .map(|t| t.to_vec()),
        keywords: info_dict
            .get::<object::String<'_>>(KEYWORDS)
            .map(|t| t.to_vec()),
        creator: info_dict
            .get::<object::String<'_>>(CREATOR)
            .map(|t| t.to_vec()),
        producer: info_dict
            .get::<object::String<'_>>(PRODUCER)
            .map(|t| t.to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Pdf;
    use alloc::string::String;

    fn direct_snapshot_fixture(header: &str, tail: &str) -> Vec<u8> {
        direct_snapshot_with_extra(header, tail, None)
    }

    fn direct_snapshot_with_extra(header: &str, tail: &str, extra: Option<(&str, i32, &str)>) -> Vec<u8> {
        let mut data = b"%PDF-1.7\n".to_vec();
        let offset = data.len();
        data.extend_from_slice(alloc::format!("{header} obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n").as_bytes());
        let pages = data.len();
        data.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Count 0 /Kids [] >>\nendobj\n");
        let extra_row = extra.map(|(header, generation, body)| {
            let at = data.len();
            data.extend_from_slice(alloc::format!("{header} obj\n{body}\nendobj\n").as_bytes());
            alloc::format!("{at:010} {generation:05} n \n")
        });
        let size = if extra_row.is_some() { 4 } else { 3 };
        let extra_row = extra_row.as_deref().unwrap_or_default();
        let xref = data.len();
        data.extend_from_slice(alloc::format!(
            "xref\n0 {size}\n0000000000 65535 f \n{offset:010} 00000 n \n{pages:010} 00000 n \n{extra_row}\
             trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n{tail}"
        ).as_bytes());
        data
    }

    #[test]
    fn direct_snapshot_rejects_fractional_headers() {
        for header in ["1.5 0", "1 0.5", "1.0 0", "1 0.0"] {
            let pdf = Pdf::new(direct_snapshot_fixture(header, "%%EOF\n")).unwrap();
            assert!(pdf.bounded_direct_objects(16, 4096, || false).is_none(), "{header}");
        }
        let pdf = Pdf::new(direct_snapshot_fixture("1 0", "%%EOF\n")).unwrap();
        assert_eq!(pdf.bounded_direct_objects(16, 4096, || false).unwrap().len(), 2);
    }

    #[test]
    fn direct_snapshot_rejects_incomplete_file_tails() {
        for tail in ["%%EOF\n4 0 obj\n42\nendobj\n", "", "%%EO", "%%EOFjunk"] {
            let pdf = Pdf::new(direct_snapshot_fixture("1 0", tail)).unwrap();
            assert!(pdf.bounded_direct_objects(16, 4096, || false).is_none(), "{tail}");
        }
        let pdf = Pdf::new(direct_snapshot_fixture("1 0", "%%EOF\n \r\n")).unwrap();
        assert_eq!(pdf.bounded_direct_objects(16, 4096, || false).unwrap().len(), 2);
    }

    #[test]
    fn direct_snapshot_counts_free_rows_and_preserves_the_loaded_pdf_on_refusal() {
        let data = direct_snapshot_fixture("1 0", "%%EOF\n");
        let bytes = data.len();
        let pdf = Pdf::new(data).unwrap();
        let root = pdf.xref().root_id();
        assert!(pdf.bounded_direct_objects(2, bytes, || false).is_none());
        assert!(pdf.bounded_direct_objects(3, bytes - 1, || false).is_none());
        assert!(pdf.bounded_direct_objects(3, bytes, || true).is_none());
        let checks = core::cell::Cell::new(0);
        let objects = pdf
            .bounded_direct_objects(3, bytes, || {
                checks.set(checks.get() + 1);
                false
            })
            .unwrap();
        let final_check = checks.replace(0);
        assert!(
            pdf.bounded_direct_objects(3, bytes, || {
                checks.set(checks.get() + 1);
                checks.get() == final_check
            })
            .is_none()
        );
        assert_eq!(pdf.len(), objects.len());
        assert!(pdf.xref().get::<Dict<'_>>(root).is_some());
        assert!(pdf.bounded_direct_objects(3, bytes, || false).is_some());
    }

    #[test]
    fn direct_snapshot_rejects_an_invalid_free_row_status() {
        let mut data = direct_snapshot_fixture("1 0", "%%EOF\n");
        let free = crate::util::find_needle(&data, b"65535 f").unwrap();
        data[free + 6] = b'x';
        let pdf = Pdf::new(data).unwrap();
        assert!(pdf.bounded_direct_objects(16, 4096, || false).is_none());
        assert!(pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()).is_some());
    }

    #[test]
    fn direct_snapshot_rejects_a_table_that_starts_inside_a_comment() {
        let mut data = direct_snapshot_fixture("1 0", "%%EOF\n");
        let xref = crate::util::find_needle(&data, b"\nxref\n").unwrap();
        data[xref] = b'%';
        let pdf = Pdf::new(data).unwrap();
        assert!(pdf.bounded_direct_objects(16, 4096, || false).is_none());
    }

    #[test]
    fn direct_snapshot_requires_matching_generations_and_integer_stream_lengths() {
        for (header, length, payload) in [("3 7", "9", "startxref"), ("3 8", "3", "abc"), ("3 7", "3.5", "abc")] {
            let body = alloc::format!("<< /Length {length} >>\nstream\n{payload}\nendstream");
            let data = direct_snapshot_with_extra("1 0", "%%EOF\n", Some((header, 7, &body)));
            let pdf = Pdf::new(data).unwrap();
            let snapshot = pdf.bounded_direct_objects(16, 4096, || false);
            if header == "3 7" && length == "9" {
                let snapshot = snapshot.unwrap();
                let (id, object) = snapshot.last().unwrap();
                assert_eq!(*id, ObjectIdentifier::new(3, 7));
                let stream = object.cast_ref::<Stream<'_>>().unwrap();
                assert_eq!(stream.raw_data().as_ref(), b"startxref");
            } else {
                assert!(snapshot.is_none(), "{header}, {length}");
            }
        }
    }

    /// A file with an xref stream: `stored` are objects on their own, as they would follow
    /// `n 0 obj`, and `packed` says of each object in an object stream which stream and place.
    fn with_xref_stream(stored: &[(u32, Vec<u8>)], packed: &[(u32, u32, u16)]) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = alloc::collections::BTreeMap::new();
        for (num, body) in stored {
            offsets.insert(*num, out.len());
            out.extend_from_slice(alloc::format!("{num} 0 obj ").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let last = stored.iter().map(|o| o.0).chain(packed.iter().map(|o| o.0)).max().unwrap_or(0);
        let (xref, size) = (last + 1, last + 2);
        let at = out.len();
        offsets.insert(xref, at);
        let packed: alloc::collections::BTreeMap<u32, (u32, u16)> = packed.iter().map(|o| (o.0, (o.1, o.2))).collect();
        let mut rows = Vec::new();
        for num in 0..size {
            if let Some(offset) = offsets.get(&num) {
                rows.push(1);
                rows.extend_from_slice(&(*offset as u32).to_be_bytes());
                rows.extend_from_slice(&[0, 0]);
            } else if let Some((stream, index)) = packed.get(&num) {
                rows.push(2);
                rows.extend_from_slice(&stream.to_be_bytes());
                rows.extend_from_slice(&index.to_be_bytes());
            } else {
                rows.extend_from_slice(&[0; 7]);
            }
        }
        out.extend_from_slice(
            alloc::format!(
                "{xref} 0 obj << /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Length {} >> stream\n",
                rows.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&rows);
        out.extend_from_slice(alloc::format!("\nendstream endobj\nstartxref\n{at}\n%%EOF\n").as_bytes());
        out
    }

    /// `/Type /ObjStm` around `members`, each stored at its offset, and `entries` of its own.
    fn object_stream_of(members: &[(u32, &[u8])], entries: &str) -> Vec<u8> {
        let (mut head, mut body) = (String::new(), Vec::new());
        for (num, member) in members {
            head.push_str(&alloc::format!("{num} {} ", body.len()));
            body.extend_from_slice(member);
            body.push(b'\n');
        }
        head.push('\n');
        let dict = alloc::format!(
            "<< /Type /ObjStm /N {} /First {} /Length {} {entries} >> stream\n",
            members.len(),
            head.len(),
            head.len() + body.len()
        );
        let mut out = dict.into_bytes();
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(b"\nendstream");
        out
    }

    fn page_objects() -> Vec<(u32, Vec<u8>)> {
        vec![
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (3, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>".to_vec()),
        ]
    }

    /// An object stream is a stream stored as that object, however many references lead to one.
    /// Object 10 holds a reference to 11, a stream stored inside object stream 12, and 31 claims to
    /// be in 10, with 11's `/N`, `/First` or `/Length` being 31: reading it recursed until the
    /// stack ran out. It reads as missing, and so does a member of such a stream.
    #[test]
    fn an_object_stream_isnt_reached_through_a_reference() {
        for key in ["N", "First", "Length"] {
            let inner = alloc::format!("<< /Type /ObjStm /{key} 31 0 R >> stream\n31 0 1\n\nendstream");
            let mut stored = page_objects();
            stored.push((10, b"11 0 R".to_vec()));
            stored.push((12, object_stream_of(&[(11, inner.as_bytes())], "")));
            let pdf = Pdf::new(with_xref_stream(&stored, &[(11, 12, 0), (31, 10, 0)])).unwrap();
            assert_eq!(pdf.xref().get::<i32>(ObjectIdentifier::new(31, 0)), None, "{key}");
        }
        let inner = b"<< /Type /ObjStm /N 1 /First 5 /Length 8 >> stream\n20 0 7\n\nendstream";
        let mut stored = page_objects();
        stored.push((10, b"11 0 R".to_vec()));
        stored.push((12, object_stream_of(&[(11, inner)], "")));
        let pdf = Pdf::new(with_xref_stream(&stored, &[(11, 12, 0), (20, 10, 0)])).unwrap();
        assert_eq!(pdf.xref().get::<i32>(ObjectIdentifier::new(20, 0)), None);
    }

    /// `count` object streams stored as themselves, the `keys` of each a member of the next, or
    /// with `ring` of the first after the last. Reading the first member reads them all, and it is
    /// `count + 100` to tell.
    #[cfg(feature = "std")]
    fn chain_of_object_streams(count: u32, keys: &[&str], ring: bool) -> Vec<u8> {
        let mut stored = page_objects();
        let mut packed = Vec::new();
        for i in 0..count {
            let (stream, member) = (100 + 2 * i, 101 + 2 * i);
            let value = if i == 0 { count + 100 } else { 1 };
            let data = alloc::format!("{member} 0 \n{value}\n");
            let (first, length) = (alloc::format!("{}", alloc::format!("{member} 0 \n").len()), alloc::format!("{}", data.len()));
            let next = match (i + 1 == count, ring) {
                (true, true) => "101 0 R".into(),
                (true, false) => "1".into(),
                _ => alloc::format!("{} 0 R", member + 2),
            };
            let entry = |key, own: &'_ str| if keys.contains(&key) { next.clone() } else { own.into() };
            let (n, first, length): (String, String, String) =
                (entry("N", "1"), entry("First", &first), entry("Length", &length));
            let body = alloc::format!("<< /Type /ObjStm /N {n} /First {first} /Length {length} >> stream\n{data}\nendstream");
            stored.push((stream, body.into_bytes()));
            packed.push((member, stream, 0));
        }
        with_xref_stream(&stored, &packed)
    }

    /// A chain of object streams, each with a member of the next for its `/N`, `/First` or
    /// `/Length`, had no limit: one read recursed through all of them, holding a copy of the chain
    /// at each, and 50,000 ran out of an 8 MiB stack. It stops at the gate's limit, on half the stack
    /// of a render worker. Past that `/N` and `/First` can't be read, so the member reads as missing,
    /// and a `/Length` that can't be read falls back on `endstream`, so it reads. A short chain reads.
    #[cfg(feature = "std")]
    #[test]
    fn a_chain_of_object_streams_ends_at_the_limit_of_nested_loads() {
        for key in ["N", "First", "Length"] {
            let pdf = chain_of_object_streams(50_000, &[key], false);
            std::thread::Builder::new()
                .stack_size(1 << 20)
                .spawn(move || {
                    let pdf = Pdf::new(pdf).unwrap();
                    let read = pdf.xref().get::<i32>(ObjectIdentifier::new(101, 0));
                    assert_eq!(read, (key == "Length").then_some(50_100), "{key}");
                })
                .unwrap()
                .join()
                .unwrap();
        }
        let pdf = Pdf::new(chain_of_object_streams(10, &["N"], false)).unwrap();
        assert_eq!(pdf.xref().get::<i32>(ObjectIdentifier::new(101, 0)), Some(110));
    }

    /// `/Length` and `/N` or `/First` both by reference were two ways to the next stream's index,
    /// and an index that fails isn't remembered, so the work doubled at each stream: 65 streams, one
    /// past the limit, in 8 KB, didn't finish, and other threads waited at the gate. The index reads
    /// the dictionary alone now. Without that this doesn't end, so the time allowed can't fail it.
    #[cfg(feature = "std")]
    #[test]
    fn a_chain_of_object_streams_takes_no_more_work_for_two_ways_on() {
        for (count, ring) in [(65, false), (20, true), (5_000, false)] {
            for keys in [&["Length", "N"][..], &["Length", "First"]] {
                let pdf = chain_of_object_streams(count, keys, ring);
                let (done, finished) = std::sync::mpsc::channel();
                std::thread::Builder::new()
                    .stack_size(1 << 20)
                    .spawn(move || {
                        let pdf = Pdf::new(pdf).unwrap();
                        let _ = pdf.xref().get::<i32>(ObjectIdentifier::new(101, 0));
                        let _ = done.send(());
                    })
                    .unwrap();
                assert!(finished.recv_timeout(std::time::Duration::from_secs(120)).is_ok(), "{keys:?} of {count}");
            }
        }
    }

    /// Object 5, a member of a real object stream, holds a reference to object 6 stored on its own,
    /// and 7, stored on its own, to 8, a member: each reads as what it names.
    #[test]
    fn a_reference_held_in_either_storage_is_followed() {
        let mut stored = page_objects();
        stored.push((6, b"42".to_vec()));
        stored.push((7, b"8 0 R".to_vec()));
        stored.push((9, object_stream_of(&[(5, b"6 0 R"), (8, b"43")], "")));
        let pdf = Pdf::new(with_xref_stream(&stored, &[(5, 9, 0), (8, 9, 1)])).unwrap();
        assert_eq!(pdf.xref().get::<i32>(ObjectIdentifier::new(5, 0)), Some(42));
        assert_eq!(pdf.xref().get::<i32>(ObjectIdentifier::new(7, 0)), Some(43));
    }

    /// With no page tree, every page object is a page, and one that another object only refers to
    /// is one page, not two.
    #[test]
    fn a_page_a_reference_is_held_to_is_found_once() {
        let mut stored = page_objects();
        stored[0].1 = b"<< /Type /Catalog /Pages 99 0 R >>".to_vec();
        stored[2].1 = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Contents 4 0 R >>".to_vec();
        stored.push((4, b"<< /Length 0 >> stream\n\nendstream".to_vec()));
        stored.push((12, b"3 0 R".to_vec()));
        let pdf = Pdf::new(with_xref_stream(&stored, &[])).unwrap();
        assert_eq!(pdf.pages().len(), 1);
    }

    // PdfCraft patch tests (ported from craft-libs): xref stream entries are bounded by the
    // decoded data, and the type field is read at its full width.
    #[test]
    fn cancellation_stops_before_a_whole_xref_subsection_is_read() {
        let data = vec![1; 512 * 1024];
        let (control, polls) = crate::cancel::stop_at(3);
        let mut reader = Reader::new(&data);
        reader.set_control(Some(control));
        let mut map = XrefMap::default();
        assert!(xref_stream_subsection(&mut reader, 0, data.len() as u32, 1, 0, 0, &mut map, MAX_XREF_ENTRIES).is_none());
        assert!(reader.offset() > 0 && reader.offset() < data.len());
        assert!(!map.is_empty() && map.len() < data.len());
        assert_eq!(polls.load(core::sync::atomic::Ordering::Relaxed), 3);
    }

    #[test]
    fn cancellation_interrupts_the_recovery_scanner() {
        let data: PdfData = vec![b'a'; 2 << 20].into();
        let (control, polls) = crate::cancel::stop_at(10);
        assert!(matches!(
            fallback_controlled(data, b"", DecodeLimits::default(), Some(control.clone())),
            Err(XRefError::Unknown)
        ));
        assert!(control.check().is_none());
        assert_eq!(polls.load(core::sync::atomic::Ordering::Relaxed), 10);
    }

    #[test]
    fn xref_stream_entries_need_backing_bytes() {
        let mut map = XrefMap::default();
        // All widths zero: an entry reads nothing, so none may be declared.
        let mut empty = Reader::new(&[]);
        assert!(xref_stream_subsection(&mut empty, 0, u32::MAX, 0, 0, 0, &mut map, MAX_XREF_ENTRIES).is_none());
        // Three entries of width 3 need nine bytes; eight are refused before any insert.
        let data = [1, 0, 9, 1, 0, 9, 1, 0];
        let mut short = Reader::new(&data);
        assert!(xref_stream_subsection(&mut short, 0, 3, 1, 1, 1, &mut map, MAX_XREF_ENTRIES).is_none());
        assert!(map.is_empty());
        let mut whole = Reader::new(&data[..6]);
        assert!(xref_stream_subsection(&mut whole, 0, 2, 1, 1, 1, &mut map, MAX_XREF_ENTRIES).is_some());
        assert_eq!(map.len(), 2);
        // A subsection running past object number i32::MAX is refused.
        for start in [i32::MAX as u32, u32::MAX] {
            let mut past_end = XrefMap::default();
            let mut wrap = Reader::new(&data[..6]);
            assert!(xref_stream_subsection(&mut wrap, start, 2, 1, 1, 1, &mut past_end, MAX_XREF_ENTRIES).is_none());
            assert!(past_end.keys().all(|id| id.obj_number >= 0));
        }
    }

    #[test]
    fn xref_entries_stop_at_the_document_limit() {
        // One-byte entries (type 1, offset and generation zero): the cheapest a stream can encode.
        let data = vec![1u8; MAX_XREF_ENTRIES + 1];
        let mut map = XrefMap::default();
        let mut full = Reader::new(&data[..MAX_XREF_ENTRIES]);
        assert!(xref_stream_subsection(&mut full, 0, MAX_XREF_ENTRIES as u32, 1, 0, 0, &mut map, MAX_XREF_ENTRIES).is_some());
        assert_eq!(map.len(), MAX_XREF_ENTRIES);

        // A new object past the limit is refused, from a stream, a table section or a merge.
        let mut over = Reader::new(&data[..1]);
        assert!(xref_stream_subsection(&mut over, MAX_XREF_ENTRIES as u32, 1, 1, 0, 0, &mut map, MAX_XREF_ENTRIES).is_none());
        let older = |id| [(ObjectIdentifier::new(id, 0), EntryType::Normal(42))].into_iter().collect::<XrefMap>();
        assert!(merge_older_entries(&mut map, older(i32::MAX), MAX_XREF_ENTRIES, None).is_none());
        assert_eq!(map.len(), MAX_XREF_ENTRIES);

        // An older section may still list an object that is there, and the newer entry stays.
        assert!(merge_older_entries(&mut map, older(0), MAX_XREF_ENTRIES, None).is_some());
        assert_eq!(map.get(&ObjectIdentifier::new(0, 0)), Some(&EntryType::Normal(0)));

        // A caller's higher limit has room for the new object.
        assert!(merge_older_entries(&mut map, older(i32::MAX), MAX_XREF_ENTRIES + 1, None).is_some());
        assert_eq!(map.len(), MAX_XREF_ENTRIES + 1);
    }

    #[test]
    fn object_stream_offsets_are_parsed_once() {
        let data = Data::new(PdfData::from(Vec::new()));
        let stored = (ObjectIdentifier::new(7, 0), 100);
        let first = data.object_offsets(stored, || Some(vec![(1, 10), (2, 20)])).unwrap();
        let again = data.object_offsets(stored, || panic!("reparsed a cached offset table")).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert!(data.object_offsets((ObjectIdentifier::new(8, 0), 100), || None).is_none());
        // Another copy of the stream, elsewhere in the file, has a table of its own.
        assert!(data.object_offsets((ObjectIdentifier::new(7, 0), 200), || None).is_none());
    }

    /// Craft patch (repaired object streams): a rebuilt table finds the last copy of an object stream,
    /// and its members are read from that copy also when the first one was read before.
    #[test]
    fn a_repaired_table_reads_the_copy_of_an_object_stream_that_it_found() {
        let mut bytes = object_stream_fixture(false);
        bytes.extend_from_slice(b"10 0 obj\n<< /Type /ObjStm /N 1 /First 5 /Length 22 >>\nstream\n20 0 << /Marker 456 >>\nendstream\nendobj\n");
        let pdf = Pdf::new(bytes).unwrap();
        let marker = || pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(20, 0)).unwrap().get::<i32>(b"Marker");
        assert_eq!(marker(), Some(123));
        pdf.xref().repair();
        assert_eq!(marker(), Some(456));
    }

    /// Craft patch (repaired object streams): the first copy of the stream has a broken header, so the read of
    /// its member repairs the table. The copy found then has another object at the index of the old table.
    #[test]
    fn a_member_is_looked_up_again_when_its_read_repairs_the_table() {
        let mut bytes = object_stream_fixture(false);
        let header = b"\n10 0 obj";
        let at = bytes.windows(header.len()).position(|part| part == header).unwrap();
        bytes[at + header.len() - 1] = b'x';
        bytes.extend_from_slice(b"10 0 obj\n<< /Type /ObjStm /N 2 /First 11 /Length 46 >>\nstream\n21 0 20 18 << /Marker 456 >> << /Marker 789 >>\nendstream\nendobj\n");
        let pdf = Pdf::new(bytes).unwrap();
        let marker = |number| pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(number, 0)).unwrap().get::<i32>(b"Marker");
        assert_eq!([marker(20), marker(21)], [Some(789), Some(456)]);
    }

    // Contributor-original, MIT OR Apache-2.0. Matches the bounded, uncompressed
    // synthetic regression used to reproduce the cold-publication race. A second
    // stream optionally checks that racing registration never aliases two ids.
    fn object_stream_fixture(second: bool) -> Vec<u8> {
        let mut out = b"%PDF-1.5\n".to_vec();
        let mut offsets = alloc::collections::BTreeMap::new();
        fn object(
            out: &mut Vec<u8>,
            offsets: &mut alloc::collections::BTreeMap<u32, usize>,
            n: u32,
            body: &[u8],
        ) {
            offsets.insert(n, out.len());
            out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        object(
            &mut out,
            &mut offsets,
            1,
            b"<< /Type /Catalog /Pages 2 0 R >>",
        );
        object(
            &mut out,
            &mut offsets,
            2,
            b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        );
        object(
            &mut out,
            &mut offsets,
            3,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>",
        );
        let mut payload = b"20 0 << /Marker 123 >>".to_vec();
        payload.resize(payload.len() + 4 * 1024 * 1024, b' ');
        let mut stream = format!(
            "<< /Type /ObjStm /N 1 /First 5 /Length {} >>\nstream\n",
            payload.len()
        )
        .into_bytes();
        stream.extend(payload);
        stream.extend_from_slice(b"\nendstream");
        object(&mut out, &mut offsets, 10, &stream);
        if second {
            let payload = b"21 0 << /Marker 456 >>";
            let mut stream = format!(
                "<< /Type /ObjStm /N 1 /First 5 /Length {} >>\nstream\n",
                payload.len()
            )
            .into_bytes();
            stream.extend_from_slice(payload);
            stream.extend_from_slice(b"\nendstream");
            object(&mut out, &mut offsets, 12, &stream);
        }
        let xref = out.len();
        offsets.insert(11, xref);
        let size = if second { 22 } else { 21 };
        let mut rows = Vec::new();
        for number in 0..size {
            let (kind, a, b): (u8, u32, u16) = match number {
                20 => (2, 10, 0),
                21 => (2, 12, 0),
                n => offsets
                    .get(&n)
                    .map_or((0, 0, 65535), |offset| (1, *offset as u32, 0)),
            };
            rows.push(kind);
            rows.extend_from_slice(&a.to_be_bytes());
            rows.extend_from_slice(&b.to_be_bytes());
        }
        let mut stream = format!(
            "<< /Type /XRef /Size {size} /Root 1 0 R /W [1 4 2] /Length {} >>\nstream\n",
            rows.len()
        )
        .into_bytes();
        stream.extend(rows);
        stream.extend_from_slice(b"\nendstream");
        object(&mut out, &mut offsets, 11, &stream);
        out.extend_from_slice(format!("startxref\n{xref}\n%%EOF\n").as_bytes());
        out
    }

    #[test]
    fn xref_stream_type_field_uses_the_full_w0_width() {
        // /W [2 1 1]: two-byte type 0x0001 (normal), offset 7, gen 0.
        let mut map = XrefMap::default();
        let mut reader = Reader::new(&[0u8, 1, 7, 0]);
        assert!(xref_stream_subsection(&mut reader, 5, 1, 2, 1, 1, &mut map, MAX_XREF_ENTRIES).is_some());
        assert!(matches!(
            map.get(&ObjectIdentifier::new(5, 0)),
            Some(EntryType::Normal(7))
        ));
    }

    #[test]
    fn xref_stream_loader_rejects_oversized_w0() {
        // Same one-entry stream; only /W[0] differs, so the 9 must be what is refused.
        let load = |w: &str| {
            let data = format!(
                "1 0 obj\n<< /Type /XRef /Size 6 /Index [5 1] /W [{w}] /Length 4 >>\nstream\n"
            )
            .into_bytes()
            .into_iter()
            .chain([0u8, 1, 7, 0])
            .chain(*b"\nendstream\nendobj\n")
            .collect::<Vec<u8>>();
            read_xref_stream_section(&data, &mut Reader::new(&data), DecodeLimits::default()).is_some()
        };
        assert!(load("2 1 1"));
        assert!(!load("9 1 1"));
    }

    #[cfg(feature = "std")]
    #[test]
    fn concurrent_cold_object_stream_reads_all_succeed() {
        use std::sync::Barrier;
        let bytes = Arc::new(object_stream_fixture(true));
        for _ in 0..10 {
            let pdf = Arc::new(Pdf::new(bytes.clone()).unwrap());
            let barrier = Arc::new(Barrier::new(16));
            let jobs: Vec<_> = (0..16)
                .map(|_| {
                    let (pdf, barrier) = (pdf.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        for (id, marker) in [(20, 123), (21, 456), (20, 123)] {
                            let dict = pdf
                                .xref()
                                .get::<Dict<'_>>(ObjectIdentifier::new(id, 0))
                                .unwrap();
                            assert_eq!(dict.get::<i32>(b"Marker"), Some(marker));
                        }
                    })
                })
                .collect();
            for job in jobs {
                job.join().unwrap();
            }
        }
    }

    #[test]
    fn an_object_stream_and_its_first_member_are_both_enumerated() {
        // Both sit at (stream offset, 0) in `objects`' ordering; one object per location must
        // not cost either of them.
        let pdf = Pdf::new(object_stream_fixture(false)).unwrap();
        let objects: Vec<_> = pdf.xref().objects().into_iter().collect();
        assert!(objects.iter().any(|o| matches!(o, Object::Stream(_))));
        assert!(objects.iter().any(
            |o| matches!(o, Object::Dict(d) if d.get::<i32>(b"Marker") == Some(123))
        ));
    }

    #[test]
    fn recursive_object_stream_locations_fail_without_recursing() {
        let pdf = Pdf::new(object_stream_fixture(true)).unwrap();
        let Inner::Some(repr) = &pdf.xref().0 else {
            panic!("real xref")
        };
        {
            let mut map = repr.map.put();
            map.xref_map
                .insert(ObjectIdentifier::new(10, 0), EntryType::ObjStream(12, 0));
            map.xref_map
                .insert(ObjectIdentifier::new(12, 0), EntryType::ObjStream(10, 0));
        }
        for id in [10, 12, 20, 21] {
            assert!(
                pdf.xref()
                    .get::<Dict<'_>>(ObjectIdentifier::new(id, 0))
                    .is_none()
            );
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn concurrent_repair_and_read_retries_the_repaired_map() {
        let pdf = Arc::new(Pdf::new(object_stream_fixture(false)).unwrap());
        let Inner::Some(repr) = &pdf.xref().0 else {
            panic!("real xref")
        };
        repr.map
            .put()
            .xref_map
            .insert(ObjectIdentifier::new(1, 0), EntryType::Normal(0));
        let barrier = Arc::new(std::sync::Barrier::new(16));
        let jobs: Vec<_> = (0..16)
            .map(|_| {
                let (pdf, barrier) = (pdf.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    for _ in 0..8 {
                        let root = pdf
                            .xref()
                            .get::<Dict<'_>>(ObjectIdentifier::new(1, 0))
                            .unwrap();
                        assert!(root.get_ref(PAGES).is_some());
                        pdf.xref().repair(); // already repaired is an idempotent no-op
                    }
                })
            })
            .collect();
        for job in jobs {
            job.join().unwrap();
        }
        assert!(repr.map.get().repaired);
    }

    #[cfg(feature = "std")]
    #[test]
    fn poisoned_repair_lock_does_not_cascade_or_retry_repair() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let pdf = Pdf::new(object_stream_fixture(false)).unwrap();
        let Inner::Some(repr) = &pdf.xref().0 else {
            panic!("real xref")
        };
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let mut map = repr.map.put();
                map.repaired = true; // same state as an unwinding fallback before publication
                panic!("injected repair failure");
            }))
            .is_err()
        );
        pdf.xref().repair();
        assert!(
            pdf.xref()
                .get::<Dict<'_>>(ObjectIdentifier::new(1, 0))
                .is_some()
        );
        assert!(repr.map.get().repaired);
    }

    #[test]
    fn circular_prev_chain() {
        let mut pdf = b"%PDF-1.0\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec();
        let expected_xref_pos = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n\
                 0 1\n\
                 0000000000 65535 f \r\n\
                 trailer\n<< /Size 1 /Root 1 0 R /Prev {expected_xref_pos} >>\n\
                 startxref\n{expected_xref_pos}\n%%EOF"
            )
            .as_bytes(),
        );

        let mut xref_map = FxHashMap::default();
        let xref_pos = find_last_xref_pos(pdf.as_ref()).unwrap();
        let result =
            populate_xref_impl(pdf.as_ref(), xref_pos, &mut xref_map, DecodeLimits::default());
        assert!(result.is_none());
    }

    #[test]
    fn prev_as_reference_reaches_the_earlier_section() {
        let mut pdf = b"%PDF-1.0\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec();
        let first_xref_pos = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n\
                 0 2\n\
                 0000000000 65535 f \n\
                 0000000009 00000 n \n\
                 trailer\n<< /Size 2 /Root 1 0 R >>\n\
                 startxref\n{first_xref_pos}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let second_xref_pos = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n\
                 0 1\n\
                 0000000000 65535 f \n\
                 trailer\n<< /Size 2 /Root 1 0 R /Prev {first_xref_pos} 0 R >>\n\
                 startxref\n{second_xref_pos}\n%%EOF"
            )
            .as_bytes(),
        );

        let mut xref_map = FxHashMap::default();
        let xref_pos = find_last_xref_pos(pdf.as_ref()).unwrap();
        assert_eq!(xref_pos, second_xref_pos);
        populate_xref_impl(
            pdf.as_ref(),
            xref_pos,
            &mut xref_map,
            DecodeLimits::default(),
        )
        .unwrap();
        assert!(xref_map.contains_key(&ObjectIdentifier::new(1, 0)));
    }

    #[test]
    fn prev_as_reference_to_an_object_holding_the_offset_reads_that_offset() {
        let mut pdf = b"%PDF-1.0\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_vec();
        let first_xref_pos = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n\
                 0 2\n\
                 0000000000 65535 f \n\
                 0000000009 00000 n \n\
                 trailer\n<< /Size 2 /Root 1 0 R >>\n\
                 startxref\n{first_xref_pos}\n%%EOF\n"
            )
            .as_bytes(),
        );
        // Object 3 holds the offset; read as offset 3, `Prev` would point inside the header.
        let held_pos = pdf.len();
        pdf.extend_from_slice(format!("3 0 obj\n{first_xref_pos}\nendobj\n").as_bytes());
        let second_xref_pos = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n\
                 3 1\n\
                 {held_pos:010} 00000 n \n\
                 trailer\n<< /Size 4 /Root 1 0 R /Prev 3 0 R >>\n\
                 startxref\n{second_xref_pos}\n%%EOF"
            )
            .as_bytes(),
        );

        let mut xref_map = FxHashMap::default();
        let xref_pos = find_last_xref_pos(pdf.as_ref()).unwrap();
        assert_eq!(xref_pos, second_xref_pos);
        populate_xref_impl(
            pdf.as_ref(),
            xref_pos,
            &mut xref_map,
            DecodeLimits::default(),
        )
        .unwrap();
        assert!(xref_map.contains_key(&ObjectIdentifier::new(1, 0)));
        assert!(xref_map.contains_key(&ObjectIdentifier::new(3, 0)));
    }

    #[test]
    fn find_last_xref_uses_last_startxref() {
        let pdf = b"%PDF-1.0\nstartxref\n5\n%%EOF\nstartxref\n42\n%%EOF";
        assert_eq!(find_last_xref_pos(pdf), Some(42));
    }

    #[test]
    fn find_last_xref_reads_an_offset_past_2_gib() {
        // `i32::MAX` is 2147483647: a file larger than that has a `startxref` an `i32` can't hold,
        // and reading it as one made the whole file look damaged.
        let pdf = b"%PDF-1.7\nstartxref\n3000000000\n%%EOF";
        assert_eq!(find_last_xref_pos(pdf), Some(3_000_000_000));
    }

    #[test]
    fn prev_reads_an_offset_past_2_gib() {
        let data = b"<< /Size 2 /Prev 3000000000 >>";
        let trailer = Reader::new(data).read_with_context::<Dict<'_>>(&ReaderContext::dummy()).unwrap();
        assert_eq!(prev_offset(data, &trailer, &XrefMap::default()), Some(3_000_000_000));
    }

    #[test]
    fn prev_as_reference_to_an_object_holding_an_offset_past_2_gib_reads_that_offset() {
        // Object 5 holds the offset; read as a number that `i32` can't hold, `Prev` would be taken
        // for the object number instead.
        let data = b"5 0 obj\n3000000000\nendobj\n";
        let mut own = XrefMap::default();
        own.insert(ObjectIdentifier::new(5, 0), EntryType::Normal(0));
        let src = b"<< /Size 6 /Prev 5 0 R >>";
        let trailer = Reader::new(src).read_with_context::<Dict<'_>>(&ReaderContext::dummy()).unwrap();
        assert_eq!(prev_offset(data, &trailer, &own), Some(3_000_000_000));
    }

    #[test]
    fn xref_stm_reads_an_offset_past_2_gib() {
        let data = b"<< /Size 2 /XRefStm 3000000000 >>";
        let trailer = Reader::new(data).read_with_context::<Dict<'_>>(&ReaderContext::dummy()).unwrap();
        assert_eq!(xref_stm_offset(&trailer), Some(3_000_000_000));
    }

    #[test]
    fn xref_stm_that_is_negative_is_out_of_range() {
        let data = b"<< /Size 2 /XRefStm -1 >>";
        let trailer = Reader::new(data).read_with_context::<Dict<'_>>(&ReaderContext::dummy()).unwrap();
        assert_eq!(xref_stm_offset(&trailer), Some(usize::MAX));
        let none = Reader::new(b"<< /Size 2 >>").read_with_context::<Dict<'_>>(&ReaderContext::dummy()).unwrap();
        assert_eq!(xref_stm_offset(&none), None);
    }

    #[test]
    fn xref_table_trailer_rejects_overflowing_entry_skip() {
        let data = b"xref\n0 999999999999999999999\ntrailer\n<<>>";
        let mut reader = Reader::new(data);
        assert!(read_xref_table_trailer(&mut reader, &ReaderContext::dummy()).is_none());
    }

    /// PdfCraft patch (#5580): a file whose table is rebuilt by scanning keeps an object whose header
    /// names a generation the reference does not (`3 99999 obj`, or `3 18446744073709551616 obj` as in
    /// poppler-85140-0.pdf, no generation may be), since the scan has no revision history and such a
    /// file references everything as `N 0 R`. A stray number before a header (`42 3 0 obj`) costs nothing.
    #[test]
    fn a_rebuilt_table_finds_an_object_whose_header_names_another_generation() {
        for generation in ["0", "99999", "18446744073709551616"] {
            let pdf = alloc::format!(
                "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
                 2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
                 3 {generation} obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >> endobj\n\
                 trailer << /Root 1 0 R >>\n%%EOF\n"
            );
            let pdf = Pdf::new(pdf.into_bytes()).unwrap();
            assert_eq!(pdf.pages().len(), 1, "generation {generation}");
            assert_eq!(pdf.pages()[0].render_dimensions(), (200.0, 100.0), "generation {generation}");
        }
        let pdf = "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
                   2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
                   42 3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >> endobj\n\
                   trailer << /Root 1 0 R >>\n%%EOF\n";
        let pdf = Pdf::new(pdf.as_bytes().to_vec()).unwrap();
        assert_eq!(pdf.pages()[0].render_dimensions(), (200.0, 100.0), "the header after a stray number");
    }

    /// PdfCraft patch (#5580): the generation-0 stand-in is one key, not a second object (a document
    /// recovered without a page tree reported its page twice), and a later header for the same number
    /// replaces it, so `3 0 R` reads the body `3 1 R` reads.
    #[test]
    fn a_rebuilt_tables_generation_0_stand_in_is_not_a_second_object() {
        let pdf = "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
                   3 99999 obj << /Type /Page /MediaBox [0 0 200 100] /Contents 4 0 R >> endobj\n\
                   4 0 obj << /Length 0 >> stream\n\nendstream endobj\n\
                   trailer << /Root 1 0 R >>\n%%EOF\n";
        let pdf = Pdf::new(pdf.as_bytes().to_vec()).unwrap();
        assert_eq!(pdf.pages().len(), 1, "one page, not two");

        let twice = "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
                     2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
                     3 1 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >> endobj\n\
                     3 1 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 150] >> endobj\n\
                     trailer << /Root 1 0 R >>\n%%EOF\n";
        let pdf = Pdf::new(twice.as_bytes().to_vec()).unwrap();
        assert_eq!(pdf.pages()[0].render_dimensions(), (300.0, 150.0), "`3 0 R` reads the later body, as `3 1` does");
    }


    /// PdfCraft patch: (hayro-syntax (22)) an object's offset past `usize` is malformed: a plain
    /// `+` there panics in a debug build and wraps in a release one.
    #[test]
    fn an_object_stream_offset_past_usize_is_malformed_not_a_panic() {
        assert_eq!(read_object_stream_index(1, usize::MAX, b"5 1", None), None);
        assert_eq!(read_object_stream_index(1, 10, b"5 1", None), Some(vec![(5, 11)]));
    }

    /// PdfCraft patch: an open that is canceled stops reading an object stream's index between
    /// two pairs.
    #[test]
    fn a_canceled_open_stops_reading_an_object_stream_index() {
        let pairs = b"5 0 6 2 7 4";
        let (control, polls) = crate::cancel::stop_at(2);
        assert_eq!(read_object_stream_index(3, 10, pairs, Some(&control)), None);
        assert_eq!(polls.load(core::sync::atomic::Ordering::Relaxed), 2, "stopped at the second pair");
        let (control, _) = crate::cancel::stop_at(usize::MAX);
        assert_eq!(read_object_stream_index(3, 10, pairs, Some(&control)), Some(vec![(5, 10), (6, 12), (7, 14)]));
    }
}

#[cfg(test)]
#[path = "decode_limits_tests.rs"]
mod decode_limits_tests;
