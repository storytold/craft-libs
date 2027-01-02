use super::reader::{find, is_past_limit};
use super::state::{Credentials, Slot};
use super::xref::{XrefEntry, XrefIndex};
use super::{Arc, BTreeMap, CosError, Dict, Document, HashSet, ObjRef, Object, OpenLimits};

/// More objects than `/Encrypt` and `/ID` refer to in any file, so that one which refers to the page
/// tree, say, doesn't have a whole document read to open it.
const MAX_ENCRYPT_MEMBERS: usize = 64;

/// Why [`Document::unlock`] refuses the password of the embedded files while
/// [`Document::embedded_file_edited_as_stored`]: saving is refused too, so undoing is the way on.
const EMBEDDED_FILE_EDITED: &str = "an embedded file was added or changed while the embedded files were locked, and the document can't be saved so: undo that, then give the password";

impl Document {
    /// A new document with an empty page tree (for split / extract / combine). It has no
    /// original bytes, so saving always writes a full file.
    pub fn new_empty() -> Self {
        let mut doc = Document {
            data: Arc::new(Vec::new()),
            endstreams: Arc::default(),
            source_identity: Arc::new(()),
            entries: Arc::new(XrefIndex::empty()),
            trailer: Dict::new(),
            revisions: Arc::new(Vec::new()),
            xref_oddities: Arc::default(),
            located: Arc::default(),
            repair_log: Arc::new(Vec::new()),
            unlinked_update: false,
            rebuilt_at_limit: false,
            unsettled_generations: false,
            cache: Arc::default(),
            objstms: Arc::default(),
            object_notes: Arc::default(),
            damaged_ciphertext: Arc::default(),
            jbig2_globals: Arc::default(),
            limits: OpenLimits::default(),
            overlay: BTreeMap::new(),
            next_num: 1,
            header_offset: 0,
            version: "1.7".into(),
            security: None,
            encrypt_num: None,
            encrypt_members: Arc::default(),
            embedded_files: Arc::default(),
            structure_only: None,
            unfound: Arc::default(),
            encryption_changed: false,
            full_save: false,
            new_id: false,
            out_security: None,
            out_encrypt_num: None,
        };
        let mut pages = Dict::new();
        pages.set(b"Type".to_vec(), Object::name("Pages"));
        pages.set(b"Kids".to_vec(), Object::Array(Vec::new()));
        pages.set(b"Count".to_vec(), Object::Int(0));
        let pages = doc.add(pages);
        let mut catalog = Dict::new();
        catalog.set(b"Type".to_vec(), Object::name("Catalog"));
        catalog.set(b"Pages".to_vec(), Object::Ref(pages));
        let root = doc.add(catalog);
        doc.trailer.set(b"Root".to_vec(), Object::Ref(root));
        doc
    }

    /// Parse a document. Damaged cross-reference data is reconstructed; see `repair_log`.
    /// Encrypted documents open only if their user password is empty; see `open_with_password`.
    pub fn open(data: Arc<Vec<u8>>) -> Result<Self, CosError> {
        Self::open_with_password(data, None)
    }

    /// Parse a document, authenticating encrypted ones with `password` (owner or user; `None`
    /// tries the empty password). Fails with `NeedsPassword` / `WrongPassword` as appropriate.
    pub fn open_with_password(data: Arc<Vec<u8>>, password: Option<&str>) -> Result<Self, CosError> {
        Self::open_with_limits(data, password, &OpenLimits::default())
    }

    /// [`open_with_password`](Self::open_with_password) with the caller's limits instead of the
    /// default ones: an app that opens larger files raises them with the size of the file.
    /// [`open_with_same_credentials`](Self::open_with_same_credentials) uses the same limits.
    /// [`reopen_after_save`](Self::reopen_after_save) gives those limits room for the rows and
    /// sections a save adds. The returned document keeps the raised limits.
    pub fn open_with_limits(data: Arc<Vec<u8>>, password: Option<&str>, limits: &OpenLimits) -> Result<Self, CosError> {
        Self::open_as(data, Credentials::Password(password), limits)
    }

    /// Open with a tighter decompression bound for object and cross-reference streams.
    /// Inspection can use this without changing the editing reader's default limit. Such a
    /// document is read-only: objects in a larger object stream read as missing, so the
    /// writers refuse to save it ([`CosError::ReadOnlyLimit`]).
    pub fn open_with_stream_limit(data: Arc<Vec<u8>>, password: Option<&str>, stream_limit: usize) -> Result<Self, CosError> {
        Self::open_with_limits(data, password, &OpenLimits { stream_bytes: stream_limit, ..OpenLimits::default() })
    }

    /// Open `data`, an earlier revision of this file (the bytes a signature covers) or another
    /// save of it, with this document's credentials: an encrypted one must have the same
    /// `/Encrypt` dictionary and `/ID` as this document, whose file key is then reused, so no
    /// password is needed or kept; unencrypted data opens as [`open`](Self::open) does. Data
    /// encrypted differently fails with `NeedsPassword`.
    pub fn open_with_same_credentials(&self, data: Arc<Vec<u8>>) -> Result<Self, CosError> {
        let credentials = match &self.security {
            Some(handler) => Credentials::Handler { handler, id0: self.first_id() },
            None => Credentials::Password(None),
        };
        Self::open_as(data, credentials, &self.limits)
    }

    fn open_as(data: Arc<Vec<u8>>, credentials: Credentials<'_>, limits: &OpenLimits) -> Result<Self, CosError> {
        // Viewers accept files whose header is missing or damaged as long as the body looks
        // like PDF; so do we (a note goes to the repair log).
        let header = find(&data, b"%PDF-", 0, 1024);
        let headerless = header.is_none();
        if headerless && find(&data, b" obj", 0, 4096).is_none() {
            return Err(CosError::NotPdf);
        }
        let header_offset = header.unwrap_or(0);
        let version = match header {
            Some(h) => String::from_utf8_lossy(&data[(h + 5).min(data.len())..(h + 8).min(data.len())]).trim().to_string(),
            None => "1.4".to_string(),
        };
        let mut doc = Document {
            data,
            endstreams: Arc::default(),
            source_identity: Arc::new(()),
            entries: Arc::new(XrefIndex::empty()),
            trailer: Dict::new(),
            revisions: Arc::new(Vec::new()),
            xref_oddities: Arc::default(),
            located: Arc::default(),
            repair_log: Arc::new(Vec::new()),
            unlinked_update: false,
            rebuilt_at_limit: false,
            unsettled_generations: false,
            cache: Arc::default(),
            objstms: Arc::default(),
            object_notes: Arc::default(),
            damaged_ciphertext: Arc::default(),
            jbig2_globals: Arc::default(),
            limits: OpenLimits { stream_bytes: limits.stream_bytes.min(crate::cos::object::MAX_DECODED), ..*limits },
            overlay: BTreeMap::new(),
            next_num: 1,
            header_offset,
            version,
            security: None,
            encrypt_num: None,
            encrypt_members: Arc::default(),
            embedded_files: Arc::default(),
            structure_only: None,
            unfound: Arc::default(),
            encryption_changed: false,
            full_save: false,
            new_id: false,
            out_security: None,
            out_encrypt_num: None,
        };
        let mut log = Vec::new();
        if headerless {
            log.push("the %PDF- header is missing; reading the file as PDF 1.4".into());
        }
        let parsed = doc.read_xref_chain(&mut log);
        let mut authenticated = false;
        // The newest section cut the page tree off from the chain (see `update_cuts_off_the_pages`).
        let mut cut_off = false;
        let ok = match parsed {
            Ok((entries, trailer, revisions, oddities)) => {
                doc.entries = Arc::new(entries);
                doc.trailer = trailer;
                doc.revisions = Arc::new(revisions);
                doc.xref_oddities = Arc::new(oddities);
                doc.fill_xref_gaps(&mut log);
                // Authenticate before checking the catalog: it may sit in an encrypted object
                // stream, which reads as garbage until the key is known.
                if let Some(enc) = doc.trailer.get(b"Encrypt").cloned() {
                    doc.authenticate(&enc, &credentials)?;
                    authenticated = true;
                }
                let catalog = doc.root_is_catalog();
                cut_off = catalog && doc.update_cuts_off_the_pages();
                catalog && !cut_off
            }
            Err(e) => {
                doc.rebuilt_at_limit = is_past_limit(&e);
                log.push(format!("cross-reference data unreadable ({e}); rebuilding from object headers"));
                false
            }
        };
        if cut_off {
            log.push(UNLINKED_UPDATE.into());
            doc.unlinked_update = true;
        } else if !ok && !doc.entries.is_empty() {
            log.push("cross-reference data does not lead to a valid catalog; rebuilding from object headers".into());
        }
        let notes = log.len();
        if !ok {
            doc.reconstruct(&mut log)?;
        }
        // Header generations are plaintext, including in encrypted files. Inspect only the
        // bounded headers, not object bodies, and retain the compact xref representation.
        doc.note_xref_generation_repairs(&mut log);
        doc.repair_log = Arc::new(log);
        // Reconstruction may have found a different trailer: (re)authenticate against it.
        if (!ok || !authenticated)
            && let Some(enc) = doc.trailer.get(b"Encrypt").cloned()
        {
            let without_key = !ok && doc.security.is_none();
            doc.authenticate(&enc, &credentials)?;
            if without_key {
                doc.reconstruct_with_key(&credentials, notes)?;
            }
        }
        // Algorithm 13 (ISO 32000-2 §7.6.4.4.12) says byte 8 of /Perms "should" match
        // /EncryptMetadata: a should, so the file opens and the dictionary decides, as qpdf (which
        // warns), MuPDF and PDFium read it.
        if doc.security.as_deref().is_some_and(crate::crypt::SecurityHandler::perms_metadata_mismatch) {
            Arc::make_mut(&mut doc.repair_log).push(PERMS_MISMATCH.into());
        }
        if Arc::make_mut(&mut doc.entries).remove_exhausted() {
            Arc::make_mut(&mut doc.repair_log).push("skipped exhausted xref object number 4294967295".into());
        }
        let max = doc.entries.max_num();
        let size = u32::try_from(doc.trailer.int(b"Size").unwrap_or(0).max(0)).unwrap_or(u32::MAX);
        if size == u32::MAX {
            Arc::make_mut(&mut doc.repair_log).push("exhausted trailer /Size; new objects use unused object numbers".into());
        }
        doc.next_num = max.saturating_add(1).max(size).max(1);
        Ok(doc)
    }

    /// Whether the chain of cross-reference sections ends at the newest one (no `/Prev`, or one
    /// that isn't an offset) although the file holds earlier sections, and the catalog's `/Pages`
    /// is not among the objects that one section reaches. ISO 32000-2 §7.5.6 and §7.5.8.2 require
    /// the `/Prev`; without it the earlier revisions, page tree and all, are cut off, so the file
    /// is rebuilt from its object headers as a damaged one is (the newest definition of each
    /// object wins), and the repair log says why. (A file whose `/Root` itself is missing is
    /// rebuilt anyway.)
    fn update_cuts_off_the_pages(&self) -> bool {
        if self.revisions.len() != 1 {
            return false;
        }
        let Some(root) = self.root() else { return false };
        let Ok(catalog) = self.try_get_reference(root) else { return false };
        let Object::Dict(catalog) = &*catalog else { return false };
        // The page tree first: the scan for an earlier `startxref` reads the whole file.
        !catalog.get(b"Pages").is_some_and(|pages| matches!(&*self.resolve(pages), Object::Dict(_))) && earlier_sections(&self.data)
    }

    /// Rebuild an encrypted file from its object headers again, now that its key is known. The first
    /// rebuild finds the trailer that names the encryption, but its object streams do not decode
    /// without the key, so the objects in them would read as null. The first `notes` lines of the
    /// repair log were there before that rebuild and stay.
    fn reconstruct_with_key(&mut self, credentials: &Credentials<'_>, notes: usize) -> Result<(), CosError> {
        if self.security.is_none() {
            return Ok(());
        }
        let mut log: Vec<String> = self.repair_log.iter().take(notes).cloned().collect();
        self.reconstruct(&mut log)?;
        self.note_xref_generation_repairs(&mut log);
        self.repair_log = Arc::new(log);
        // The trailer is chosen again, and embedded files are looked for among all objects.
        match self.trailer.get(b"Encrypt").cloned() {
            Some(enc) => self.authenticate(&enc, credentials),
            None => Ok(()),
        }
    }

    /// The encryption dictionary that a trailer's `/Encrypt`, given as `enc`, is or refers to. `None`
    /// when it doesn't exist: [`Self::authenticate`] then reads the file as unencrypted.
    fn encryption_dictionary(&self, enc: &Object) -> Option<Dict> {
        #[cfg(test)]
        super::tests::ENCRYPTION_COPIES.with(|copies| copies.set(copies.get() + 1));
        match enc {
            Object::Ref(r) => self.get(*r).as_dict().cloned(),
            Object::Dict(d) => Some(d.clone()),
            _ => None,
        }
    }

    /// Whether [`Self::encryption_dictionary`] finds a dictionary, without a copy of it: a rebuild asks
    /// this for every trailer in the file.
    pub(super) fn names_encryption_dictionary(&self, enc: &Object) -> bool {
        match enc {
            Object::Ref(r) => self.get(*r).as_dict().is_some(),
            Object::Dict(_) => true,
            _ => false,
        }
    }

    /// Whether the `/Root` of `trailer` is in an object stream that is encrypted. Its data reads as nothing
    /// without the right key.
    fn root_was_decoded_with_the_key(&self, trailer: &Dict) -> bool {
        let Some(XrefEntry::InStream { stream, .. }) = trailer.reference(b"Root").and_then(|r| self.xref_entry(r.num)) else { return false };
        let (Some(handler), Ok(object)) = (self.security.as_deref(), self.try_get(stream)) else { return false };
        matches!(&*object, Object::Stream(s) if crate::cos::security::stream_is_encrypted(self, handler, Some(stream), s))
    }

    /// Give `trailer`, which a rebuild chose with the key known, the `/Encrypt` and `/ID` of the trailer in
    /// use so far, which the key is from. Without them a save would write encrypted objects and not say
    /// so. A trailer that names another encryption dictionary (`named`: its `/Encrypt` is one) keeps its
    /// own, unless its catalog was decoded with this key: another one would make it unreadable.
    pub(super) fn keep_the_encryption_of_the_key(&self, trailer: &mut Dict, named: bool) {
        let Some(key) = self.trailer.get(b"Encrypt") else { return };
        let same = trailer.get(b"Encrypt") == Some(key);
        let own_stays = if same { self.first_id_of(trailer) == self.first_id() } else { named && !self.root_was_decoded_with_the_key(trailer) };
        if own_stays {
            return;
        }
        for k in [&b"Encrypt"[..], b"ID"] {
            match self.trailer.get(k) {
                Some(value) => trailer.set(k.to_vec(), value.clone()),
                None => {
                    trailer.remove(k);
                }
            }
        }
    }

    fn authenticate(&mut self, enc: &Object, credentials: &Credentials<'_>) -> Result<(), CosError> {
        // Authentication can change how the same input is decoded.
        self.source_identity = Arc::new(());
        // A rebuild can choose a trailer with another dictionary than that of the key in use, which would
        // decrypt its strings. They are not encrypted.
        if self.security.take().is_some() {
            self.cache = Arc::default();
        }
        let num = enc.as_ref().map(|r| r.num);
        let Some(dict) = self.encryption_dictionary(enc) else {
            // A dangling /Encrypt: viewers treat the file as unencrypted, and so do we.
            let mut log = self.repair_log.as_ref().clone();
            log.push("the trailer names an /Encrypt dictionary that does not exist; reading the file as unencrypted".into());
            self.repair_log = Arc::new(log);
            self.trailer.remove(b"Encrypt");
            return Ok(());
        };
        let params = crate::cos::security::encrypt_dict(self, &dict);
        let id0 = self.first_id();
        // Read here, while nothing is decrypted yet.
        let members = self.encryption_members(enc);
        let handler = match credentials {
            Credentials::Password(password) => match crate::crypt::SecurityHandler::open(params.clone(), &id0, *password) {
                Ok(handler) => Arc::new(handler),
                // No password, or the empty one: what only the embedded files need isn't asked.
                Err(crate::crypt::CryptError::WrongPassword) => match self.without_password(&dict, params) {
                    Some(handler) if password.is_none_or(str::is_empty) => Arc::new(handler),
                    _ if password.is_none() => return Err(CosError::NeedsPassword),
                    _ => return Err(CosError::WrongPassword),
                },
                Err(other) => return Err(CosError::Security(other.to_string())),
            },
            // The same encryption as the document whose key this is: that key opens it. A handler
            // without the key opens only what it would open by itself.
            Credentials::Handler { handler, id0: known } if *handler.dict() == params && *known == id0 => {
                if !handler.has_key() && !crate::cos::security::efopen_only(self, &dict) {
                    return Err(CosError::NeedsPassword);
                }
                Arc::clone(handler)
            }
            Credentials::Handler { .. } => return Err(CosError::NeedsPassword),
        };
        self.security = Some(handler);
        self.encrypt_num = num;
        self.encrypt_members = Arc::new(members);
        self.damaged_ciphertext = Arc::default();
        // Read with the handler, which an object stream may need, and with no set yet. The scan
        // leaves the data of other streams as stored (see `embedded_file_streams`).
        self.embedded_files = Arc::default();
        if self.security.as_deref().is_some_and(|h| !h.dict().ef_f.is_empty() && h.dict().ef_f != h.dict().stm_f) {
            self.embedded_files = Arc::new(self.embedded_file_streams());
        }
        // Objects read while locating the catalog were read before decryption was possible.
        self.cache = Arc::default();
        self.objstms = Arc::default();
        self.object_notes = Arc::default();
        Ok(())
    }

    /// The handler for a document opened without a password that only its embedded files need
    /// (see [`crate::cos::security::efopen_only`]). Not a repair: ISO 32000-2 §7.6.6 has such a
    /// document open so; [`Document::embedded_files_locked`] tells it.
    fn without_password(&self, dict: &Dict, params: crate::crypt::EncryptDict) -> Option<crate::crypt::SecurityHandler> {
        crate::cos::security::efopen_only(self, dict).then(|| crate::crypt::SecurityHandler::without_key(params)).flatten()
    }

    /// A document opened without the password its embedded files need takes either password
    /// later: with the file key its embedded files decrypt, so what was read as stored is read
    /// again. Refused while an edited stream holds data read as stored, which the key would
    /// encrypt a second time; a save is refused then too, so undoing the edit is the way on.
    fn unlock_embedded_files(&mut self, password: &str) -> Result<(), CosError> {
        let Some(current) = self.security.as_deref() else { return Ok(()) };
        if self.embedded_file_edited_as_stored() {
            return Err(CosError::Security(EMBEDDED_FILE_EDITED.into()));
        }
        let handler = crate::crypt::SecurityHandler::open(current.dict().clone(), &self.first_id(), Some(password)).map_err(|e| match e {
            crate::crypt::CryptError::WrongPassword => CosError::WrongPassword,
            other => CosError::Security(other.to_string()),
        })?;
        self.security = Some(Arc::new(handler));
        self.source_identity = Arc::new(());
        self.cache = Arc::default();
        self.objstms = Arc::default();
        self.damaged_ciphertext = Arc::default();
        Ok(())
    }

    /// Whether an edit holds embedded-file data read as stored, still encrypted, in a document
    /// opened without the password its embedded files need. Until it is undone the password can't
    /// be given ([`Document::unlock`]) and the document can't be saved.
    pub(crate) fn embedded_file_edited_as_stored(&self) -> bool {
        self.embedded_files_locked()
            && self.overlay_entries().any(|(num, _, o)| matches!(o.as_deref(), Some(Object::Stream(s)) if self.reads_as_stored_at(num, s)))
    }

    /// Whether the document opened without the password its embedded files need (`/AuthEvent
    /// /EFOpen`): their data is held, and saved, as stored, and isn't to be read as the files.
    pub fn embedded_files_locked(&self) -> bool {
        self.security.as_deref().is_some_and(|h| !h.has_key())
    }

    /// Whether `s`, a stream of this document, holds encrypted data that reads as stored because the
    /// document opened without the password its embedded files need (see
    /// [`Document::embedded_files_locked`]). Such data isn't the file it encrypts.
    ///
    /// Told from the stream's dictionary alone, which says it is an embedded file only through
    /// `/Type /EmbeddedFile`, an optional entry (ISO 32000-2 Table 44). For a stream that is an
    /// object of this document, [`Document::reads_as_stored_at`] also knows the embedded files
    /// that leave it out.
    pub fn reads_as_stored(&self, s: &crate::cos::Stream) -> bool {
        self.security.as_deref().is_some_and(|h| crate::cos::security::stream_reads_as_stored(self, h, None, s))
    }

    /// [`Document::reads_as_stored`] for `s`, object `num` of this document: a stream a file
    /// specification's `/EF` refers to is an embedded file, whether or not it says `/Type
    /// /EmbeddedFile` (ISO 32000-2 §7.11.4), and `/EFF` applies to it (§7.6.5).
    pub fn reads_as_stored_at(&self, num: u32, s: &crate::cos::Stream) -> bool {
        self.security.as_deref().is_some_and(|h| crate::cos::security::stream_reads_as_stored(self, h, Some(num), s))
    }

    /// Whether object `num` of the file is one a file specification's `/EF` refers to, which
    /// matters only when `/EFF` and `/StmF` differ (see [`Document::embedded_file_streams`]). An
    /// object added by an edit is told by its `/Type`.
    pub(crate) fn is_embedded_file_stream(&self, num: u32) -> bool {
        self.embedded_files.contains(&num)
    }

    /// The objects of the file a file specification's `/EF` refers to (ISO 32000-2 §7.11.4): its
    /// embedded file streams, which `/EFF` encrypts whatever their `/Type` says (§7.6.5; `/Type` is
    /// optional, Table 44). A file specification can be anywhere (a name tree, an annotation, an
    /// `/AF` array, an action), so every object of the file is read, once and without the editing
    /// caches, and what is nested in it is walked without recursion: cycles and nesting cost no
    /// more than the objects' size. A reference that doesn't resolve to an object of the file (a
    /// number it doesn't have, or a generation the object doesn't take, which is null, ISO 32000-2
    /// §7.3.10) is left out, so the set is no larger than the file's object count; so is the
    /// number the writer gives the object streams it builds.
    fn embedded_file_streams(&self) -> HashSet<u32> {
        let container = |num: u32| match self.entries.lookup(num, &self.data) {
            Some(super::xref::XrefEntry::InStream { stream, .. }) => Some(stream),
            _ => None,
        };
        // Read grouped by the object stream that holds them: the reader keeps few decoded object
        // streams, so members read in number order, where two large streams interleave, would
        // decode one of them again for nearly every member. Grouped, each is decoded once a pass.
        let mut numbers = self.entries.object_numbers(&self.data);
        numbers.sort_by_cached_key(|&num| (container(num), num));
        let is_object = |r: ObjRef| r.num != u32::MAX && self.reference_matches(r);
        let mut reader = self.object_reader();
        // The scan reads dictionaries and references, not stream data: a stream is not decrypted
        // here (a load would decrypt it in full, and the first real read does it again), except
        // an object stream, whose members the scan reads.
        let containers = numbers.iter().filter_map(|&num| container(num)).collect();
        reader.document.structure_only = Some(Arc::new(containers));
        let mut found = HashSet::new();
        // The `/EF` dictionaries given by reference already queued: file specifications can share
        // one, and each is scanned once however many name it.
        let mut scanned = HashSet::new();
        let mut add = |ef: &Dict| {
            for (_, v) in ef.iter() {
                if let Object::Ref(r) = v
                    && is_object(*r)
                {
                    found.insert(r.num);
                }
            }
        };
        // The `/EF` dictionaries given by reference, read after every object has been, in a pass
        // grouped as that one is.
        let mut by_ref = Vec::new();
        for &num in &numbers {
            let object = reader.get(ObjRef::new(num, reader.document.generation(num)));
            let mut pending = vec![&*object];
            while let Some(o) = pending.pop() {
                let d = match o {
                    Object::Array(a) => {
                        pending.extend(a);
                        continue;
                    }
                    Object::Dict(d) => d,
                    Object::Stream(s) => &s.dict,
                    _ => continue,
                };
                match d.get(b"EF") {
                    Some(Object::Dict(ef)) => add(ef),
                    Some(Object::Ref(r)) if scanned.insert(*r) => by_ref.push(*r),
                    _ => {}
                }
                pending.extend(d.iter().map(|(_, v)| v));
            }
        }
        by_ref.sort_by_cached_key(|r| (container(r.num), r.num, r.generation));
        for r in by_ref {
            if let Object::Dict(ef) = &*reader.get(r) {
                add(ef);
            }
        }
        found
    }

    /// The first file identifier, part of the encryption key (empty when there is none).
    fn first_id(&self) -> Vec<u8> {
        self.first_id_of(&self.trailer)
    }

    /// [`Self::first_id`] of `trailer`.
    fn first_id_of(&self, trailer: &Dict) -> Vec<u8> {
        let id = trailer.get(b"ID").map(|id| self.resolve(id));
        let first = id.as_deref().and_then(Object::as_array).and_then(|a| a.first()).map(|s| self.resolve(s));
        first.as_deref().and_then(Object::as_string).map(|s| s.bytes.clone()).unwrap_or_default()
    }

    /// The objects `/Encrypt`, given as `enc`, and `/ID` refer to, the ones they refer to, and so
    /// on, up to [`MAX_ENCRYPT_MEMBERS`]. Their strings aren't encrypted (ISO 32000-2 §7.6.2): the
    /// key is made from them, so they have to read as stored, and stay so. A number with no object
    /// behind it, and a stream, which those dictionaries never hold, isn't one: an object added
    /// under that number later, or a page's content a hostile `/Encrypt` names, is encrypted.
    fn encryption_members(&self, enc: &Object) -> HashSet<u32> {
        let mut pending = Vec::new();
        crate::cos::writer::collect_refs(enc, &mut |r| pending.push(r));
        if let Some(id) = self.trailer.get(b"ID") {
            crate::cos::writer::collect_refs(id, &mut |r| pending.push(r));
        }
        let mut members = HashSet::new();
        while let Some(r) = pending.pop() {
            if members.len() >= MAX_ENCRYPT_MEMBERS || members.contains(&r.num) {
                continue;
            }
            let held = self.get(r);
            if matches!(&*held, Object::Null | Object::Stream(_)) {
                continue;
            }
            members.insert(r.num);
            crate::cos::writer::collect_refs(&held, &mut |x| pending.push(x));
        }
        members
    }

    /// Whether object `num` is written as it is held, being one of [`Document::encryption_members`],
    /// unedited, and the save writing the same `/Encrypt`. What was edited or added is encrypted
    /// whatever its number.
    pub(crate) fn stored_as_is(&self, num: u32) -> bool {
        !self.encryption_changed && !self.is_edited(num) && self.encrypt_members.contains(&num)
    }

    /// Lift the restrictions of a document opened with its user password by entering the
    /// owner (permissions) password (§7.6.4). Fails with `WrongPassword` for any other
    /// password. Does nothing when the document is unencrypted or already opened as owner.
    /// Both passwords unlock the same file key, so nothing read so far is decoded again.
    pub fn unlock(&mut self, password: &str) -> Result<(), CosError> {
        let Some(current) = self.security.as_deref() else { return Ok(()) };
        if !current.has_key() {
            return self.unlock_embedded_files(password);
        }
        if current.auth() == crate::crypt::Auth::Owner {
            return Ok(());
        }
        let owner = current.authenticate_owner(&self.first_id(), password).map_err(|e| match e {
            crate::crypt::CryptError::WrongPassword => CosError::WrongPassword,
            other => CosError::Security(other.to_string()),
        })?;
        self.security = Some(Arc::new(owner));
        Ok(())
    }

    /// The security handler, when the document is encrypted.
    pub fn security(&self) -> Option<&crate::crypt::SecurityHandler> {
        self.security.as_deref()
    }

    /// What the opening password allows (`None` for unencrypted documents: everything).
    pub fn permissions(&self) -> Option<crate::crypt::Permissions> {
        self.security().map(|s| s.permissions())
    }

    /// Make the next save a full rewrite: earlier revisions (which still hold what an edit
    /// removed) must not stay in the file. Redaction requires this.
    pub fn require_full_save(&mut self) {
        self.full_save = true;
    }

    /// Like [`Document::require_full_save`], and the rewritten file also gets a new file identifier
    /// (`/ID`), so that a redacted or sanitized copy never claims to be its source (ISO 32000-2
    /// §14.4). An encrypted file keeps the first string of its identifier, which its key depends on.
    pub fn require_full_save_with_new_id(&mut self) {
        self.full_save = true;
        self.new_id = true;
    }

    /// The next save must rewrite the whole file (see [`Document::require_full_save`]).
    /// Repair-aware edits retaining two accepted generations cannot use one incremental slot.
    pub fn full_save_required(&self) -> bool {
        self.full_save || self.overlay.values().any(|slot| matches!(slot, Slot::RepairedSet(..)))
    }

    /// The next full save gives the file a new identifier (see [`Document::require_full_save_with_new_id`]).
    pub fn new_id_required(&self) -> bool {
        self.new_id
    }

    /// Security was set or removed since the document was opened (the next save applies it).
    pub fn encryption_changed(&self) -> bool {
        self.encryption_changed
    }

    /// The handler used to write: the new one after `set_encryption` / `remove_encryption`,
    /// otherwise the one the document was opened with.
    pub(crate) fn output_security(&self) -> (Option<&crate::crypt::SecurityHandler>, Option<u32>) {
        if self.encryption_changed { (self.out_security.as_deref(), self.out_encrypt_num) } else { (self.security.as_deref(), self.encrypt_num) }
    }

    /// The security the next save writes: protection applied with `set_encryption`, none after
    /// `remove_encryption`, otherwise the security the document was opened with.
    pub fn output_handler(&self) -> Option<&crate::crypt::SecurityHandler> {
        self.output_security().0
    }

    /// Protect the document with a password (§7.6.4). Takes effect on the next save, which is
    /// always a full rewrite. Returns the handler (authenticated as owner).
    ///
    /// The legacy RC4 schemes are refused (RC4 is broken, `RFC 7465`): [`Self::set_encryption_legacy`]
    /// writes them for a file an old reader must open.
    pub fn set_encryption(&mut self, params: &crate::crypt::NewEncryption) -> Result<(), CosError> {
        self.set_encryption_with(params, false)
    }

    /// [`Self::set_encryption`] with the legacy RC4-40 and RC4-128 schemes allowed. Pass it only
    /// for a file that must stay readable by a reader without AES.
    pub fn set_encryption_legacy(&mut self, params: &crate::crypt::NewEncryption) -> Result<(), CosError> {
        self.set_encryption_with(params, true)
    }

    fn set_encryption_with(&mut self, params: &crate::crypt::NewEncryption, legacy: bool) -> Result<(), CosError> {
        // The file identifier is part of the key; make sure it exists and keep it.
        let id = self.trailer.get(b"ID").map(|id| self.resolve(id));
        let id0 = match id.as_deref() {
            Some(Object::Array(a)) if a.len() == 2 => self.first_id(),
            _ => {
                let id = crate::crypt::file_id(&params.seed);
                let s = Object::String(crate::cos::PdfString { bytes: id.clone(), hex: true });
                self.trailer.set(b"ID".to_vec(), Object::Array(vec![s.clone(), s]));
                id
            }
        };
        let built = if legacy { crate::crypt::create_legacy(params, &id0) } else { crate::crypt::create(params, &id0) };
        let h = built.map_err(|e| CosError::Security(e.to_string()))?;
        let d = h.dict();
        let s = |b: &[u8]| Object::String(crate::cos::PdfString { bytes: b.to_vec(), hex: true });
        let mut e = Dict::new();
        e.set(b"Filter".to_vec(), Object::name("Standard"));
        e.set(b"V".to_vec(), Object::Int(d.v));
        e.set(b"R".to_vec(), Object::Int(d.r));
        e.set(b"Length".to_vec(), Object::Int(d.length_bits));
        e.set(b"O".to_vec(), s(&d.o));
        e.set(b"U".to_vec(), s(&d.u));
        e.set(b"P".to_vec(), Object::Int(i64::from(d.p)));
        if d.v >= 4 {
            let mut cf = Dict::new();
            let mut std_cf = Dict::new();
            std_cf.set(b"Type".to_vec(), Object::name("CryptFilter"));
            // Length in bytes, as the standard security handler writes it (Table 25).
            let (cfm, len) = match d.crypt_filters.first().map(|(_, m)| *m) {
                Some(crate::crypt::Method::Rc4) => ("V2", 16),
                Some(crate::crypt::Method::Aes128) => ("AESV2", 16),
                _ => ("AESV3", 32),
            };
            std_cf.set(b"CFM".to_vec(), Object::name(cfm));
            std_cf.set(b"Length".to_vec(), Object::Int(len));
            std_cf.set(b"AuthEvent".to_vec(), Object::name("DocOpen"));
            cf.set(b"StdCF".to_vec(), Object::Dict(std_cf));
            e.set(b"CF".to_vec(), Object::Dict(cf));
            e.set(b"StmF".to_vec(), Object::name("StdCF"));
            e.set(b"StrF".to_vec(), Object::name("StdCF"));
            if !d.encrypt_metadata {
                e.set(b"EncryptMetadata".to_vec(), Object::Bool(false));
            }
        }
        if d.v >= 5 {
            e.set(b"OE".to_vec(), s(&d.oe));
            e.set(b"UE".to_vec(), s(&d.ue));
            e.set(b"Perms".to_vec(), s(&d.perms));
        }
        // Declared first: a catalog that cannot take the declaration leaves `/Encrypt` unchanged.
        if let Some(needs) = encryption_version(d) {
            self.declare_encryption_version(needs)?;
        }
        if let Some(Object::Ref(old)) = self.trailer.get(b"Encrypt").cloned() {
            self.free(old);
        }
        let r = self.add(e);
        self.trailer.set(b"Encrypt".to_vec(), Object::Ref(r));
        // Objects are still read with the original handler; saves use the new one.
        self.out_security = Some(Arc::new(h));
        self.out_encrypt_num = Some(r.num);
        self.encryption_changed = true;
        Ok(())
    }

    /// Remove password protection (requires the document to be open — any authenticated
    /// password; callers should require the owner password, §7.6.4). Applied by a full save.
    pub fn remove_encryption(&mut self) {
        if let Some(Object::Ref(r)) = self.trailer.get(b"Encrypt").cloned() {
            self.free(r);
        }
        self.trailer.remove(b"Encrypt");
        self.out_security = None;
        self.out_encrypt_num = None;
        self.encryption_changed = true;
    }

    /// Decrypt a freshly parsed indirect object if the document is encrypted.
    pub(super) fn decrypted(&self, id: ObjRef, o: Object) -> Object {
        if let (Some(containers), Object::Stream(s)) = (&self.structure_only, &o)
            && !containers.contains(&id.num)
            && !matches!(s.dict.get(b"Type"), Some(Object::Name(t)) if t.as_slice() == b"ObjStm")
        {
            return o;
        }
        match &self.security {
            Some(h) if Some(id.num) != self.encrypt_num && !self.encrypt_members.contains(&id.num) => {
                crate::cos::security::transform(self, h, &o, id.num, id.num, id.generation, crate::cos::security::Pass::Decrypt)
            }
            _ => o,
        }
    }

    /// Make the file say the PDF version its new encryption needs (see [`encryption_version`]).
    /// A version only ever goes up: the header is raised when neither it nor the catalog
    /// `/Version` reaches `needs.version` (§7.7.2: the later of the two applies), and a catalog
    /// `/Version` below it is raised too, since an extension's `/BaseVersion` may not exceed
    /// either (§7.12.4). The header suffices because a change of security is always saved in full.
    /// Before PDF 2.0, repair malformed Adobe extension entries. Keep existing `/ADBE` arrays
    /// and dictionaries against later, readable base versions and raise the version to PDF 2.0.
    fn declare_encryption_version(&mut self, needs: EncryptionVersion) -> Result<(), CosError> {
        let root = self.root();
        let catalog = root.map(|r| self.get(r));
        let catalog = catalog.as_deref().and_then(Object::as_dict);
        let catalog_version = catalog.and_then(|c| c.get(b"Version")).map(|v| self.resolve(v)).and_then(|v| v.as_name().and_then(parse_version));
        let header = parse_version(self.version().as_bytes());
        let declared = header.max(catalog_version);
        let mut version = needs.version;
        let mut catalog_update = Vec::new();
        // PDF 2.0 defines the encryption itself (Table 20 `V 5`). Earlier files declare the
        // Adobe extension, repairing malformed entries, or declare PDF 2.0 for existing arrays
        // and dictionaries against a later, readable base version.
        if let Some(level) = needs.adbe_extension_level.filter(|_| declared < Some((2, 0))) {
            match self.with_adbe_extension(catalog.and_then(|c| c.get(b"Extensions")), level) {
                AdbeExtension::Declared => {}
                AdbeExtension::Write(extensions) => catalog_update.push((b"Extensions".to_vec(), Object::Dict(extensions))),
                AdbeExtension::RequiresPdf2(repaired) => {
                    version = (2, 0);
                    if let Some(extensions) = repaired {
                        catalog_update.push((b"Extensions".to_vec(), Object::Dict(extensions)));
                    }
                }
            }
        }
        let name = format!("{}.{}", version.0, version.1);
        if catalog_version.is_some_and(|v| v < version) {
            catalog_update.push((b"Version".to_vec(), Object::name(&name)));
        }
        if let Some(root) = root.filter(|_| !catalog_update.is_empty()) {
            self.update_dict(root, |c| {
                for (key, value) in catalog_update {
                    c.set(key, value);
                }
            })?;
        }
        if declared < Some(version) {
            self.set_version(name);
        }
        Ok(())
    }

    /// Return the catalog's `/Extensions` with an Adobe extension of at least `level` against
    /// base version 1.7 (§7.12), or [`AdbeExtension::Declared`] if it already declares that level.
    /// Replace a non-dictionary `/Extensions` or an `/ADBE` that is neither a dictionary nor an
    /// array. Replace an `/ADBE` dictionary whose `/BaseVersion` is missing, unreadable, earlier
    /// than 1.7 or later than 2.0. Keep a dictionary against a base version after 1.7, up to 2.0,
    /// with an integer `/ExtensionLevel`, and return [`AdbeExtension::RequiresPdf2`]. From an
    /// `/ADBE` array (§7.12.2), drop members that are not dictionaries against a readable base
    /// version up to 2.0 with an integer `/ExtensionLevel` (Table 49); keep the rest and
    /// return [`AdbeExtension::RequiresPdf2`], or replace the array when none are left. Keep other
    /// developers' entries in an existing `/Extensions` dictionary, and return
    /// [`AdbeExtension::RequiresPdf2`] when one of them is an array, even beside an `/ADBE` that
    /// already declares the level. A null `/Extensions` or
    /// `/ADBE` counts as missing (§7.3.9).
    fn with_adbe_extension(&self, extensions: Option<&Object>, level: i64) -> AdbeExtension {
        let mut extensions = match extensions.map(|e| self.resolve(e)).filter(|e| !matches!(&**e, Object::Null)) {
            None => Dict::new(),
            Some(e) => match e.as_dict() {
                Some(d) => d.clone(),
                None => Dict::new(),
            },
        };
        let base = |d: &Dict| d.get(b"BaseVersion").map(|b| self.resolve(b)).and_then(|b| b.as_name().and_then(parse_version));
        // `/ExtensionLevel` is a required integer (Table 49).
        let extension_level = |d: &Dict| match d.get(b"ExtensionLevel").map(|l| self.resolve(l)).as_deref() {
            Some(Object::Int(at)) => Some(*at),
            _ => None,
        };
        let reaches = |o: &Object| {
            let o = self.resolve(o);
            o.as_dict().is_some_and(|d| base(d) == Some((1, 7)) && extension_level(d).is_some_and(|at| at >= level))
        };
        // Another developer's extension array also needs PDF 2.0 (§7.12.2).
        let other_arrays =
            |extensions: &Dict| extensions.iter().any(|(k, v)| k.as_slice() != b"ADBE" && matches!(&*self.resolve(v), Object::Array(_)));
        let mut adbe = Dict::new();
        adbe.set(b"BaseVersion".to_vec(), Object::name("1.7"));
        adbe.set(b"ExtensionLevel".to_vec(), Object::Int(level));
        let mut dropped = false;
        let entry = match extensions.get(b"ADBE").map(|a| self.resolve(a)).filter(|a| !matches!(&**a, Object::Null)) {
            None => Object::Dict(adbe),
            Some(existing) => match &*existing {
                Object::Dict(_) if reaches(&existing) => {
                    return if other_arrays(&extensions) { AdbeExtension::RequiresPdf2(None) } else { AdbeExtension::Declared };
                }
                // A lower Adobe level against 1.7 is raised: levels only grow over time and each
                // includes the earlier ones (§7.12.5).
                Object::Dict(d) if base(d) == Some((1, 7)) => {
                    let mut d = d.clone();
                    d.set(b"ExtensionLevel".to_vec(), Object::Int(level));
                    Object::Dict(d)
                }
                Object::Dict(d) if base(d).is_some_and(|b| b > (1, 7) && b <= (2, 0)) && extension_level(d).is_some() => {
                    return AdbeExtension::RequiresPdf2(None);
                }
                // Keep the array members that are dictionaries against a readable base version up
                // to 2.0 with an integer `/ExtensionLevel`; a `/BaseVersion` may not exceed the
                // file's version (§7.12.4).
                Object::Array(members) => {
                    let kept: Vec<Object> = members
                        .iter()
                        .filter(|m| self.resolve(m).as_dict().is_some_and(|d| base(d).is_some_and(|b| b <= (2, 0)) && extension_level(d).is_some()))
                        .cloned()
                        .collect();
                    if kept.is_empty() {
                        Object::Dict(adbe)
                    } else if kept.len() == members.len() {
                        return AdbeExtension::RequiresPdf2(None);
                    } else {
                        dropped = true;
                        Object::Array(kept)
                    }
                }
                _ => Object::Dict(adbe),
            },
        };
        extensions.set(b"ADBE".to_vec(), entry);
        if dropped || other_arrays(&extensions) { AdbeExtension::RequiresPdf2(Some(extensions)) } else { AdbeExtension::Write(extensions) }
    }
}

/// What [`Document::with_adbe_extension`] found in the catalog's `/Extensions`.
enum AdbeExtension {
    /// It already declares the extension level.
    Declared,
    /// The `/Extensions` dictionary to write, including any repaired entries.
    Write(Dict),
    /// An existing `/ADBE` array or dictionary against a base version after 1.7, up to 2.0,
    /// requires PDF 2.0, as does another developer's extension array. Holds the `/Extensions`
    /// dictionary to write when entries were repaired.
    RequiresPdf2(Option<Dict>),
}

/// The repair-log line for an R5/R6 `/Perms` whose byte 8 isn't the `T` or `F` `/EncryptMetadata`
/// gives (Algorithm 13, ISO 32000-2 §7.6.4.4.12).
pub(super) const PERMS_MISMATCH: &str =
    "the encryption dictionary's /Perms disagrees with its /EncryptMetadata (Algorithm 13); metadata is read as /EncryptMetadata says";

/// The repair-log line for a file rebuilt because its last update has no `/Prev`.
const UNLINKED_UPDATE: &str = "the file's last update has no /Prev link to its earlier revisions, so their objects (the page tree among them) are unreachable through the cross-reference chain; rebuilding from object headers";

/// What a file must declare to use an encryption.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EncryptionVersion {
    /// The PDF version (major, minor) that introduced it.
    version: (u32, u32),
    /// The Adobe extension level against PDF 1.7 that added it before PDF 2.0, if any.
    adbe_extension_level: Option<i64>,
}

/// The PDF version an encryption needs (ISO 32000-2 Table 20 `V`, Table 25 `CFM`): 40-bit RC4
/// (`V 1`) PDF 1.3, longer RC4 keys (`V 2`) PDF 1.4, crypt filters (`V 4`) PDF 1.5, `AESV2` PDF
/// 1.6, and `V 5` (AES-256, `R 6`) PDF 2.0, which a PDF 1.7 file declares as Adobe extension
/// level 8 (§7.12). The levels are the ones qpdf's manual gives for each encryption it writes.
fn encryption_version(d: &crate::crypt::EncryptDict) -> Option<EncryptionVersion> {
    let plain = |minor| Some(EncryptionVersion { version: (1, minor), adbe_extension_level: None });
    match d.v {
        5.. => Some(EncryptionVersion { version: (1, 7), adbe_extension_level: Some(8) }),
        4 if d.crypt_filters.iter().any(|(_, m)| *m == crate::crypt::Method::Aes128) => plain(6),
        4 => plain(5),
        2 | 3 => plain(4),
        _ => plain(3),
    }
}

/// A PDF version name or header version (`1.7`, `2.0`) as (major, minor): two integers with a
/// period between them (§7.12.4 NOTE), not a real number. `None` for anything else.
fn parse_version(v: &[u8]) -> Option<(u32, u32)> {
    let v = std::str::from_utf8(v).ok()?;
    let (major, minor) = v.split_once('.')?;
    let digits = |s: &str| if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) { s.parse::<u32>().ok() } else { None };
    Some((digits(major)?, digits(minor)?))
}

/// Whether `data` has more than one `startxref`: an update was appended to it, or it is
/// linearized (whose first-page section links to the main one).
fn earlier_sections(data: &[u8]) -> bool {
    find(data, b"startxref", 0, data.len()).and_then(|at| find(data, b"startxref", at.saturating_add(9), data.len())).is_some()
}
