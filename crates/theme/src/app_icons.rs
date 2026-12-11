//! App-icon set files: schema `craft-app-icons`, version 1. A set holds each app's own icon, keyed by app id: a
//! full-colour master and optional drawings for 16, 24 and 32 px, each SVG or PNG. A theme names a set with
//! `app_icons`, apart from its in-app icon pack. [`parse`] reads and validates one, [`fn@write`] produces the stable
//! text form, and [`to_file`] wraps an [`AppIconSetDef`] that has no file.
//!
//! PNG data is base64 in the file. Only a PNG's header is read here, for its size; the image is decoded where it is
//! drawn, and SVG text is checked there too, so a drawing that fails shows the app's shipped icon. Like
//! [`format`](crate::format), this module does no I/O.

use std::{collections::BTreeMap, sync::Arc};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value};

use crate::format::{ErrorKind, FormatError, FormatErrors, Parser, check_header, emit, read_object};
use crate::{AppIconSetId, AppId};

/// The `schema` value of an app-icon set file.
pub const SCHEMA: &str = "craft-app-icons";
/// The set file format this crate reads and writes.
pub const SCHEMA_VERSION: u64 = 1;
/// Larger set files are refused without being parsed: room for about twenty apps, each with a raster master of up to
/// 1 MiB plus small drawings, base64 included.
pub const MAX_APP_ICONS_BYTES: usize = 32 * 1024 * 1024;
/// The most bytes of an SVG master's text.
pub const MAX_SVG_MASTER_BYTES: usize = 256 * 1024;
/// The most bytes of a PNG master, decoded.
pub const MAX_PNG_MASTER_BYTES: usize = 2 * 1024 * 1024;
/// The least side of a PNG master, in pixels.
pub const MIN_PNG_MASTER_SIDE: u32 = 1024;
/// The greatest side of a PNG master, in pixels: it bounds the memory of decoding one.
pub const MAX_PNG_MASTER_SIDE: u32 = 4096;
/// The most bytes of a small drawing: SVG text, or a PNG decoded.
pub const MAX_SMALL_BYTES: usize = 64 * 1024;
/// A small PNG drawing's side is its size times 1 to this, for high-density screens.
pub const MAX_SMALL_SCALE: u32 = 4;

/// Top-level keys in the order a file lists them; other keys follow, sorted.
const TOP_ORDER: [&str; 6] = ["schema", "schema_version", "id", "name", "version", "apps"];

const DRAWING: &str = "an object with one of \"svg\" (SVG text) or \"png\" (base64 PNG data)";
const BASE64: &str = "base64 PNG data";
const PNG_DATA: &str = "PNG data";
const PNG_MASTER: &str = "a square PNG of 1024 to 4096 px";
const SIZE_KEY: &str = "a drawing size: \"16\", \"24\" or \"32\"";

/// A size an app icon may have its own drawing for, where the master does not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, craft_ui_macros::PlainData)]
pub enum SmallSize {
    /// 16 px.
    Px16,
    /// 24 px.
    Px24,
    /// 32 px.
    Px32,
}

impl SmallSize {
    /// Every size, smallest first.
    pub const ALL: [SmallSize; 3] = [SmallSize::Px16, SmallSize::Px24, SmallSize::Px32];

    /// The size in pixels.
    pub fn px(self) -> u32 {
        match self {
            SmallSize::Px16 => 16,
            SmallSize::Px24 => 24,
            SmallSize::Px32 => 32,
        }
    }

    /// The key of the size in a file's `sizes`.
    pub fn key(self) -> &'static str {
        match self {
            SmallSize::Px16 => "16",
            SmallSize::Px24 => "24",
            SmallSize::Px32 => "32",
        }
    }

    fn of_key(key: &str) -> Option<SmallSize> {
        SmallSize::ALL.into_iter().find(|size| size.key() == key)
    }

    fn png_rule(self) -> &'static str {
        match self {
            SmallSize::Px16 => "a square PNG of 16, 32, 48 or 64 px",
            SmallSize::Px24 => "a square PNG of 24, 48, 72 or 96 px",
            SmallSize::Px32 => "a square PNG of 32, 64, 96 or 128 px",
        }
    }
}

/// A PNG image's bytes and the size its header gives.
#[derive(Clone, Debug, PartialEq, Eq, craft_ui_macros::PlainData)]
pub struct Png {
    bytes: Arc<[u8]>,
    width: u32,
    height: u32,
}

impl Png {
    /// The PNG in `bytes`, when they start with the PNG signature and an `IHDR` header. The rest of the image is not
    /// decoded.
    pub fn read(bytes: Arc<[u8]>) -> Option<Png> {
        const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        let be = |at: usize| bytes.get(at..at + 4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_be_bytes);
        if bytes.get(..8)? != SIGNATURE || be(8)? != 13 || bytes.get(12..16)? != b"IHDR" {
            return None;
        }
        let (width, height) = (be(16)?, be(20)?);
        (width > 0 && height > 0).then_some(Png { bytes, width, height })
    }

    /// The file's bytes.
    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// The width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }
}

/// One drawing of an app icon.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub enum Drawing {
    /// SVG text, full colour.
    Svg(Arc<str>),
    /// A PNG image.
    Png(Png),
}

/// One app's icon in a set.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct AppIcon {
    /// The full-colour master, drawn at every size without a drawing of its own.
    pub master: Drawing,
    /// Drawings for the small sizes where the master does not read.
    pub sizes: BTreeMap<SmallSize, Drawing>,
    #[plain_data(assume = "serde_json values: plain data with no interior mutability")]
    raw: Map<String, Value>,
}

impl AppIcon {
    /// An icon with only a master.
    pub fn new(master: Drawing) -> Self {
        AppIcon { master, sizes: BTreeMap::new(), raw: Map::new() }
    }
}

/// A set: its identity and each app's icon.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct AppIconSetDef {
    /// The set's id, which is also its library file name. Never a `craft.` id.
    pub id: AppIconSetId,
    /// The display name.
    pub name: String,
    /// The author's revision of the set.
    pub version: u32,
    /// The icons by app id. Ids of apps that are not installed are kept.
    pub apps: BTreeMap<AppId, AppIcon>,
}

/// A parsed set file: the set and the JSON it came from, so that [`fn@write`] keeps unknown keys, at the top level and
/// in each app's entry.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct AppIconSetFile {
    /// The set. [`fn@write`] refuses one that [`AppIconSetDef::validate`] rejects.
    pub set: AppIconSetDef,
    #[plain_data(assume = "serde_json values: plain data with no interior mutability")]
    raw: Map<String, Value>,
}

/// A set file for `set`, as if it had been parsed from the file [`fn@write`] produces. Fails when
/// [`AppIconSetDef::validate`] does.
pub fn to_file(set: &AppIconSetDef) -> Result<AppIconSetFile, FormatErrors> {
    set.validate()?;
    Ok(AppIconSetFile { set: set.clone(), raw: Map::new() })
}

/// Parses and validates a set file. Every field error is reported, not only the first.
pub fn parse(bytes: &[u8]) -> Result<AppIconSetFile, FormatErrors> {
    from_object(read_object(bytes, SCHEMA, SCHEMA_VERSION, MAX_APP_ICONS_BYTES)?)
}

/// A set file nested inside another file (a theme file's `embedded`): the same checks as [`parse`], the size limit
/// applied to the text [`fn@write`] gives.
pub(crate) fn parse_value(raw: Map<String, Value>) -> Result<AppIconSetFile, FormatErrors> {
    check_header(&raw, SCHEMA, SCHEMA_VERSION)?;
    let file = from_object(raw)?;
    write(&file)?;
    Ok(file)
}

fn from_object(raw: Map<String, Value>) -> Result<AppIconSetFile, FormatErrors> {
    let mut p = Parser::new();
    let id = p.id(&raw, AppIconSetId::parse_user);
    let name = p.name(&raw);
    let version = p.version(&raw);
    let apps = p.at("apps", |p| match raw.get("apps") {
        None | Some(Value::Null) => {
            p.fail(ErrorKind::Missing);
            None
        }
        Some(Value::Object(apps)) => Some(app_entries(p, apps)),
        Some(_) => {
            p.fail(ErrorKind::WrongType { expected: "an object" });
            None
        }
    });
    match (id, apps) {
        (Some(id), Some(apps)) if p.errors.is_empty() => {
            let name = name.unwrap_or_else(|| id.as_str().to_owned());
            Ok(AppIconSetFile { set: AppIconSetDef { id, name, version, apps }, raw })
        }
        _ => Err(FormatErrors(p.errors)),
    }
}

fn app_entries(p: &mut Parser, apps: &Map<String, Value>) -> BTreeMap<AppId, AppIcon> {
    let mut out = BTreeMap::new();
    for (key, value) in apps {
        p.at(key, |p| {
            let Ok(app) = AppId::parse(key) else {
                p.fail(ErrorKind::BadAppId);
                return;
            };
            let Value::Object(entry) = value else {
                p.fail(ErrorKind::WrongType { expected: "an object" });
                return;
            };
            let master = p.at("master", |p| match entry.get("master") {
                None | Some(Value::Null) => {
                    p.fail(ErrorKind::Missing);
                    None
                }
                Some(v) => drawing(p, v, Slot::Master),
            });
            let mut sizes = BTreeMap::new();
            p.at("sizes", |p| match entry.get("sizes") {
                None | Some(Value::Null) => {}
                Some(Value::Object(map)) => {
                    for (key, v) in map {
                        p.at(key, |p| match SmallSize::of_key(key) {
                            Some(size) => {
                                if let Some(d) = drawing(p, v, Slot::Small(size)) {
                                    sizes.insert(size, d);
                                }
                            }
                            None => p.fail(ErrorKind::BadValue { expected: SIZE_KEY }),
                        });
                    }
                }
                Some(_) => p.fail(ErrorKind::WrongType { expected: "an object" }),
            });
            if let Some(master) = master {
                let mut raw = entry.clone();
                raw.remove("master");
                raw.remove("sizes");
                out.insert(app, AppIcon { master, sizes, raw });
            }
        });
    }
    out
}

/// Which drawing of an icon a value is, for its limits.
#[derive(Clone, Copy)]
enum Slot {
    Master,
    Small(SmallSize),
}

impl Slot {
    fn max_svg(self) -> (usize, &'static str) {
        match self {
            Slot::Master => (MAX_SVG_MASTER_BYTES, "SVG text of at most 256 KiB"),
            Slot::Small(_) => (MAX_SMALL_BYTES, "SVG text of at most 64 KiB"),
        }
    }

    fn max_png(self) -> (usize, &'static str) {
        match self {
            Slot::Master => (MAX_PNG_MASTER_BYTES, "a PNG of at most 2 MiB"),
            Slot::Small(_) => (MAX_SMALL_BYTES, "a PNG of at most 64 KiB"),
        }
    }

    fn png_rule(self) -> &'static str {
        match self {
            Slot::Master => PNG_MASTER,
            Slot::Small(size) => size.png_rule(),
        }
    }

    fn fits(self, png: &Png) -> bool {
        let side = png.width;
        png.height == side
            && match self {
                Slot::Master => (MIN_PNG_MASTER_SIDE..=MAX_PNG_MASTER_SIDE).contains(&side),
                Slot::Small(size) => side.is_multiple_of(size.px()) && (1..=MAX_SMALL_SCALE).contains(&(side / size.px())),
            }
    }

    /// What is wrong with `drawing` in this slot, with the key under the drawing it concerns.
    fn check(self, drawing: &Drawing) -> Option<(&'static str, ErrorKind)> {
        match drawing {
            Drawing::Svg(svg) => {
                let (limit, rule) = self.max_svg();
                (svg.len() > limit).then_some(("svg", ErrorKind::BadValue { expected: rule }))
            }
            Drawing::Png(png) => {
                let (limit, rule) = self.max_png();
                if png.bytes.len() > limit {
                    Some(("png", ErrorKind::BadValue { expected: rule }))
                } else {
                    (!self.fits(png)).then_some(("png", ErrorKind::BadValue { expected: self.png_rule() }))
                }
            }
        }
    }
}

fn drawing(p: &mut Parser, value: &Value, slot: Slot) -> Option<Drawing> {
    let Value::Object(map) = value else {
        p.fail(ErrorKind::WrongType { expected: DRAWING });
        return None;
    };
    let drawing = match (map.len(), map.get("svg"), map.get("png")) {
        (1, Some(Value::String(svg)), None) => Drawing::Svg(Arc::from(svg.as_str())),
        (1, None, Some(Value::String(data))) => {
            let png = p.at("png", |p| {
                let Ok(bytes) = STANDARD.decode(data) else {
                    p.fail(ErrorKind::BadValue { expected: BASE64 });
                    return None;
                };
                let png = Png::read(Arc::from(bytes));
                if png.is_none() {
                    p.fail(ErrorKind::BadValue { expected: PNG_DATA });
                }
                png
            })?;
            Drawing::Png(png)
        }
        _ => {
            p.fail(ErrorKind::BadValue { expected: DRAWING });
            return None;
        }
    };
    match slot.check(&drawing) {
        Some((key, kind)) => {
            p.at(key, |p| p.fail(kind));
            None
        }
        None => Some(drawing),
    }
}

impl AppIconSetDef {
    /// Checks the set against what [`parse`] accepts: a user id and every drawing within its limits. The file size is
    /// checked by [`fn@write`].
    pub fn validate(&self) -> Result<(), FormatErrors> {
        let mut errors = Vec::new();
        if let Err(e) = AppIconSetId::parse_user(self.id.as_str()) {
            errors.push(FormatError { path: vec!["id".to_owned()], kind: ErrorKind::BadId(e) });
        }
        for (app, icon) in &self.apps {
            let slots = std::iter::once((Slot::Master, "master".to_owned(), &icon.master))
                .chain(icon.sizes.iter().map(|(size, d)| (Slot::Small(*size), format!("sizes.{}", size.key()), d)));
            for (slot, at, drawing) in slots {
                if let Some((key, kind)) = slot.check(drawing) {
                    let mut path = vec!["apps".to_owned(), app.as_str().to_owned()];
                    path.extend(at.split('.').map(str::to_owned));
                    path.push(key.to_owned());
                    errors.push(FormatError { path, kind });
                }
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(FormatErrors(errors)) }
    }
}

/// One edit of a set's drawings: the edits a theme editor makes, each one undo step.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum AppIconsEdit {
    /// Draws app `app`'s master with `drawing`, adding an entry for the app when it has none.
    SetMaster {
        /// The app.
        app: AppId,
        /// The drawing.
        drawing: Drawing,
    },
    /// Draws app `app` at `size` with `drawing`; the app must have an entry.
    SetSmall {
        /// The app.
        app: AppId,
        /// The size.
        size: SmallSize,
        /// The drawing.
        drawing: Drawing,
    },
    /// Removes app `app`'s drawing for `size`, so the master shows there.
    RemoveSmall {
        /// The app.
        app: AppId,
        /// The size.
        size: SmallSize,
    },
    /// Makes `icon` app `app`'s entry, as it was in a saved set.
    SetApp {
        /// The app.
        app: AppId,
        /// The entry.
        icon: AppIcon,
    },
    /// Removes app `app`'s entry, so the app shows its shipped icon.
    RemoveApp {
        /// The app.
        app: AppId,
    },
}

/// `set` with `edit` made. Fails with [`AppIconSetDef::validate`]'s errors when the result is not a valid set (a
/// drawing over its limit, a PNG of the wrong size), or with `Missing` at `apps.<app>.master` for a small drawing of
/// an app without an entry.
pub fn apply(set: &AppIconSetDef, edit: &AppIconsEdit) -> Result<AppIconSetDef, FormatErrors> {
    let mut after = set.clone();
    match edit {
        AppIconsEdit::SetMaster { app, drawing } => match after.apps.get_mut(app) {
            Some(icon) => icon.master = drawing.clone(),
            None => {
                after.apps.insert(app.clone(), AppIcon::new(drawing.clone()));
            }
        },
        AppIconsEdit::SetSmall { app, size, drawing } => match after.apps.get_mut(app) {
            Some(icon) => {
                icon.sizes.insert(*size, drawing.clone());
            }
            None => {
                let path = vec!["apps".to_owned(), app.as_str().to_owned(), "master".to_owned()];
                return Err(FormatErrors(vec![FormatError { path, kind: ErrorKind::Missing }]));
            }
        },
        AppIconsEdit::RemoveSmall { app, size } => {
            if let Some(icon) = after.apps.get_mut(app) {
                icon.sizes.remove(size);
            }
        }
        AppIconsEdit::SetApp { app, icon } => {
            after.apps.insert(app.clone(), icon.clone());
        }
        AppIconsEdit::RemoveApp { app } => {
            after.apps.remove(app);
        }
    }
    after.validate()?;
    Ok(after)
}

/// One difference between two versions of a set.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum AppIconsChange {
    /// An app has an entry in only one of the two: added or removed.
    App {
        /// The app.
        app: AppId,
        /// The entry before; none when the app showed its shipped icon.
        saved: Option<AppIcon>,
        /// The entry after; none when the app shows its shipped icon.
        draft: Option<AppIcon>,
    },
    /// The master of an app with an entry in both differs.
    Master {
        /// The app.
        app: AppId,
        /// The drawing before.
        saved: Drawing,
        /// The drawing after.
        draft: Drawing,
    },
    /// The drawing of an app with an entry in both differs at one size: added, replaced or removed.
    Small {
        /// The app.
        app: AppId,
        /// The size.
        size: SmallSize,
        /// The drawing before; none when the master showed there.
        saved: Option<Drawing>,
        /// The drawing after; none when the master shows there.
        draft: Option<Drawing>,
    },
}

impl AppIconsChange {
    /// The edit that sets this difference back to the saved value.
    pub fn revert(&self) -> AppIconsEdit {
        match self {
            AppIconsChange::App { app, saved: Some(icon), .. } => AppIconsEdit::SetApp { app: app.clone(), icon: icon.clone() },
            AppIconsChange::App { app, saved: None, .. } => AppIconsEdit::RemoveApp { app: app.clone() },
            AppIconsChange::Master { app, saved, .. } => AppIconsEdit::SetMaster { app: app.clone(), drawing: saved.clone() },
            AppIconsChange::Small { app, size, saved: Some(drawing), .. } => {
                AppIconsEdit::SetSmall { app: app.clone(), size: *size, drawing: drawing.clone() }
            }
            AppIconsChange::Small { app, size, saved: None, .. } => AppIconsEdit::RemoveSmall { app: app.clone(), size: *size },
        }
    }
}

/// The differences from `saved` to `draft`, by app: an app in only one of them is one change; otherwise its master,
/// then each size.
pub fn diff(saved: &AppIconSetDef, draft: &AppIconSetDef) -> Vec<AppIconsChange> {
    let mut out = Vec::new();
    let apps: std::collections::BTreeSet<&AppId> = saved.apps.keys().chain(draft.apps.keys()).collect();
    for app in apps {
        match (saved.apps.get(app), draft.apps.get(app)) {
            (Some(before), Some(after)) => {
                if before.master != after.master {
                    out.push(AppIconsChange::Master { app: app.clone(), saved: before.master.clone(), draft: after.master.clone() });
                }
                for size in SmallSize::ALL {
                    let (was, now) = (before.sizes.get(&size), after.sizes.get(&size));
                    if was != now {
                        out.push(AppIconsChange::Small { app: app.clone(), size, saved: was.cloned(), draft: now.cloned() });
                    }
                }
            }
            (before, after) => out.push(AppIconsChange::App { app: app.clone(), saved: before.cloned(), draft: after.cloned() }),
        }
    }
    out
}

fn drawing_value(drawing: &Drawing) -> Value {
    let mut map = Map::new();
    match drawing {
        Drawing::Svg(svg) => map.insert("svg".to_owned(), Value::String(svg.to_string())),
        Drawing::Png(png) => map.insert("png".to_owned(), Value::String(STANDARD.encode(&png.bytes))),
    };
    Value::Object(map)
}

/// The file's JSON: known values from `file.set`, unknown keys from the file that was parsed.
pub(crate) fn to_value(file: &AppIconSetFile) -> Result<Value, FormatErrors> {
    let set = &file.set;
    set.validate()?;
    let mut raw = file.raw.clone();
    raw.insert("schema".to_owned(), SCHEMA.into());
    raw.insert("schema_version".to_owned(), SCHEMA_VERSION.into());
    raw.insert("id".to_owned(), set.id.as_str().into());
    raw.insert("name".to_owned(), set.name.as_str().into());
    raw.insert("version".to_owned(), set.version.into());
    let apps = set
        .apps
        .iter()
        .map(|(app, icon)| {
            let mut entry = icon.raw.clone();
            entry.insert("master".to_owned(), drawing_value(&icon.master));
            if icon.sizes.is_empty() {
                entry.remove("sizes");
            } else {
                let sizes = icon.sizes.iter().map(|(size, d)| (size.key().to_owned(), drawing_value(d))).collect();
                entry.insert("sizes".to_owned(), Value::Object(sizes));
            }
            (app.as_str().to_owned(), Value::Object(entry))
        })
        .collect();
    raw.insert("apps".to_owned(), Value::Object(apps));
    Ok(Value::Object(raw))
}

/// The file as pretty-printed JSON ending in a newline. Fails with [`AppIconSetDef::validate`]'s errors, or when the
/// text would be over [`MAX_APP_ICONS_BYTES`], so the text always parses.
pub fn write(file: &AppIconSetFile) -> Result<String, FormatErrors> {
    let value = to_value(file)?;
    let mut out = String::new();
    emit(&value, 0, Some(&TOP_ORDER), &mut out);
    out.push('\n');
    if out.len() > MAX_APP_ICONS_BYTES {
        return Err(FormatErrors(vec![FormatError { path: Vec::new(), kind: ErrorKind::TooLarge { len: out.len(), limit: MAX_APP_ICONS_BYTES } }]));
    }
    Ok(out)
}
