//! Document fonts and missing fonts (F14.08): which fonts a document's text uses, which of them
//! are not installed, and the dialog that lists them with a replacement for each (Photoshop's
//! "missing fonts" warning on open; VectorCraft's and FigCraft's Document Fonts lists).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{DisplayOrder, ItemSource};
use craft_font_catalog::{Catalog, CatalogView, FaceInfo, Match, has_technology, split_format_suffix};
use craft_ui::contract::{Bind, Props as _, SaveKey, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing};
use craft_ui::dialog::{Dialog, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::sections::{DialogRole, FooterButton, HeaderStrength, Section};
use egui::Ui;

use crate::picker::FontPicker;

/// The family text falls back to when a missing font gets no replacement (PhotoCraft's default
/// type family).
const DEFAULT_FAMILY: &str = "Inter";

/// Whether the Document Fonts section is open, kept across runs.
const DOCUMENT_FONTS_OPEN: SaveKey = SaveKey::new("font_manager.documentFonts");

craft_ui::words! {
    /// The dialog's words, English by default.
    #[non_exhaustive]
    pub struct MissingFontsWords {
        title: "missingFonts.title" = "Missing Fonts";
        /// `{n}` the number of missing fonts.
        message: count "missingFonts.message" = "{n} font used in this document is not installed." | "{n} fonts used in this document are not installed.";
        font: "missingFonts.font" = "Font";
        replace_with: "missingFonts.replaceWith" = "Replace With";
        default_replacement: "missingFonts.default" = "Default font";
        replace: "missingFonts.replace" = "Replace Fonts";
        dont_replace: "missingFonts.dontReplace" = "Don't Replace";
        used_fonts: "missingFonts.usedFonts" = "Document Fonts";
        installed: "missingFonts.installed" = "Installed";
        missing: "missingFonts.missing" = "Missing";
        warning: template "missingFonts.warning" = "font '{family}' is not installed; text may render using a fallback face";
        /// The note for a shown font that is not installed, with `{family}` the missing family and `{face}` the face shown
        /// in its place.
        shown_as: template "missingFonts.shownAs" = "{family} isn't installed on this computer, so its text is shown in {face}. Line breaks and page count can differ from where the document was made.";
        /// The advice that follows the note when the host's list has a row that adds a font.
        add_font: "missingFonts.addFont" = "If you have the font file, add it with Add Font… at the end of this list.";
        missing_font: template "missingFonts.missingFont" = "{font} ({status})";
        installed_style: template "missingFonts.installedStyle" = "{status} ({style})";
        font_status: template "missingFonts.fontStatus" = "{font}: {status}";
    }
}

/// A font a document names: family and style as stored in the document.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DocumentFont {
    /// The family name as the document stores it.
    pub family: String,
    /// The style name as the document stores it.
    pub style: String,
    /// The PostScript name, when the document stores one (PDF, PSD).
    pub postscript_name: Option<String>,
}

impl DocumentFont {
    /// A font named `family` in `style`, with the PostScript name when the document stores one.
    pub fn new(family: &str, style: &str, postscript_name: Option<&str>) -> Self {
        DocumentFont { family: family.to_owned(), style: style.to_owned(), postscript_name: postscript_name.map(str::to_owned) }
    }
}

/// Whether a document font resolves on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontStatus {
    /// Installed as named.
    Installed,
    /// Another style of the family stands in (`Match::Style` in the catalog).
    OtherStyle(String),
    /// Nothing matches; text shapes with the default font until replaced.
    Missing,
}

/// A document font with its status.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocumentFontRow {
    /// The font the document names.
    pub font: DocumentFont,
    /// Whether it resolves on this machine.
    pub status: FontStatus,
}

/// Resolve each of `fonts` against the installed catalog, document order kept, duplicates merged.
/// A font with an empty family is `Installed`; one whose PostScript name an installed face has is
/// `Installed` whatever its family says; otherwise family and style go through
/// [`Catalog::resolve`]. A name with a format suffix (`Minion Pro (OTF)`) counts only a face of
/// that technology.
// pc: crates/engine/src/cmd/type_extra_cmds.rs:617 `missing_fonts` (PostScript name first, then
// family + style through `Catalog::resolve`).
pub fn document_fonts(catalog: &Catalog, fonts: &[DocumentFont]) -> Vec<DocumentFontRow> {
    rows_of(fonts, |name| catalog.by_postscript_name(name), |family, style| catalog.resolve(family, style))
}

/// [`document_fonts`] in a document's view of the catalog ([`Catalog::view`]): the document's own fonts count as
/// installed, and they supersede the catalog's faces they replace.
pub fn document_fonts_in(view: &CatalogView, fonts: &[DocumentFont]) -> Vec<DocumentFontRow> {
    rows_of(fonts, |name| view.by_postscript_name(name), |family, style| view.resolve(family, style))
}

/// [`document_fonts`]' rule over the lookups `by_postscript_name` and `resolve`.
fn rows_of(
    fonts: &[DocumentFont],
    by_postscript_name: impl Fn(&str) -> Option<FaceInfo>,
    resolve: impl Fn(&str, &str) -> Option<(FaceInfo, Match)>,
) -> Vec<DocumentFontRow> {
    let mut rows: Vec<DocumentFontRow> = Vec::new();
    for font in fonts {
        if rows.iter().any(|r| r.font == *font) {
            continue;
        }
        let named_face =
            |ps: &str| by_postscript_name(ps).is_some_and(|face| of_named_technology(ps, face.postscript_name.as_deref().into_iter(), &face));
        let status = if font.family.is_empty() || font.postscript_name.as_deref().is_some_and(named_face) {
            FontStatus::Installed
        } else {
            match resolve(&font.family, &font.style) {
                Some((face, _)) if !of_named_technology(&font.family, face_names(&face), &face) => FontStatus::Missing,
                Some((_, Match::Exact)) => FontStatus::Installed,
                Some((face, Match::NearestStyle)) => FontStatus::OtherStyle(face.style),
                None => FontStatus::Missing,
            }
        };
        rows.push(DocumentFontRow { font: font.clone(), status });
    }
    rows
}

/// Whether `face`, found for `name`, is of the technology a format suffix of `name` names (`"Minion Pro (OTF)"`); true
/// when `name` has no suffix or is one of `own`, the face's names of the kind looked up (its PostScript name for a
/// PostScript name, [`face_names`] for a family), which the catalog finds before it reads a suffix. A face of another
/// technology only stands in for the font, which stays missing.
pub(crate) fn of_named_technology<'a>(name: &str, mut own: impl Iterator<Item = &'a str>, face: &FaceInfo) -> bool {
    match split_format_suffix(name) {
        Some((_, suffix)) if !own.any(|own| name_key(own) == name_key(name)) => has_technology(face, suffix),
        _ => true,
    }
}

/// The names the catalog finds `face` by before it reads a format suffix ([`Catalog::resolve`]): its family, legacy,
/// WWS, localized, full and PostScript names.
pub(crate) fn face_names(face: &FaceInfo) -> impl Iterator<Item = &str> {
    [
        Some(face.family.as_str()),
        face.legacy_family.as_deref(),
        face.wws_family.as_deref(),
        face.full_name.as_deref(),
        face.postscript_name.as_deref(),
    ]
    .into_iter()
    .flatten()
    .chain(face.localized_families.iter().map(|n| n.name.as_str()))
}

/// `name` as the catalog compares other names than a family's own: its letters and digits, in lower case.
pub(crate) fn name_key(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// One warning per missing family for the open job's warning list, in document order, worded by
/// `words` (PhotoCraft's `missing_font_warnings` text by default).
// pc: crates/engine/src/cmd/type_extra_cmds.rs:647 `missing_font_warnings`.
pub fn missing_font_warnings(rows: &[DocumentFontRow], words: &MissingFontsWords) -> Vec<String> {
    let mut families: Vec<&str> = Vec::new();
    for row in rows.iter().filter(|r| r.status == FontStatus::Missing) {
        if !families.contains(&row.font.family.as_str()) {
            families.push(&row.font.family);
        }
    }
    families.into_iter().map(|family| words.warning.fill(&[("family", family)])).collect()
}

/// What the user chose for the missing fonts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MissingFontsResult {
    /// (missing font, replacement family) for every row the user set; the default font where unset.
    pub replacements: Vec<(DocumentFont, String)>,
}

/// The Missing Fonts dialog on the dialog host, opened by the app when a document with missing
/// fonts opens or when the user picks Type › Manage Missing Fonts.
///
/// A message with the count, then a row per missing font: its name (marked missing) and the
/// [`FontPicker`] that picks its replacement, a Document Fonts section listing every font with its status, and
/// the footer Replace Fonts (default) / Don't Replace (Cancel). Tab walks the pickers; Enter is Replace Fonts
/// unless a picker holds it. Result: [`MissingFontsResult`] on Replace; Cancel leaves the text on the default font
/// with the names kept.
#[derive(craft_ui::contract::Pattern)]
pub struct MissingFontsDialog {
    id: DialogId,
    rows: Vec<DocumentFontRow>,
    catalog: Arc<Catalog>,
    replacements: Vec<Option<String>>,
    default_family: String,
}

impl MissingFontsDialog {
    /// Over `rows` from [`document_fonts`]; only `Missing` rows get a replacement picker.
    pub fn new(catalog: Arc<Catalog>, rows: Vec<DocumentFontRow>) -> Self {
        let n = rows.len();
        MissingFontsDialog { id: dialog_id("missing-fonts"), rows, catalog, replacements: vec![None; n], default_family: DEFAULT_FAMILY.to_owned() }
    }

    /// The family a missing font gets when the user sets none (default `Inter`, PhotoCraft's
    /// default type family).
    pub fn default_family(mut self, family: impl Into<String>) -> Self {
        self.default_family = family.into();
        self
    }

    /// How many rows are missing.
    pub fn missing_count(&self) -> usize {
        self.rows.iter().filter(|r| r.status == FontStatus::Missing).count()
    }
}

/// The text rows of the Document Fonts list as a collection source.
struct Listed<'a>(&'a [String]);

impl DisplayOrder<usize> for Listed<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.0[at].as_str()))
    }
}

impl ItemSource<usize> for Listed<'_> {}

impl StackDialog for MissingFontsDialog {
    type Result = MissingFontsResult;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _stack: &DialogStack) -> Option<DialogResult<MissingFontsResult>> {
        let env = Env::of(ui);
        let words = env.words::<MissingFontsWords>();
        let Self { rows, catalog, replacements, default_family, .. } = self;
        let missing = rows.iter().filter(|r| r.status == FontStatus::Missing).count() as u64;
        let message = words.message.text(missing, &env.format().integer(missing));
        let listed: Vec<String> = rows.iter().map(|row| status_line(row, &words)).collect();
        let shown = Dialog::new(words.title.clone())
            .buttons([
                FooterButton::new(words.replace.clone(), DialogRole::Accept),
                FooterButton::new(words.dont_replace.clone(), DialogRole::Cancel),
            ])
            .show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Text::new(message.clone()).show(ui);
                    Section::fixed(words.replace_with.clone()).strength(HeaderStrength::Caption).show(ui, |ui, _| {
                        FieldGroup::new(words.replace_with.clone()).show(ui, |ui, _| {
                            for (i, row) in rows.iter().enumerate().filter(|(_, r)| r.status == FontStatus::Missing) {
                                let name = font_name(&row.font);
                                let label = Label::from(words.missing_font.fill(&[("font", &name), ("status", words.missing.as_str())]));
                                Field::new(label.clone()).show(ui, |ui, _| {
                                    let mut current = replacements[i].clone().unwrap_or_else(|| default_family.clone());
                                    let out = FontPicker::new(label.clone(), Bind::bound(&mut current), catalog).show(ui);
                                    if let Some(picked) = out.picked {
                                        replacements[i] = Some(picked);
                                    }
                                });
                            }
                        });
                    });
                    Section::new(words.used_fonts.clone()).initially_open(false).remember(DOCUMENT_FONTS_OPEN).show(ui, |ui, _| {
                        List::<usize>::new(words.font.clone()).select(SelectMode::Single).sizing(Sizing::Content).max_rows(6).show_items(
                            ui,
                            &Listed(&listed),
                            &mut |key, _| ListRow::new(listed[*key].clone()),
                        );
                    });
                });
            });
        shown.output.result(|| {
            let replacements = rows
                .iter()
                .zip(replacements.iter())
                .filter(|(r, _)| r.status == FontStatus::Missing)
                .map(|(r, to)| (r.font.clone(), to.clone().unwrap_or_else(|| default_family.clone())))
                .collect();
            MissingFontsResult { replacements }
        })
    }
}

fn font_name(font: &DocumentFont) -> String {
    if font.style.is_empty() { font.family.clone() } else { format!("{} {}", font.family, font.style) }
}

/// The Document Fonts line of a row: the font and its status.
fn status_line(row: &DocumentFontRow, words: &MissingFontsWords) -> String {
    let status = match &row.status {
        FontStatus::Installed => words.installed.as_str().to_owned(),
        FontStatus::OtherStyle(style) => words.installed_style.fill(&[("status", words.installed.as_str()), ("style", style.as_str())]),
        FontStatus::Missing => words.missing.as_str().to_owned(),
    };
    words.font_status.fill(&[("font", &font_name(&row.font)), ("status", &status)])
}
