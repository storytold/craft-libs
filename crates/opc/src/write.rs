//! Writing a package.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, Write};

use craft_xml::Writer;

use crate::name::{normalize, rels_path};
use crate::{CT_RELATIONSHIPS, Error, NS_CONTENT_TYPES, NS_RELATIONSHIPS, RT_BASE, SeekablePackage};

/// How an entry is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    Deflate,
    Store,
}

/// [`Compression::Store`] for a name whose extension says the data is already compressed
/// (pictures, video, audio, archives), which gains nothing from deflate; otherwise
/// [`Compression::Deflate`].
pub fn compression_for(name: &str) -> Compression {
    const PACKED: [&str; 19] =
        ["png", "jpg", "jpeg", "gif", "webp", "mp4", "m4v", "m4a", "mov", "mp3", "wmv", "wma", "avi", "ogg", "webm", "zip", "docx", "xlsx", "pptx"];
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    if PACKED.iter().any(|p| ext.eq_ignore_ascii_case(p)) { Compression::Store } else { Compression::Deflate }
}

/// A ZIP archive being written. The output is deterministic: deflate level 6 and the same
/// (1980) timestamp on every entry.
#[derive(Default)]
pub struct ZipOut {
    zip: craft_zip::Writer,
}

impl ZipOut {
    pub fn new() -> ZipOut {
        ZipOut::default()
    }

    /// Adds an entry. The caller keeps names unique.
    pub fn add(&mut self, name: &str, data: &[u8], compression: Compression) -> Result<(), Error> {
        let compression = match compression {
            Compression::Deflate => craft_zip::Compression::Deflated,
            Compression::Store => craft_zip::Compression::Stored,
        };
        self.zip.add(name, data, compression).map_err(crate::zip_error)
    }

    pub fn finish(self) -> Result<Vec<u8>, Error> {
        self.zip.finish().map_err(crate::zip_error)
    }
}

/// A ZIP archive of `entries` in order, each stored as [`compression_for`] its name says.
pub fn zip_entries(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, Error> {
    let mut zip = ZipOut::new();
    for (name, bytes) in entries {
        zip.add(name, bytes, compression_for(name))?;
    }
    zip.finish()
}

/// One relationship being written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelOut {
    pub id: String,
    /// The full relationship type URI.
    pub ty: String,
    pub target: String,
    pub external: bool,
}

/// The relationships being built for one part. Ids are `rId1`, `rId2`… in the order added.
#[derive(Clone, Debug, Default)]
pub struct RelsOut {
    pub items: Vec<RelOut>,
    /// (type, target, external) → id of the first relationship made for it.
    added: HashMap<(String, String, bool), String>,
}

fn full_type(kind: &str) -> String {
    if kind.starts_with("http") { kind.to_string() } else { format!("{RT_BASE}{kind}") }
}

impl RelsOut {
    /// Adds a relationship, or reuses the one already made for this type, target and mode.
    /// `kind` is a full type URI or a last segment of the standard namespace ([`RT_BASE`]).
    /// Returns its id.
    pub fn add(&mut self, kind: &str, target: &str, external: bool) -> String {
        let key = (full_type(kind), target.to_string(), external);
        match self.added.get(&key) {
            Some(id) => id.clone(),
            None => self.add_new(kind, target, external),
        }
    }

    /// Always adds a new relationship, even if an identical one exists. [`RelsOut::add`] reuses
    /// the first relationship for a target, whichever call made it.
    pub fn add_new(&mut self, kind: &str, target: &str, external: bool) -> String {
        let ty = full_type(kind);
        let id = format!("rId{}", self.items.len() + 1);
        self.added.entry((ty.clone(), target.to_string(), external)).or_insert_with(|| id.clone());
        self.items.push(RelOut { id: id.clone(), ty, target: target.to_string(), external });
        id
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The relationships part.
    pub fn to_xml(&self) -> Vec<u8> {
        let mut w = Writer::document();
        w.open("Relationships", &[("xmlns", NS_RELATIONSHIPS)]);
        for r in &self.items {
            w.tag("Relationship")
                .attr("Id", &r.id)
                .attr("Type", &r.ty)
                .attr("Target", &r.target)
                .attr_opt("TargetMode", r.external.then_some("External"))
                .empty();
        }
        w.into_bytes()
    }
}

/// A package being written: parts, their content types, and `[Content_Types].xml` as the first
/// entry.
pub struct PackageOut {
    files: Vec<(String, PartOut, Compression)>,
    /// The normalized names of `files`, for [`PackageOut::claim`].
    names: HashSet<String>,
    defaults: Vec<(String, String)>,
    overrides: Vec<(String, String)>,
}

/// What a part being written holds.
enum PartOut {
    Bytes(Vec<u8>),
    /// A part of the source package, copied as it is stored ([`PackageOut::copy`]).
    Copy(String),
}

impl Default for PackageOut {
    fn default() -> PackageOut {
        PackageOut {
            files: Vec::new(),
            names: HashSet::new(),
            defaults: vec![("rels".into(), CT_RELATIONSHIPS.into()), ("xml".into(), "application/xml".into())],
            overrides: Vec::new(),
        }
    }
}

impl PackageOut {
    /// Adds an XML part with a content type Override.
    pub fn xml_part(&mut self, name: &str, content_type: &str, data: Vec<u8>) {
        if !self.claim(name) {
            return;
        }
        self.overrides.push((format!("/{name}"), content_type.to_string()));
        self.files.push((name.to_string(), PartOut::Bytes(data), Compression::Deflate));
    }

    /// Adds (or replaces) the relationships part of `part`; of the package itself for `""`.
    /// Nothing is written for no relationships.
    pub fn rels(&mut self, part: &str, rels: &RelsOut) {
        if rels.is_empty() {
            return;
        }
        let path = rels_path(part);
        let key = normalize(&path);
        // Found by normalized name, as `write` keeps only the first of a name in any case.
        let existing = if self.names.contains(&key) { self.files.iter_mut().find(|(name, ..)| normalize(name) == key) } else { None };
        match existing {
            Some(existing) => {
                existing.1 = PartOut::Bytes(rels.to_xml());
                // The part is relationships now: the `rels` Default types it, not what it was added with.
                self.overrides.retain(|(name, _)| normalize(name) != key);
            }
            None => {
                self.names.insert(key);
                self.files.push((path, PartOut::Bytes(rels.to_xml()), Compression::Deflate));
            }
        }
    }

    /// Adds a part with no content type entry of its own: one the `rels` and `xml` Defaults
    /// cover.
    pub fn raw(&mut self, name: &str, data: Vec<u8>) {
        self.names.insert(normalize(name));
        self.files.push((name.to_string(), PartOut::Bytes(data), compression_for(name)));
    }

    /// Adds a binary part. Its extension gets a Default content type; when the extension
    /// already has another, the part gets an Override.
    pub fn binary(&mut self, name: &str, content_type: &str, data: Vec<u8>) {
        if !self.claim(name) {
            return;
        }
        self.binary_type(name, content_type);
        self.files.push((name.to_string(), PartOut::Bytes(data), compression_for(name)));
    }

    /// Adds binary part `name`, typed as [`PackageOut::binary`] types it, whose bytes are part
    /// `from` of the source package [`PackageOut::finish_to`] is given: copied as they are stored,
    /// never held in memory, so a large picture or video kept from the file being saved costs
    /// nothing to write. [`PackageOut::finish`] refuses a package with such a part.
    pub fn copy(&mut self, name: &str, content_type: &str, from: &str) {
        if !self.claim(name) {
            return;
        }
        self.binary_type(name, content_type);
        self.files.push((name.to_string(), PartOut::Copy(from.to_string()), compression_for(name)));
    }

    /// Notes part `name`, or `false` when there is one of that name already (in any case). Only
    /// the first part of a name is written ([`PackageOut::finish`]), so a later one must not
    /// register a content type either: an Override for it would name the part that is kept.
    fn claim(&mut self, name: &str) -> bool {
        let new = self.names.insert(normalize(name));
        if !new {
            log::warn!("opc: part {name} written twice; keeping the first");
        }
        new
    }

    /// A Default content type for the extension of `name`, or an Override when the extension
    /// already has another.
    fn binary_type(&mut self, name: &str, content_type: &str) {
        let ext = name.rsplit('.').next().unwrap_or("bin").to_ascii_lowercase();
        if !self.defaults.iter().any(|(e, _)| *e == ext) {
            self.defaults.push((ext, content_type.to_string()));
        } else if !self.defaults.iter().any(|(e, c)| *e == ext && c == content_type) {
            self.overrides.push((format!("/{name}"), content_type.to_string()));
        }
    }

    /// `[Content_Types].xml` for what has been added.
    pub fn content_types_xml(&self) -> Vec<u8> {
        let mut w = Writer::document();
        w.open("Types", &[("xmlns", NS_CONTENT_TYPES)]);
        for (e, c) in &self.defaults {
            w.empty("Default", &[("Extension", e), ("ContentType", c)]);
        }
        for (p, c) in &self.overrides {
            w.empty("Override", &[("PartName", p), ("ContentType", c)]);
        }
        w.into_bytes()
    }

    /// The archive. A second part under a name already written (in any case) is left out with
    /// a logged warning: entry names must be unique, or readers reject the package or resolve
    /// it differently. A part added with [`PackageOut::copy`] is an error: it needs the source,
    /// which [`PackageOut::finish_to`] takes.
    pub fn finish(self) -> Result<Vec<u8>, Error> {
        if let Some((name, ..)) = self.files.iter().find(|(_, part, _)| matches!(part, PartOut::Copy(_))) {
            return Err(Error::Write(format!("{name} is copied from a source package; write with finish_to")));
        }
        let mut zip = craft_zip::Writer::new();
        self.write(&mut zip, None::<&mut SeekablePackage<std::io::Empty>>)?;
        zip.finish().map_err(crate::zip_error)
    }

    /// The archive, written to `destination` (a file) as [`PackageOut::finish`] writes it, with
    /// each part added by [`PackageOut::copy`] copied from `source` as it is stored. Only the
    /// parts added in memory are held in memory. Returns the destination.
    ///
    /// A part `source` doesn't have, whose stored bytes run past its end, or whose stored bytes
    /// overlap those of another part already copied (two names for one payload) is an error, so
    /// the parts copied, each source part counted once, are never larger than `source`. Write
    /// to a new file and replace the old one once this succeeds: `source` must stay readable, and
    /// unchanged, until it returns.
    pub fn finish_to<W: Write + Seek, R: Read + Seek>(self, destination: W, source: &mut SeekablePackage<R>) -> Result<W, Error> {
        let mut zip = craft_zip::Writer::to_writer(destination);
        self.write(&mut zip, Some(source))?;
        zip.finish_into().map_err(crate::zip_error)
    }

    fn write<W: Write + Seek, R: Read + Seek>(
        &self,
        zip: &mut craft_zip::Writer<W>,
        mut source: Option<&mut SeekablePackage<R>>,
    ) -> Result<(), Error> {
        zip.add("[Content_Types].xml", &self.content_types_xml(), craft_zip::Compression::Deflated).map_err(crate::zip_error)?;
        let mut written = HashSet::new();
        for (name, part, compression) in &self.files {
            if !written.insert(normalize(name)) {
                log::warn!("opc: part {name} written twice; keeping the first");
                continue;
            }
            match part {
                PartOut::Bytes(data) => {
                    let compression = match compression {
                        Compression::Deflate => craft_zip::Compression::Deflated,
                        Compression::Store => craft_zip::Compression::Stored,
                    };
                    zip.add(name, data, compression).map_err(crate::zip_error)?;
                }
                PartOut::Copy(from) => match source.as_deref_mut() {
                    Some(source) => source.copy_part(from, zip, name)?,
                    None => return Err(Error::Write(format!("{name} is copied from a source package; write with finish_to"))),
                },
            }
        }
        Ok(())
    }
}
