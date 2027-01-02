//! The build-script side: read `CRAFT_FONTS_DIR`, select faces, write the generated table.

#[cfg(feature = "subset")]
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::cmap::Cmap;
use crate::manifest::{ManifestEntry, ParseError, TAB_FACE, TAB_ROLE, parse_manifest, script_matches};

const DIR_VAR: &str = "CRAFT_FONTS_DIR";
const REQUIRED_VAR: &str = "CRAFT_FONTS_REQUIRED";
const EMPTY_TABLE: &str = "&[]\n";
/// The most a manifest may hold; the real one is a few KiB.
const MAX_MANIFEST_BYTES: u64 = 1 << 20;
/// The most a font or licence file may hold (bytes): the largest CJK collections are a few tens of MiB.
pub(crate) const MAX_FILE_BYTES: u64 = 64 << 20;

/// Read the regular file `path`, at most `limit` bytes: a device, a FIFO or a file that grows while
/// it is read can't fill memory or block the build.
pub(crate) fn read_bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    use std::io::Read as _;
    // Opening a FIFO with no writer blocks, so refuse anything that isn't a file before opening.
    if !std::fs::metadata(path)?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other(format!("larger than {limit} bytes")));
    }
    Ok(bytes)
}

/// [`read_bounded`] as UTF-8 text.
fn read_text_bounded(path: &Path, limit: u64) -> io::Result<String> {
    String::from_utf8(read_bounded(path, limit)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Print `cargo::rerun-if-changed` for `path`. Cargo reads one instruction a line, so a path with a
/// line break (a supplier's file name, or a checkout directory) would print a second one.
pub(crate) fn rerun_if_changed(cargo: &mut Vec<String>, path: &Path) -> Result<(), Error> {
    let shown = path.display().to_string();
    if shown.contains(['\n', '\r']) {
        return Err(Error::LineBreakInPath { path: path.to_path_buf() });
    }
    cargo.push(format!("cargo::rerun-if-changed={shown}"));
    Ok(())
}

/// `entry` of `manifest` as a face to embed, once its font file resolves to a file inside the checkout `root` and its
/// licence file, if it exists, does too.
fn checked_face(manifest: &Path, dir: &Path, root: &Path, entry: ManifestEntry, cut: bool, cargo: &mut Vec<String>) -> Result<Face, Error> {
    let manifest = manifest.to_path_buf();
    // A manifest path names a file in the checkout, and is served under the same name.
    for file in [&entry.file, &entry.licence_file] {
        if !file.is_empty() && !is_checkout_relative(file) {
            return Err(Error::OutsideCheckout { manifest, file: file.clone() });
        }
    }
    let file = dir.join(&entry.file);
    // `include_bytes!` resolves relative paths from the including source file.
    let path = file.canonicalize().map_err(|source| Error::Read { path: file, source })?;
    // A symlink in the checkout must not pull a file from elsewhere on the build host. A
    // missing licence is only warned about when serving; one that exists must be inside.
    if !path.starts_with(root) {
        return Err(Error::OutsideCheckout { manifest, file: entry.file });
    }
    if !entry.licence_file.is_empty() && dir.join(&entry.licence_file).canonicalize().is_ok_and(|licence| !licence.starts_with(root)) {
        return Err(Error::OutsideCheckout { manifest, file: entry.licence_file });
    }
    if !path.is_file() {
        return Err(Error::OutsideCheckout { manifest, file: entry.file });
    }
    rerun_if_changed(cargo, &path)?;
    let (index, sha256) = (entry.index, entry.sha256.clone());
    Ok(Face { manifest, entry, path, index, cut, sha256 })
}

/// Whether the build script is building for wasm32 (web builds usually embed fewer faces).
pub fn target_is_wasm() -> bool {
    std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|arch| arch == "wasm32")
}

type Filter = Box<dyn Fn(&ManifestEntry) -> bool>;

/// Which faces to embed, and from where. [`Embed::write`] does the work.
#[derive(Default)]
pub struct Embed {
    scripts: Option<Vec<String>>,
    filter: Option<Filter>,
    dir: Option<PathBuf>,
    required: Option<bool>,
    ui: bool,
    catalogs: Option<Vec<PathBuf>>,
    texts: Vec<PathBuf>,
    families: Option<Vec<String>>,
    elsewhere: Vec<String>,
    serve: Option<Serve>,
    tab: bool,
    #[cfg(feature = "packed")]
    pack: bool,
}

/// Where [`Embed::serve`] copies the faces, and the URL prefix they are served under.
struct Serve {
    dir: PathBuf,
    url_prefix: String,
}

/// A selected face and the file the table embeds it from.
struct Face {
    manifest: PathBuf,
    entry: ManifestEntry,
    path: PathBuf,
    index: u32,
    /// An interface face to cut to the catalogs' characters before it is embedded.
    cut: bool,
    /// Hex SHA-256 of the file: the manifest's, or the cut's.
    sha256: String,
}

impl Embed {
    /// Every face except the interface faces' sources (`role` `ui`), from `CRAFT_FONTS_DIR`,
    /// required when `CRAFT_FONTS_REQUIRED=1`. Narrow it with [`Embed::scripts`] and
    /// [`Embed::filter`]; a table of document fonts starts from [`Embed::documents`] instead.
    pub fn new() -> Self {
        Self::default()
    }

    /// Every face of these families, whole, and nothing else: an app's document fonts. A family
    /// is named as the manifest spells it (`"Noto Sans"`, `"Shippori Mincho"`) and contributes all
    /// its styles, interface faces included (`"BIZ UDPGothic"` brings its Regular as well).
    /// A name the manifest lacks is an [`Error::UnknownFamilies`], so the build fails with
    /// `CRAFT_FONTS_REQUIRED=1` and warns and embeds nothing otherwise. Narrow it further with
    /// [`Embed::scripts`] and [`Embed::filter`].
    pub fn documents(families: &[&str]) -> Self {
        Self { families: Some(families.iter().map(|f| (*f).to_owned()).collect()), ..Self::default() }
    }

    /// Embed only faces with at least one of these script tags (see
    /// [`ManifestEntry::has_script`]). With `CRAFT_FONTS_REQUIRED=1`, each tag must match a face.
    pub fn scripts(mut self, tags: &[&str]) -> Self {
        self.scripts = Some(tags.iter().map(|t| (*t).to_owned()).collect());
        self
    }

    /// Embed only faces for which `keep` returns true (applied after [`Embed::scripts`]).
    pub fn filter(mut self, keep: impl Fn(&ManifestEntry) -> bool + 'static) -> Self {
        self.filter = Some(Box::new(keep));
        self
    }

    /// Embed faces for an app's interface: CJK faces only as the interface faces (`role` `ui` in
    /// the manifest), cut to the characters of the catalogs given to `Embed::subset_to`. Other
    /// CJK faces are dropped and the rest are kept. Without catalogs the interface faces are left
    /// out too, with a `cargo::warning`, so a full CJK face is never embedded for the interface.
    /// A manifest with no interface face is also a `cargo::warning` when that drops a CJK face.
    /// Combines with [`Embed::scripts`], [`Embed::filter`] and [`Embed::serve`]; with
    /// `CRAFT_FONTS_REQUIRED=1`, an interface face satisfies its script tags.
    pub fn for_ui(mut self) -> Self {
        self.ui = true;
        self
    }

    /// Cut the interface faces to the characters these translation catalogs use, and embed the
    /// cut faces, written to `OUT_DIR`. Implies [`Embed::for_ui`]. An empty list counts as no
    /// catalogs: the interface faces are left out, with a `cargo::warning`.
    ///
    /// The cut keeps the catalogs' characters from U+2E80 up (CJK and later blocks, without emoji,
    /// variation selectors and tags), plus CJK punctuation (U+3000–303F), kana (U+3040–30FF,
    /// U+31F0–31FF) and full-width forms (U+FF00–FFEF), with every layout feature. The same inputs
    /// give the same bytes. TrueType and CFF faces both cut, with craft-font-subset.
    ///
    /// The catalogs are also checked as by [`Embed::check_text`]. Relative paths are under the
    /// package directory; an unreadable catalog is a `cargo::warning`.
    #[cfg(feature = "subset")]
    pub fn subset_to<P: Into<PathBuf>>(mut self, catalogs: impl IntoIterator<Item = P>) -> Self {
        self.ui = true;
        self.catalogs.get_or_insert_default().extend(catalogs.into_iter().map(Into::into));
        self
    }

    /// Check that the embedded faces cover these text files, such as translation catalogs: one
    /// `cargo::warning` per file that has characters from U+2E80 up (CJK and later blocks, without
    /// emoji and variation selectors) that no embedded face maps. Those characters fall back to
    /// system fonts at run time. Relative paths are under the package directory. The check runs
    /// only when a checkout was read.
    pub fn check_text<P: Into<PathBuf>>(mut self, paths: impl IntoIterator<Item = P>) -> Self {
        self.texts.extend(paths.into_iter().map(Into::into));
        self
    }

    /// Families the app embeds in another table, such as its interface faces next to its document
    /// fonts: [`Embed::check_text`] and the catalog check count their characters as covered. Each
    /// is read from the checkout whole, so for a face cut elsewhere this is exact only for the
    /// catalogs it was cut to. A name the manifest lacks is a `cargo::warning`.
    pub fn embedded_elsewhere(mut self, families: &[&str]) -> Self {
        self.elsewhere.extend(families.iter().map(|f| (*f).to_owned()));
        self
    }

    /// Also embed the tab-title face, Noto Sans Condensed SemiBold ([`TAB_FACE`]), from the checkout's
    /// `fonts/latin-manifest.txt`, with the `tab` role ([`TAB_ROLE`]); craft-ui's font stack leads its tab-title family
    /// with it. [`Embed::scripts`] and [`Embed::filter`] do not apply to it. A checkout without that manifest, or a
    /// manifest without the face's row, embeds the other faces and prints a `cargo::warning`, required or not. A
    /// manifest that does not parse, or a row whose file is missing or outside the checkout, is an [`Error`] when
    /// required and a `cargo::warning` otherwise; the other faces are embedded either way when not required. A
    /// [`Embed::serve`] table carries no roles, so it leaves the face out and prints a `cargo::warning`.
    pub fn tab_face(mut self) -> Self {
        self.tab = true;
        self
    }

    /// Read this checkout instead of `CRAFT_FONTS_DIR`.
    pub fn dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    /// Override `CRAFT_FONTS_REQUIRED` (required only when it is exactly `1`).
    pub fn required(mut self, required: bool) -> Self {
        self.required = Some(required);
        self
    }

    /// Copy the selected faces into `dir` instead of embedding them, for a web build that serves
    /// them beside its wasm, and write a table of [`ServedFace`](crate::ServedFace)s.
    ///
    /// Each font file keeps its path under the checkout's `fonts/` directory
    /// (`noto-sans-arabic/NotoSansArabic.ttf`), and its licence file keeps its path and stem but is
    /// always published as `.txt` (`noto-sans-arabic/OFL.txt`; `LICENSE.html` becomes `LICENSE.txt`), so a
    /// supplier's name can't make the site serve a page. A face's `url` is `url_prefix`
    /// followed by that path, so `serve("web/fonts", "fonts/")` suits a page that serves
    /// `web/fonts` as `fonts/`. An interface face cut by `Embed::subset_to` is served from its cut,
    /// with the start of the cut's SHA-256 in the file name (`ui/NotoSansTCUI-Regular.<hash>.ttf`)
    /// and the cut's own integrity value. A relative `dir` is under the package directory, where
    /// Cargo runs build scripts. Files already there with the same bytes are left as they are;
    /// files of faces no longer selected, and earlier cuts, are not removed.
    pub fn serve(mut self, dir: impl Into<PathBuf>, url_prefix: &str) -> Self {
        self.serve = Some(Serve { dir: dir.into(), url_prefix: url_prefix.to_owned() });
        self
    }

    /// Store the selected faces deflated, in files beside the table, and write a table of
    /// [`PackedFace`](crate::PackedFace)s, which unpack a face's bytes the first time they are read. The names, line
    /// metrics, axes and characters of a face are stored uncompressed, so they are read without unpacking it.
    /// `PackedFace` and `PackedFont` must be in scope where the table is included. Faces of one collection share a
    /// file, which is stored as it is. A later build reuses the files that still match their fonts. Has no effect
    /// together with [`Embed::serve`].
    #[cfg(feature = "packed")]
    pub fn pack(mut self) -> Self {
        self.pack = true;
        self
    }

    /// Write the face table to `out_file` and print the `cargo::` lines; returns the faces
    /// embedded.
    ///
    /// Without a checkout the table is empty. A checkout that can't be read is a
    /// `cargo::warning` and an empty table, or an [`Error`] when required. The table is written
    /// in every case, so on an error the build fails only on the message the caller prints.
    pub fn write(&self, out_file: impl AsRef<Path>) -> Result<Vec<ManifestEntry>, Error> {
        let mut cargo = Vec::new();
        let result = self.write_collecting(out_file, &mut cargo);
        for line in cargo {
            println!("{line}");
        }
        result
    }

    /// Write the face table with the same settings as [`Self::write`], appending the `cargo::`
    /// lines to `cargo` for a caller outside a build script. No lines are printed. Instructions
    /// and warnings collected before an error are kept, and an absolute output path can be used
    /// without Cargo's `OUT_DIR`.
    pub fn write_collecting(&self, out_file: impl AsRef<Path>, cargo: &mut Vec<String>) -> Result<Vec<ManifestEntry>, Error> {
        let env = Env { dir: std::env::var_os(DIR_VAR), required: std::env::var_os(REQUIRED_VAR), out_dir: std::env::var_os("OUT_DIR") };
        self.run(&env, out_file.as_ref(), cargo)
    }

    pub(crate) fn run(&self, env: &Env, out_file: &Path, cargo: &mut Vec<String>) -> Result<Vec<ManifestEntry>, Error> {
        cargo.push(format!("cargo::rerun-if-env-changed={DIR_VAR}"));
        cargo.push(format!("cargo::rerun-if-env-changed={REQUIRED_VAR}"));
        let out = match (out_file.is_absolute(), &env.out_dir) {
            (true, _) => out_file.to_path_buf(),
            (false, Some(out_dir)) => Path::new(out_dir).join(out_file),
            (false, None) => return Err(Error::NoOutDir),
        };
        for text in self.checked_files() {
            if let Err(e) = rerun_if_changed(cargo, text) {
                write(&out, self.empty_table())?;
                return Err(e);
            }
        }
        let required = self.required.unwrap_or_else(|| env.required.as_ref().is_some_and(|v| v == "1"));
        let dir = self.dir.clone().or_else(|| env.dir.clone().filter(|d| !d.is_empty()).map(PathBuf::from));

        let selected = match &dir {
            None => Err(Error::NotSet),
            Some(dir) => self
                .select(dir, required, cargo)
                // A required (release) build reads every file: a copy that keeps the size and the
                // modification time would get past the cache.
                .and_then(|faces| check_hashes(dir, faces, (!required).then_some(out.as_path()), required, cargo))
                .and_then(|faces| if required { self.check_required(dir, faces) } else { Ok(faces) }),
        };
        let mut selected = selected;
        if let Ok(faces) = &mut selected {
            // A face that can't be cut is a broken manifest line: an error even when not required.
            if let Err(e) = self.cut(faces, &out, !required) {
                write(&out, self.empty_table())?;
                return Err(e);
            }
            if let Some(dir) = &dir {
                self.check_coverage(faces, dir, cargo);
            }
        }
        let selected = match (selected, &self.serve, &dir) {
            (Ok(faces), Some(serve), Some(dir)) => match serve.copy(dir, &faces, cargo) {
                Ok(table) => Ok((table, faces)),
                Err(e) => {
                    write(&out, self.empty_table())?;
                    return Err(e);
                }
            },
            (selected, ..) => selected.and_then(|faces| Ok((self.table(&faces, &out)?, faces))),
        };
        let (table, faces) = match selected {
            Ok((table, faces)) => (table, faces.into_iter().map(|face| face.entry).collect()),
            // Files that can't be written say nothing about the checkout.
            Err(e) if required || matches!(e, Error::Write { .. }) => {
                write(&out, self.empty_table())?;
                return Err(e);
            }
            Err(Error::NotSet) => (self.empty_table().to_owned(), Vec::new()),
            Err(e) => {
                cargo.push(format!("cargo::warning=building without craft-fonts: {e}"));
                (self.empty_table().to_owned(), Vec::new())
            }
        };
        write(&out, &table)?;
        Ok(faces)
    }

    /// The source of the table for `faces`, which goes to `out`.
    #[cfg(feature = "packed")]
    fn table(&self, faces: &[Face], out: &Path) -> Result<String, Error> {
        match self.pack {
            true if faces.is_empty() => Ok(self.empty_table().to_owned()),
            true => packed_table(faces, &out.with_added_extension("packed")),
            false => table(faces),
        }
    }

    /// The table without faces. A packed one names `PackedFont` too, so its import is used in every build.
    fn empty_table(&self) -> &'static str {
        #[cfg(feature = "packed")]
        if self.pack && self.serve.is_none() {
            return "{\nconst _: Option<fn(PackedFont)> = None;\n&[]\n}\n";
        }
        EMPTY_TABLE
    }

    /// Without the `packed` feature every table embeds the files as they are.
    #[cfg(not(feature = "packed"))]
    fn table(&self, faces: &[Face], _out: &Path) -> Result<String, Error> {
        table(faces)
    }

    /// The tab-title face of `fonts/latin-manifest.txt` ([`TAB_FACE`]), with the [`TAB_ROLE`] role. A checkout without
    /// that manifest, or a manifest without the face's row, gives `None` and a `cargo::warning`.
    fn select_tab_face(&self, dir: &Path, root: &Path, cargo: &mut Vec<String>) -> Result<Option<Face>, Error> {
        let manifest = dir.join("fonts/latin-manifest.txt");
        let text = match read_text_bounded(&manifest, MAX_MANIFEST_BYTES) {
            Ok(text) => text,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                // Cargo treats a missing watched file as changed, so the build watches the folder the manifest would be in.
                rerun_if_changed(cargo, &dir.join("fonts"))?;
                cargo.push(format!("cargo::warning=craft-fonts: not embedding the tab-title face: {} does not exist", manifest.display()));
                return Ok(None);
            }
            Err(source) => return Err(Error::Read { path: manifest, source }),
        };
        rerun_if_changed(cargo, &manifest)?;
        let entries = parse_manifest(&text).map_err(|error| Error::Parse { manifest: manifest.clone(), error })?;
        let (family, style) = TAB_FACE;
        let Some(mut entry) = entries.into_iter().find(|entry| entry.family == family && entry.style == style) else {
            cargo.push(format!("cargo::warning=craft-fonts: not embedding the tab-title face: {} has no {family} {style} row", manifest.display()));
            return Ok(None);
        };
        entry.role = Some(TAB_ROLE.to_owned());
        let file = dir.join(&entry.file);
        if !file.exists() {
            // Cargo treats a missing watched file as changed, so the build watches the nearest folder that exists.
            let folder = file.ancestors().skip(1).find(|folder| folder.is_dir()).unwrap_or(dir);
            rerun_if_changed(cargo, folder)?;
        }
        checked_face(&manifest, dir, root, entry, false, cargo).map(Some)
    }

    /// The wanted manifest entries with their canonical file paths.
    fn select(&self, dir: &Path, required: bool, cargo: &mut Vec<String>) -> Result<Vec<Face>, Error> {
        let manifest = dir.join("fonts/manifest.txt");
        let text = read_text_bounded(&manifest, MAX_MANIFEST_BYTES).map_err(|source| Error::Read { path: manifest.clone(), source })?;
        // Cargo treats a missing watched file as changed, which would rerun the build every time.
        rerun_if_changed(cargo, &manifest)?;
        let entries = parse_manifest(&text).map_err(|error| Error::Parse { manifest: manifest.clone(), error })?;
        // The manifest read, so the checkout exists. Faces and licences must resolve under it.
        let root = dir.canonicalize().map_err(|source| Error::Read { path: dir.to_path_buf(), source })?;
        if let Some(families) = &self.families {
            let unknown: Vec<String> = families.iter().filter(|f| !entries.iter().any(|e| &e.family == *f)).cloned().collect();
            if !unknown.is_empty() {
                let mut known: Vec<String> = Vec::new();
                for entry in &entries {
                    if !known.contains(&entry.family) {
                        known.push(entry.family.clone());
                    }
                }
                return Err(Error::UnknownFamilies { manifest, families: unknown, known });
            }
        }
        let has_ui = entries.iter().any(ManifestEntry::is_ui);
        let no_catalogs = self.catalogs.as_ref().is_none_or(Vec::is_empty);
        let mut faces = Vec::new();
        let mut uncut = Vec::new();
        let mut dropped_cjk = false;
        for entry in entries {
            // Interface faces are the sources of the cuts: embedded whole only when named.
            let named = match &self.families {
                Some(families) => families.contains(&entry.family),
                None => self.ui || !entry.is_ui(),
            };
            if !named {
                continue;
            }
            let wanted = self.scripts.as_ref().is_none_or(|tags| tags.iter().any(|t| entry.has_script(t)));
            let ui_dropped = self.ui && entry.is_cjk() && !entry.is_ui();
            if !wanted || ui_dropped || self.filter.as_ref().is_some_and(|keep| !keep(&entry)) {
                dropped_cjk |= wanted && ui_dropped;
                continue;
            }
            let cut = self.ui && entry.is_ui();
            // An empty list would cut the faces to kana and punctuation, so it counts as none.
            if cut && no_catalogs {
                uncut.push(format!("{} {}", entry.family, entry.style));
                continue;
            }
            faces.push(checked_face(&manifest, dir, &root, entry, cut, cargo)?);
        }
        if self.tab && self.serve.is_some() {
            cargo.push("cargo::warning=craft-fonts: not serving the tab-title face: a served table carries no roles".to_owned());
        } else if self.tab {
            match self.select_tab_face(dir, &root, cargo) {
                Ok(Some(face)) => faces.push(face),
                Ok(None) => {}
                Err(e) if required => return Err(e),
                Err(e) => cargo.push(format!("cargo::warning=craft-fonts: not embedding the tab-title face: {e}")),
            }
        }
        if !uncut.is_empty() {
            let why = if self.catalogs.is_some() { "Embed::subset_to was given no translation catalogs" } else { "no translation catalogs" };
            cargo.push(format!(
                "cargo::warning=craft-fonts: not embedding the interface faces {}: {why}; pass the catalogs to \
                 Embed::subset_to (feature `subset`) to embed them cut to the catalogs' characters",
                uncut.join(", ")
            ));
        }
        if dropped_cjk && !has_ui {
            cargo.push(format!(
                "cargo::warning=craft-fonts: not embedding any CJK face for the interface: {} has no interface face \
                 (role `ui`); use a craft-fonts checkout that has them",
                manifest.display()
            ));
        }
        Ok(faces)
    }

    /// Replace each interface face with its cut, written beside the generated table.
    #[cfg(feature = "subset")]
    fn cut(&self, faces: &mut [Face], table: &Path, use_cache: bool) -> Result<(), Error> {
        let Some(catalogs) = &self.catalogs else { return Ok(()) };
        // `select` leaves the faces to cut out when there are no catalogs.
        if !faces.iter().any(|face| face.cut) {
            return Ok(());
        }
        let mut chars = BTreeSet::new();
        // An unreadable catalog adds nothing here; `check_coverage` reports it.
        for text in catalogs.iter().filter_map(|path| std::fs::read_to_string(path).ok()) {
            chars.extend(text.chars().filter(|&c| needs_glyph(c)).map(u32::from));
        }
        for (start, end) in UI_RANGES {
            chars.extend((start..=end).map(u32::from));
        }
        // Two tables can use different catalogs in the same OUT_DIR.
        let dir = table.parent().unwrap_or(Path::new("")).join("craft-fonts-ui").join(table.file_name().unwrap_or(std::ffi::OsStr::new("fonts")));
        std::fs::create_dir_all(&dir).map_err(|source| Error::Write { path: dir.clone(), source })?;
        for (number, face) in faces.iter_mut().filter(|face| face.cut).enumerate() {
            let source = read_bounded(&face.path, MAX_FILE_BYTES).map_err(|source| Error::Read { path: face.path.clone(), source })?;
            // The face number distinguishes entries whose family and style names collide.
            let extension = face.path.extension().and_then(|e| e.to_str()).unwrap_or("ttf");
            let out = dir.join(format!("{number}.{extension}"));
            let key = use_cache.then(|| subset_key(&source, face.index, &chars));
            face.sha256 = write_cut(&out, key.as_deref(), || {
                craft_font_subset::cut_face(&source, face.index, &chars).map_err(|e| Error::Subset { path: face.path.clone(), reason: e.to_string() })
            })?;
            face.path = out;
            face.index = 0;
        }
        Ok(())
    }

    /// Without the subsetter there are no catalogs, so [`Embed::select`] left out every face to cut.
    #[cfg(not(feature = "subset"))]
    fn cut(&self, _faces: &mut [Face], _table: &Path, _use_cache: bool) -> Result<(), Error> {
        Ok(())
    }

    /// The catalogs, then the other [`Embed::check_text`] files.
    fn checked_files(&self) -> Vec<&PathBuf> {
        let mut files: Vec<&PathBuf> = self.catalogs.iter().flatten().collect();
        for text in &self.texts {
            if !files.contains(&text) {
                files.push(text);
            }
        }
        files
    }

    /// The manifest entries of the [`Embed::embedded_elsewhere`] families, with a
    /// `cargo::warning` for a family the manifest lacks.
    fn elsewhere(&self, dir: &Path, cargo: &mut Vec<String>) -> Vec<ManifestEntry> {
        if self.elsewhere.is_empty() {
            return Vec::new();
        }
        let manifest = dir.join("fonts/manifest.txt");
        // `select` read and parsed this manifest already.
        let entries = read_text_bounded(&manifest, MAX_MANIFEST_BYTES).ok().and_then(|text| parse_manifest(&text).ok()).unwrap_or_default();
        for family in self.elsewhere.iter().filter(|f| !entries.iter().any(|e| &e.family == *f)) {
            cargo.push(format!("cargo::warning=craft-fonts: embedded_elsewhere names {family}, which {} lacks", manifest.display()));
        }
        let root = dir.canonicalize().ok();
        let inside = |file: &str| {
            is_checkout_relative(file) && root.as_ref().is_some_and(|root| dir.join(file).canonicalize().is_ok_and(|path| path.starts_with(root)))
        };
        let mut kept = Vec::new();
        for entry in entries.into_iter().filter(|e| self.elsewhere.contains(&e.family)) {
            // A face outside the checkout is not read, so it covers no characters.
            if !dir.join(&entry.file).exists() || inside(&entry.file) {
                kept.push(entry);
            } else {
                cargo.push(format!("cargo::warning=craft-fonts: {}: {:?} is not a file inside the checkout", manifest.display(), entry.file));
            }
        }
        kept
    }

    /// Warn about each catalog's and [`Embed::check_text`] file's characters that neither an
    /// embedded face nor an [`Embed::embedded_elsewhere`] face covers. The tab-title face, which draws only tab titles,
    /// covers none of them.
    fn check_coverage(&self, faces: &[Face], dir: &Path, cargo: &mut Vec<String>) {
        let files = self.checked_files();
        if files.is_empty() {
            return;
        }
        let elsewhere = self.elsewhere(dir, cargo);
        let fonts: Vec<(&ManifestEntry, u32, Option<Vec<u8>>)> = faces
            .iter()
            .filter(|face| face.entry.role.as_deref() != Some(TAB_ROLE))
            .map(|face| (&face.entry, face.index, read_bounded(&face.path, MAX_FILE_BYTES).ok()))
            .chain(elsewhere.iter().map(|entry| (entry, entry.index, read_bounded(&dir.join(&entry.file), MAX_FILE_BYTES).ok())))
            .collect();
        let mut cmaps = Vec::new();
        for (entry, index, bytes) in &fonts {
            match bytes.as_deref().and_then(|bytes| Cmap::read(bytes, *index)) {
                Some(cmap) => cmaps.push(cmap),
                None => cargo
                    .push(format!("cargo::warning=craft-fonts: cannot read the character map of {} {} ({})", entry.family, entry.style, entry.file)),
            }
        }
        for path in files {
            let text = match std::fs::read_to_string(path) {
                Ok(text) => text,
                Err(e) => {
                    cargo.push(format!("cargo::warning=craft-fonts: cannot check {}: {e}", path.display()));
                    continue;
                }
            };
            let mut seen = HashSet::new();
            let missing: Vec<char> = text.chars().filter(|&c| needs_glyph(c) && seen.insert(c) && !cmaps.iter().any(|cmap| cmap.covers(c))).collect();
            if missing.is_empty() {
                continue;
            }
            const SHOWN: usize = 8;
            let shown: String = missing.iter().take(SHOWN).collect();
            let more = if missing.len() > SHOWN { " …" } else { "" };
            cargo.push(format!(
                "cargo::warning=craft-fonts: {} has {} character{} no embedded face covers ({shown}{more}); system fonts will draw them.",
                path.display(),
                missing.len(),
                if missing.len() == 1 { "" } else { "s" },
            ));
        }
    }

    /// `faces` when `fonts/manifest.txt` gave at least one, covering every script of [`Embed::scripts`]; the tab-title
    /// face, which neither selection applies to, counts for neither.
    fn check_required(&self, dir: &Path, faces: Vec<Face>) -> Result<Vec<Face>, Error> {
        let manifest = dir.join("fonts/manifest.txt");
        let selected = || faces.iter().filter(|face| face.entry.role.as_deref() != Some(TAB_ROLE));
        if selected().next().is_none() {
            return Err(Error::NoFaces { manifest });
        }
        let missing: Vec<String> = self
            .scripts
            .iter()
            .flatten()
            .filter(|tag| !selected().any(|face| face.entry.scripts.iter().any(|s| script_matches(s, tag))))
            .cloned()
            .collect();
        if missing.is_empty() { Ok(faces) } else { Err(Error::MissingScripts { manifest, scripts: missing }) }
    }
}

/// A key over the subsetter version, the actual font bytes, the face, and the final character set.
#[cfg(feature = "subset")]
fn subset_key(font: &[u8], index: u32, chars: &BTreeSet<u32>) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(b"craft-fonts-ui-cut-v2\0");
    hash.update(&craft_font_subset::CUT_FACE_VERSION.to_be_bytes());
    hash.update(blake3::hash(font).as_bytes());
    hash.update(&index.to_be_bytes());
    for cp in chars {
        hash.update(&cp.to_be_bytes());
    }
    hash.finalize().to_hex().to_string()
}

/// Return the generated font's content hash, reusing a matching cut in optional builds.
#[cfg(feature = "subset")]
pub(super) fn write_cut(out: &Path, key: Option<&str>, cut: impl FnOnce() -> Result<Vec<u8>, Error>) -> Result<String, Error> {
    let stamp = out.with_added_extension("subset.sha256");
    let previous = read_bounded(out, MAX_FILE_BYTES).ok();
    if let Some(key) = key
        && let Some(previous) = &previous
        && let Ok(record) = read_text_bounded(&stamp, MAX_MANIFEST_BYTES)
        && let Some((cached_key, cached_digest)) = record.trim_end().split_once('\t')
        && cached_key == key
    {
        let digest = crate::sha256::hex(previous);
        if digest == cached_digest {
            return Ok(digest);
        }
    }

    let bytes = cut()?;
    let digest = crate::sha256::hex(&bytes);
    // Rewriting identical bytes would make Cargo rebuild the crate that embeds them.
    if previous.as_deref() != Some(bytes.as_slice()) {
        std::fs::write(out, &bytes).map_err(|source| Error::Write { path: out.to_path_buf(), source })?;
    }
    if let Some(key) = key {
        // A missing or incomplete record costs one more cut on the next build.
        let _ = std::fs::write(stamp, format!("{key}\t{digest}\n"));
    }
    Ok(digest)
}

/// Each generated table has a cache file with this additional extension.
const HASH_CACHE: &str = "sha256.txt";

/// This check compares each face's file with the SHA-256 its manifest line gives. A mismatch in
/// a main font or a required build returns [`Error::HashMismatch`]. This check warns and omits
/// an optional tab font if validation fails. A line whose hash field is not 64 hex digits is not checked. Faces of
/// one collection share a file, which is hashed once. With `out_file`, a file whose size and
/// modification time match its line in that table's [`HASH_CACHE`] cache is not read again.
fn check_hashes(dir: &Path, faces: Vec<Face>, out_file: Option<&Path>, required: bool, cargo: &mut Vec<String>) -> Result<Vec<Face>, Error> {
    let cache_file = out_file.map(|out_file| out_file.with_added_extension(HASH_CACHE));
    let old_text = cache_file.as_ref().and_then(|cache_file| read_text_bounded(cache_file, MAX_MANIFEST_BYTES).ok());
    let old = old_text.as_deref().map(parse_hash_cache).unwrap_or_default();
    let mut new: Vec<(String, u64, u128, String)> = Vec::new();
    let mut checked = Vec::with_capacity(faces.len());
    for face in faces {
        let optional = !required && face.manifest == dir.join("fonts/latin-manifest.txt");
        let expected = &face.entry.sha256;
        if !crate::sha256::is_hex_digest(expected) {
            checked.push(face);
            continue;
        }
        let key = face.path.to_str().map(str::to_owned);
        let stamp = file_stamp(&face.path);
        let known = key.as_ref().and_then(|key| {
            new.iter()
                .chain(&old)
                .find(|(path, size, modified, _)| path == key && stamp == Some((*size, *modified)))
                .map(|(.., sha256)| sha256.clone())
        });
        let actual = match known {
            Some(sha256) => sha256,
            None => match crate::sha256::file_hex(&face.path, MAX_FILE_BYTES) {
                Ok(actual) => actual,
                Err(source) => {
                    let error = Error::Read { path: face.path.clone(), source };
                    if optional {
                        cargo.push(format!("cargo::warning=craft-fonts: not embedding the tab-title face: {error}"));
                        continue;
                    }
                    return Err(error);
                }
            },
        };
        if let (Some(key), Some((size, modified))) = (key, stamp)
            && !new.iter().any(|(path, ..)| *path == key)
        {
            new.push((key, size, modified, actual.clone()));
        }
        if !actual.eq_ignore_ascii_case(expected) {
            let error = Error::HashMismatch { manifest: face.manifest.clone(), file: face.entry.file.clone(), expected: expected.clone(), actual };
            if optional {
                cargo.push(format!("cargo::warning=craft-fonts: not embedding the tab-title face: {error}"));
                continue;
            }
            return Err(error);
        }
        checked.push(face);
    }
    let text: String = new.iter().map(|(path, size, modified, sha256)| format!("{sha256}\t{size}\t{modified}\t{path}\n")).collect();
    // The cache only saves time: a directory that can't hold it costs a rehash on the next run.
    if let Some(cache_file) = cache_file
        && !new.is_empty()
        && old_text.as_deref() != Some(text.as_str())
    {
        let _ = std::fs::write(&cache_file, text);
    }
    Ok(checked)
}

/// The lines of a [`HASH_CACHE`] file: SHA-256, size, modification time in nanoseconds since the
/// epoch and path, separated by tabs. Lines that don't read are skipped.
fn parse_hash_cache(text: &str) -> Vec<(String, u64, u128, String)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let sha256 = fields.next().filter(|s| crate::sha256::is_hex_digest(s))?;
            let size = fields.next()?.parse().ok()?;
            let modified = fields.next()?.parse().ok()?;
            Some((fields.next()?.to_owned(), size, modified, sha256.to_owned()))
        })
        .collect()
}

/// A file's size and modification time in nanoseconds since the epoch, when the system gives both.
fn file_stamp(path: &Path) -> Option<(u64, u128)> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((metadata.len(), modified.as_nanos()))
}

/// Whether the interface faces need `c`: CJK and later blocks, except emoji and other pictographs
/// (the emoji faces draw them), variation selectors, tags and a byte order mark.
fn needs_glyph(c: char) -> bool {
    c >= '\u{2E80}' && !matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{1F000}'..='\u{1FFFF}' | '\u{E0000}'..)
}

/// Kept in every cut, whatever the catalogs use: CJK punctuation, kana and full-width forms.
#[cfg(feature = "subset")]
const UI_RANGES: [(char, char); 4] = [('\u{3000}', '\u{303F}'), ('\u{3040}', '\u{30FF}'), ('\u{31F0}', '\u{31FF}'), ('\u{FF00}', '\u{FFEF}')];

/// The environment a build script sees, separated out for tests.
pub(crate) struct Env {
    pub dir: Option<OsString>,
    pub required: Option<OsString>,
    pub out_dir: Option<OsString>,
}

/// The generated source; `include_bytes!` takes a string, so a face under a path that isn't UTF-8
/// is an error rather than a lossy path the consumer's build can't find.
fn table(faces: &[Face]) -> Result<String, Error> {
    let mut src = String::from("// Generated by craft-fonts-build. Do not edit.\n&[\n");
    for Face { entry, path, index, .. } in faces {
        let file = path.to_str().ok_or_else(|| Error::NonUtf8Path { path: path.clone() })?;
        let scripts: Vec<String> = entry.scripts.iter().map(|s| format!("{s:?}")).collect();
        let _ = writeln!(
            src,
            "    EmbeddedFace {{ family: {:?}, style: {:?}, scripts: &[{}], index: {}, bytes: include_bytes!({:?}), role: {:?} }},",
            entry.family,
            entry.style,
            scripts.join(", "),
            index,
            file,
            entry.role.as_deref(),
        );
    }
    src.push_str("]\n");
    Ok(src)
}

/// How many font files [`packed_table`] deflates at once.
#[cfg(feature = "packed")]
const PACKING_THREADS: usize = 4;

/// The generated source of [`Embed::pack`], whose files go into `dir`.
#[cfg(feature = "packed")]
fn packed_table(faces: &[Face], dir: &Path) -> Result<String, Error> {
    // The faces of a collection share a file, so each file is packed once.
    let mut paths: Vec<&Path> = faces.iter().map(|face| face.path.as_path()).collect();
    paths.sort_unstable();
    paths.dedup();
    let mut sources = std::collections::BTreeMap::new();
    for paths in paths.chunks(PACKING_THREADS) {
        let packed: Vec<(&Path, Result<String, Error>)> = std::thread::scope(|scope| {
            let start = |path| std::thread::Builder::new().name("font-pack".into()).spawn_scoped(scope, move || crate::packed::pack_into(path, dir));
            let threads: Vec<_> = paths.iter().map(|&path| (path, start(path))).collect();
            let joined = threads.into_iter().map(|(path, thread)| match thread {
                Ok(thread) => (path, thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))),
                // The system can start no more threads, so this one packs the file.
                Err(_) => (path, crate::packed::pack_into(path, dir)),
            });
            joined.collect()
        });
        for (path, source) in packed {
            sources.insert(path, source?);
        }
    }
    // The faces hold what they unpack, so the table is a static of its own.
    let mut src = format!("// Generated by craft-fonts-build. Do not edit.\n{{\nstatic FACES: [PackedFace; {}] = [\n", faces.len());
    for Face { entry, path, index, .. } in faces {
        let Some(font) = sources.get(path.as_path()) else { continue };
        let scripts: Vec<String> = entry.scripts.iter().map(|s| format!("{s:?}")).collect();
        let _ = writeln!(
            src,
            "    PackedFace::new({:?}, {:?}, &[{}], {font}).with_index({index}).with_role({:?}),",
            entry.family,
            entry.style,
            scripts.join(", "),
            entry.role.as_deref(),
        );
    }
    src.push_str("];\n&FACES\n}\n");
    Ok(src)
}

impl Serve {
    /// Copy the faces' files and licences into the served directory; returns the table.
    fn copy(&self, checkout: &Path, faces: &[Face], cargo: &mut Vec<String>) -> Result<String, Error> {
        let root = checkout.canonicalize().map_err(|source| Error::Read { path: checkout.to_path_buf(), source })?;
        let manifest = checkout.join("fonts/manifest.txt");
        let mut copied: Vec<String> = Vec::new();
        let mut src = String::from("// Generated by craft-fonts-build. Do not edit.\n&[\n");
        for face in faces {
            let (entry, path) = (&face.entry, &face.path);
            let served = served_file(face);
            let licence_name = served_licence(&entry.licence_file);
            let font = read_bounded(path, MAX_FILE_BYTES).map_err(|source| Error::Read { path: path.clone(), source })?;
            let size = font.len();
            if !copied.contains(&served) {
                copied.push(served.clone());
                // `select` checked the manifest paths; the served names must stay under `dir` too.
                for name in [served.as_str(), licence_name.as_str()] {
                    if !name.is_empty() && !is_checkout_relative(name) {
                        return Err(Error::OutsideCheckout { manifest, file: name.to_owned() });
                    }
                    // Writing follows a symlink, so one in the served directory could redirect it.
                    let to = self.dir.join(name);
                    if !name.is_empty() && has_symlink(&self.dir, &to) {
                        return Err(Error::Write { path: to, source: io::Error::other("a symlink is in the way") });
                    }
                }
                copy_file(path, &self.dir.join(&served), cargo)?;
                let licence = (!entry.licence_file.is_empty())
                    .then(|| checkout.join(&entry.licence_file).canonicalize().ok())
                    .flatten()
                    .filter(|licence| licence.is_file());
                match licence {
                    None => cargo.push(format!("cargo::warning=craft-fonts: no licence file beside {}", entry.file)),
                    Some(licence) if !licence.starts_with(&root) => {
                        return Err(Error::OutsideCheckout { manifest, file: entry.licence_file.clone() });
                    }
                    Some(licence) => copy_file(&licence, &self.dir.join(&licence_name), cargo)?,
                }
            }
            let coverage = crate::coverage::of_face(&font, face.index).unwrap_or_else(|| {
                cargo.push(format!("cargo::warning=craft-fonts: no character map in {}; the face is never fetched for a character", entry.file));
                Vec::new()
            });
            let scripts: Vec<String> = entry.scripts.iter().map(|s| format!("{s:?}")).collect();
            let _ = writeln!(
                src,
                "    ServedFace {{ family: {:?}, style: {:?}, scripts: &[{}], index: {}, url: {:?}, size: {size}, integrity: {:?}, coverage: {} }},",
                entry.family,
                entry.style,
                scripts.join(", "),
                face.index,
                format!("{}{served}", self.url_prefix),
                integrity(&face.sha256),
                byte_string(&coverage),
            );
        }
        src.push_str("]\n");
        Ok(src)
    }
}

/// A byte string literal, printable ASCII as itself.
fn byte_string(bytes: &[u8]) -> String {
    let mut out = String::from("b\"");
    for &b in bytes {
        match b {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(char::from(b));
            }
            0x20..=0x7E => out.push(char::from(b)),
            _ => {
                let _ = write!(out, "\\x{b:02x}");
            }
        }
    }
    out.push('"');
    out
}

/// Where a face's file is served, under the served directory: its checkout path under `fonts/`.
/// A cut adds the start of its SHA-256 before the extension (`ui/A.1234abcd5678ef90.ttf`), so a
/// cut from changed catalogs gets a new URL instead of meeting a cached copy that fails its
/// integrity check.
fn served_file(face: &Face) -> String {
    let file = served_path(&face.entry.file);
    if !face.cut {
        return file.to_owned();
    }
    let hash = face.sha256.get(..16).unwrap_or(&face.sha256);
    match file.rsplit_once('.') {
        Some((stem, extension)) if !extension.contains('/') => format!("{stem}.{hash}.{extension}"),
        _ => format!("{file}.{hash}"),
    }
}

/// Where a face's licence is served: beside its font, always as `.txt`, whatever the supplier named
/// it. A `LICENSE.html` published as it is would be a page on the site's own origin.
fn served_licence(file: &str) -> String {
    if file.is_empty() {
        return String::new();
    }
    Path::new(served_path(file)).with_extension("txt").to_string_lossy().into_owned()
}

/// Whether a manifest path stays under the directory it is joined to: relative, without `..`, a
/// root or a drive prefix.
fn is_checkout_relative(file: &str) -> bool {
    !file.is_empty() && Path::new(file).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Whether `to`, or a directory between `dir` and `to`, is a symlink. `symlink_metadata` doesn't
/// follow one.
fn has_symlink(dir: &Path, to: &Path) -> bool {
    let Ok(rest) = to.strip_prefix(dir) else { return true };
    let mut current = dir.to_path_buf();
    rest.components().any(|component| {
        current.push(component);
        std::fs::symlink_metadata(&current).is_ok_and(|m| m.file_type().is_symlink())
    })
}

/// A checkout path relative to the served directory: `fonts/a/A.ttf` → `a/A.ttf`.
fn served_path(file: &str) -> &str {
    file.strip_prefix("fonts/").unwrap_or(file)
}

/// Copy `from` unless `to` already holds the same bytes. The copy keeps `from`'s modification time
/// and is watched, so the build copies it again once it is deleted, without running every build.
fn copy_file(from: &Path, to: &Path, cargo: &mut Vec<String>) -> Result<(), Error> {
    rerun_if_changed(cargo, to)?;
    let write_error = |source| Error::Write { path: to.to_path_buf(), source };
    let read_error = |source| Error::Read { path: from.to_path_buf(), source };
    let bytes = read_bounded(from, MAX_FILE_BYTES).map_err(read_error)?;
    if read_bounded(to, MAX_FILE_BYTES).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(write_error)?;
    }
    std::fs::write(to, &bytes).map_err(write_error)?;
    // Cargo reruns a build script whose watched files are newer than its last run.
    let modified = std::fs::metadata(from).and_then(|m| m.modified()).map_err(read_error)?;
    std::fs::File::options().write(true).open(to).and_then(|f| f.set_modified(modified)).map_err(write_error)
}

/// The Subresource Integrity value (`sha256-<base64>`) of a hex SHA-256, or `""` for a value that
/// isn't one.
pub(crate) fn integrity(sha256: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digest: Option<Vec<u8>> =
        (sha256.len() == 64).then(|| (0..32).map(|i| u8::from_str_radix(sha256.get(2 * i..2 * i + 2)?, 16).ok()).collect()).flatten();
    let Some(digest) = digest else { return String::new() };
    let mut out = String::from("sha256-");
    for chunk in digest.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            let c = if i <= chunk.len() { ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] } else { b'=' };
            out.push(char::from(c));
        }
    }
    out
}

fn write(path: &Path, contents: &str) -> Result<(), Error> {
    std::fs::write(path, contents).map_err(|source| Error::Write { path: path.to_path_buf(), source })
}

/// Why the faces could not be embedded. Print it as `cargo::error={error}`.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// `CRAFT_FONTS_REQUIRED=1` but `CRAFT_FONTS_DIR` is unset or empty.
    NotSet,
    /// The manifest or a font file it lists can't be read.
    Read {
        /// The file that failed.
        path: PathBuf,
        /// The I/O error.
        source: io::Error,
    },
    /// The manifest has a malformed line.
    Parse {
        /// The manifest.
        manifest: PathBuf,
        /// The malformed line.
        error: ParseError,
    },
    /// Required, but no face in the manifest was selected.
    NoFaces {
        /// The manifest.
        manifest: PathBuf,
    },
    /// Required, but no face in the manifest has these requested script tags.
    MissingScripts {
        /// The manifest.
        manifest: PathBuf,
        /// The requested script tags no face has.
        scripts: Vec<String>,
    },
    /// The generated table can't be written.
    Write {
        /// The file that could not be written.
        path: PathBuf,
        /// The I/O error.
        source: io::Error,
    },
    /// `out_file` is relative and `OUT_DIR` is unset (not running as a build script).
    NoOutDir,
    /// An interface face can't be cut.
    Subset {
        /// The face's file.
        path: PathBuf,
        /// Why cutting failed.
        reason: String,
    },
    /// [`Embed::documents`] names families the manifest lacks; `known` lists the manifest's.
    UnknownFamilies {
        /// The manifest.
        manifest: PathBuf,
        /// The families the manifest lacks.
        families: Vec<String>,
        /// The families the manifest has.
        known: Vec<String>,
    },
    /// A face to embed has a path that isn't UTF-8, which `include_bytes!` can't name.
    NonUtf8Path {
        #[allow(missing_docs)]
        path: PathBuf,
    },
    /// A manifest font or licence path is absolute, climbs out with `..`, or resolves (through a
    /// symlink) to a file outside the checkout.
    OutsideCheckout {
        #[allow(missing_docs)]
        manifest: PathBuf,
        #[allow(missing_docs)]
        file: String,
    },
    /// A path that goes into a `cargo::rerun-if-changed` line has a line break, which would start
    /// another cargo instruction.
    LineBreakInPath {
        /// The path.
        path: PathBuf,
    },
    /// A font file's SHA-256 is not the one its manifest line gives: the file is damaged, or the
    /// checkout's files and manifest are out of step.
    HashMismatch {
        /// The manifest.
        manifest: PathBuf,
        /// The font file, as the manifest line names it.
        file: String,
        /// The SHA-256 the manifest line gives.
        expected: String,
        /// The SHA-256 of the file on disk.
        actual: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSet => {
                write!(f, "{REQUIRED_VAR}=1 but {DIR_VAR} is not: set {DIR_VAR} to the absolute path of a storytold/craft-fonts checkout")
            }
            Self::Read { path, source } => {
                write!(f, "cannot read {} ({DIR_VAR} must be the absolute path of a storytold/craft-fonts checkout): {source}", path.display())
            }
            Self::Parse { manifest, error } => write!(f, "{}: {error}", manifest.display()),
            Self::NoFaces { manifest } => write!(f, "{REQUIRED_VAR}=1 but no face in {} was selected", manifest.display()),
            Self::MissingScripts { manifest, scripts } => {
                write!(f, "{REQUIRED_VAR}=1 but {} has no face for {}", manifest.display(), scripts.join(", "))
            }
            Self::Write { path, source } => write!(f, "cannot write {}: {source}", path.display()),
            Self::NoOutDir => write!(f, "OUT_DIR is not set: call craft-fonts-build from a build script, or pass an absolute out_file"),
            Self::Subset { path, reason } => write!(f, "cannot subset {}: {reason}", path.display()),
            Self::UnknownFamilies { manifest, families, known } => write!(
                f,
                "{} has no family {}; Embed::documents names families as the manifest spells them: {}",
                manifest.display(),
                families.join(", "),
                known.join(", ")
            ),
            Self::NonUtf8Path { path } => write!(f, "cannot embed {}: include_bytes! needs a UTF-8 path", path.display()),
            Self::OutsideCheckout { manifest, file } => {
                write!(f, "{}: {file:?} is not a file inside the checkout", manifest.display())
            }
            Self::LineBreakInPath { path } => write!(f, "{path:?} has a line break: cargo could not be told to watch it"),
            Self::HashMismatch { manifest, file, expected, actual } => {
                write!(f, "{}: {file:?} has SHA-256 {actual}, but the manifest gives {expected}", manifest.display())
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Read { source, .. } | Self::Write { source, .. } => Some(source),
            Self::Parse { error, .. } => Some(error),
            _ => None,
        }
    }
}
