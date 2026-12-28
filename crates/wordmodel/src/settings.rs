use super::{Deserialize, Rgb, Serialize, math, section, styles};

/// A bibliography source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Source {
    /// Unique tag cited by CITATION fields.
    pub tag: String,
    /// book, bookSection, article (journal), periodical, conference, report, website, film, other
    pub kind: String,
    /// "Last, First; Last, First"
    pub author: String,
    /// A corporate author ("World Health Organization"): written as it is, never split into
    /// names, and in place of `author` when set (Create Source › Corporate Author, `b:Corporate`,
    /// #4848).
    pub corporate: String,
    pub title: String,
    pub year: String,
    pub publisher: String,
    pub city: String,
    pub journal: String,
    pub volume: String,
    pub pages: String,
    pub url: String,
    /// More bibliography fields (Create Source › Show All Bibliography Fields).
    pub editor: String,
    /// A translated work's translators, "Last, First; Last, First" like `author` (`b:Translator`).
    pub translator: String,
    pub edition: String,
    pub issue: String,
    pub month: String,
    pub day: String,
    /// Date accessed (websites).
    pub accessed: String,
    pub doi: String,
}

/// A custom document property (File › Info › Properties › Custom). Citation managers keep
/// their per-document preferences here (Zotero: `ZOTERO_PREF_1`, `ZOTERO_PREF_2`…).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomProp {
    pub name: String,
    /// OOXML variant type: `lpwstr`, `i4`, `r8`, `bool`, `filetime`…, or `raw` when `value` is
    /// the property's XML content kept verbatim (vectors, blobs).
    pub kind: String,
    pub value: String,
    /// Bookmark associated with this property (`linkTarget`), retained without evaluating it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_target: Option<String>,
    /// Declared in an ODF document as a user field (§7.4.7 `text:user-field-decl`) rather than
    /// a document property: written back as one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub odf_user_field: bool,
}

/// Document properties (File › Info).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct CoreProps {
    pub title: String,
    pub subject: String,
    pub creator: String,
    pub keywords: String,
    pub description: String,
    pub category: String,
    pub last_modified_by: String,
    pub created: String,
    pub modified: String,
    pub revision: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub track_changes: bool,
    /// Record a tracked cut and paste of a sentence or paragraph as a move (Track moves); off
    /// when the file has `w:doNotTrackMoves` (ECMA-376 §17.15.1.29), and then it is an
    /// ordinary deletion and insertion.
    pub track_moves: bool,
    /// Default tab stop interval, points.
    pub default_tab: f32,
    pub even_odd_headers: bool,
    pub mirror_margins: bool,
    /// The gutter (`w:gutter` of a section's page margins) is added to the top margin instead of
    /// the left one (`w:gutterAtTop`; Page Setup › Gutter position › Top). A document-wide
    /// setting: Word keeps it in `settings.xml`, not per section.
    pub gutter_at_top: bool,
    pub auto_hyphenation: bool,
    /// Hyphenation zone (`w:hyphenationZone`), points: a line is hyphenated only when breaking
    /// it at a word boundary would leave more than this empty at its end.
    pub hyphenation_zone: f32,
    /// Words in capitals may be hyphenated (`w:doNotHyphenateCaps` turns it off).
    pub hyphenate_caps: bool,
    /// Most consecutive lines that may end with a hyphen (`w:consecutiveHyphenLimit`); 0 = no limit.
    pub consecutive_hyphen_limit: u32,
    pub page_color: Option<Rgb>,
    /// Picture or texture page background (Design › Page Color › Fill Effects), drawn over the colour.
    pub page_picture: Option<PagePicture>,
    /// Gradient page background (Fill Effects › Gradient), drawn over the colour and under a
    /// picture: VML `v:fill type="gradient"` (ECMA-376 Part 4 §6.1.2.5) or DrawingML's
    /// `a:gradFill` (Part 1 §20.1.8.33) as a shape fill holds it.
    pub page_gradient: Option<crate::fill::Gradient>,
    /// Pattern page background (Fill Effects › Pattern).
    pub page_pattern: Option<crate::pattern::PagePattern>,
    /// What the page background's VML fill says beyond the fields above: attributes and child
    /// elements (Office's `o:` extensions, a producer's own) kept so a save writes them back.
    #[serde(skip_serializing_if = "PageFillExtra::is_empty")]
    pub page_fill_extra: PageFillExtra,
    pub watermark: Option<Watermark>,
    /// Theme fonts (major = headings, minor = body).
    pub major_font: String,
    pub minor_font: String,
    /// East Asian script (`Hans`, `Hant`, `Jpan`, `Hang`) from `w:themeFontLang/@w:eastAsia`,
    /// used to pick a theme's per-script East Asian font when its main `a:ea` face is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_ea_script: Option<String>,
    /// Theme colours: dk1 lt1 dk2 lt2 accent1..6 hlink folHlink.
    pub theme_colors: Vec<Rgb>,
    pub theme_name: String,
    pub footnote_format: section::NumFormat,
    pub endnote_format: section::NumFormat,
    /// The document's footnote and endnote placement, start and restart (`w:footnotePr` /
    /// `w:endnotePr` in the settings); sections may override them.
    #[serde(skip_serializing_if = "section::NoteProps::is_empty")]
    pub footnote_pr: section::NoteProps,
    #[serde(skip_serializing_if = "section::NoteProps::is_empty")]
    pub endnote_pr: section::NoteProps,
    /// Restrict Editing, when enforced: `readOnly`, `comments`, `trackedChanges`, `forms`, or
    /// `none` when only formatting is restricted (`w:documentProtection w:edit`).
    pub protection: Option<String>,
    /// Restrict Editing limits formatting to the styles that aren't locked, and forbids direct
    /// formatting (`w:formatting="1"`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub protect_formatting: bool,
    /// The protection password's hash, as the file's `w:documentProtection` attributes
    /// (`w:algorithmName`, `w:hashValue`, `w:saltValue`, `w:spinCount`, or the older
    /// `w:cryptAlgorithmSid`, `w:hash`, `w:salt`…). Empty: no password.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub protect_hash: Vec<(String, String)>,
    /// Word compatibility mode the document is laid out in (`compatibilityMode`): 15 for Word
    /// 2013 and later, which places a table's border at the margin rather than its text and lets
    /// justified lines shrink their spaces to fit more text. `None` when omitted from the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat_mode: Option<u32>,
    /// Fonts the document's font table classes as roman (serif, `w:family w:val="roman"`): Word
    /// draws one that isn't installed in a serif face.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roman_fonts: Vec<String>,
    /// `w:doNotUseHTMLParagraphAutoSpacing`: the space between two paragraphs is the first's space
    /// after plus the second's space before, not the larger of the two.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sum_paragraph_spacing: bool,
    /// `w:doNotExpandShiftReturn`: a justified line that ends in a manual line break keeps its
    /// natural spacing; by default Word stretches it to the margin like a wrapped line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub do_not_expand_shift_return: bool,
    /// `w:adjustLineHeightInTable`: the section's document grid sets the line pitch of text in
    /// table cells too; without it, Word lays out cell text off the grid.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adjust_line_height_in_table: bool,
    /// Keep contextual paragraph spacing inside legacy table cells (`allowSpaceOfSameStyleInTable`).
    /// Word ignores the layout override in compatibility mode 15, but the flag still round-trips.
    pub allow_space_of_same_style_in_table: bool,
    /// Drawing grid spacing in points, across and down (View › Gridlines); ECMA-376's default is 1/8 inch.
    pub grid_h: f32,
    pub grid_v: f32,
    /// Equation options (`m:mathPr`), when the document has them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub math: Option<math::MathProps>,
    /// Citation and bibliography style (References › Style) by name, when the document
    /// records one (OOXML's `b:Sources/@StyleName`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bib_style: Option<String>,
    /// The template the document is attached to (Tools › Templates and Add-ins): the target of
    /// `w:attachedTemplate`'s relationship, a path or `file:` URL as the file gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached_template: Option<String>,
    /// Update the document's styles from the attached template when it is opened (`w:linkStyles`).
    pub link_styles: bool,
    /// The zoom the document was saved at (`w:zoom`), restored when it is opened; `None` for 100%
    /// without a fit mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<Zoom>,
    /// Remove personal information when saving (`w:removePersonalInformation`, ECMA-376
    /// §17.15.1.70): the saved file names comment and revision authors "Author" and leaves out
    /// the document's creator and last-modified-by. The open document keeps its real values.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remove_personal_info: bool,
    /// Remove date and time from annotations when saving (`w:removeDateAndTime`, §17.15.1.69):
    /// comments and tracked changes are saved without `w:date`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub remove_date_time: bool,
    /// Hide spelling errors in this document only (`w:hideSpellingErrors`): no squiggles under
    /// misspelled words. Spelling & Grammar (F7) still finds them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_spelling_errors: bool,
    /// Hide grammar errors in this document only (`w:hideGrammaticalErrors`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_grammar_errors: bool,
    /// The document was opened from ODF: the standard's rules that differ from Word's apply as
    /// it is laid out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub odf: Option<OdfLayout>,
}

/// A document opened from ODF, for the layout: rules of the standard that differ from Word's (a
/// paragraph's padding takes room on a side without a border, XSL's box model) apply, and what
/// the file says about laying it out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OdfLayout {
    /// Tab stops are measured from the paragraph's left indent, default ones too (LibreOffice's
    /// `TabsRelativeToIndent` in the file; from the margin when it doesn't say). The document's
    /// explicit stops are held from the margin either way; the default ones are counted from the
    /// indent.
    pub tabs_from_indent: bool,
}

/// A saved zoom: a percentage, or a fit mode (the percentage it last came to).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Zoom {
    /// 10–500.
    pub percent: u32,
    pub fit: Option<ZoomFit>,
}

/// View › Zoom's fit modes a document can be saved in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZoomFit {
    OnePage,
    PageWidth,
    TextWidth,
}

/// Word's compatibility mode for documents that don't state one.
pub const LEGACY_COMPAT_MODE: u32 = 12;

/// The compatibility mode of documents created by Word 2013 and later, and by the app.
pub const COMPAT_MODE_CURRENT: u32 = 15;

/// Word's hyphenation zone when a document doesn't set one (0.25"), points.
pub const DEFAULT_HYPHENATION_ZONE: f32 = 18.0;

/// ECMA-376 §17.15.1.44/45: 180 twentieths of a point when a document doesn't say.
pub const DEFAULT_GRID: f32 = 9.0;

/// A picture fill for the page background (`v:background/v:fill` with an image).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PagePicture {
    /// Key into `Document::media`.
    pub media: String,
    /// `v:fill/@type` (`tile`, `frame`, `tile`...); tiled when `tile`, stretched to the page otherwise.
    pub fill_type: String,
    /// `o:title` of the fill (texture name), kept for round trip.
    pub title: String,
    /// How much of the picture shows through, percent (100 = invisible): VML's `opacity` is its
    /// complement ([MS-ODRAWXML] §2.2).
    pub transparency: f32,
}

/// Attributes and child elements of a page background's VML fill (`v:fill`) that [`Settings`]
/// doesn't model, kept from the file so they go back on a save (ECMA-376 Part 4 §6.1.2.5; the
/// `o:` and `v:` extensions are Office's, [MS-ODRAWXML] §2.2). Only names in the `v:`, `o:` and
/// `w10:` namespaces are kept, since those are the ones a document's root declares.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PageFillExtra {
    /// `(name, value)` of an attribute of `v:fill`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<(String, String)>,
    /// Child elements of `v:fill`, without content (the fills carrying them are empty): their
    /// name and attributes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<VmlElement>,
}

/// A VML element kept from a page fill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmlElement {
    pub name: String,
    pub attrs: Vec<(String, String)>,
}

/// Most attributes of a page fill kept.
pub const MAX_FILL_EXTRA_ATTRS: usize = 32;
/// Most child elements of a page fill kept.
pub const MAX_FILL_EXTRA_CHILDREN: usize = 16;
/// Longest attribute or element name kept.
pub const MAX_FILL_EXTRA_NAME: usize = 64;
/// Longest attribute value kept.
pub const MAX_FILL_EXTRA_VALUE: usize = 512;

impl PageFillExtra {
    pub fn is_empty(&self) -> bool {
        self.attrs.is_empty() && self.children.is_empty()
    }

    /// Whether `name` is one a save may write back: a `v:`, `o:` or `w10:` name (or none), within
    /// [`MAX_FILL_EXTRA_NAME`], whose local name starts with a letter or `_` and otherwise holds
    /// letters, digits, `-` and `_`. A namespace declaration (`xmlns`, `xmlns:*`) is never one:
    /// extension data must not change the namespace scope the writer emits. Neither is a direct
    /// resource reference (`src`, `href`, or VML's `althref` alternate image reference on any
    /// prefix): a save never forwards an external image source to the recipient's viewer.
    pub fn writable_name(name: &str) -> bool {
        if name == "xmlns" || name.starts_with("xmlns:") {
            return false;
        }
        let local = match name.split_once(':') {
            Some((prefix, local)) => {
                if !matches!(prefix, "v" | "o" | "w10") {
                    return false;
                }
                local
            }
            None => name,
        };
        if matches!(local, "src" | "href" | "althref") {
            return false;
        }
        let mut bytes = local.bytes();
        // An XML name cannot start with a digit or `-`.
        let starts = bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_');
        starts && name.len() <= MAX_FILL_EXTRA_NAME && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }

    /// Keep an attribute `v:fill` had, when it can be written back and is within the limits.
    pub fn push_attr(&mut self, name: &str, value: &str) {
        if self.attrs.len() >= MAX_FILL_EXTRA_ATTRS || !Self::writable_name(name) || value.len() > MAX_FILL_EXTRA_VALUE {
            return;
        }
        if self.attrs.iter().any(|(n, _)| n == name) {
            return;
        }
        self.attrs.push((name.to_string(), value.to_string()));
    }

    /// Keep a child element `v:fill` had, when it can be written back and is within the limits.
    pub fn push_child(&mut self, name: &str, attrs: &[(String, String)]) {
        if self.children.len() >= MAX_FILL_EXTRA_CHILDREN || !Self::writable_name(name) {
            return;
        }
        let mut kept = Vec::new();
        for (n, v) in attrs {
            if kept.len() >= MAX_FILL_EXTRA_ATTRS || !Self::writable_name(n) || v.len() > MAX_FILL_EXTRA_VALUE {
                continue;
            }
            kept.push((n.clone(), v.clone()));
        }
        self.children.push(VmlElement { name: name.to_string(), attrs: kept });
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watermark {
    pub text: String,
    pub font: String,
    pub color: Rgb,
    pub diagonal: bool,
    pub semitransparent: bool,
    /// The shape's box (its `style` width and height, points), which the text is stretched to
    /// fill (`v:textpath fitshape`); `None`: the box Word's Design › Watermark gives
    /// ([`Watermark::frame`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 2]>,
}

impl Default for Watermark {
    fn default() -> Self {
        Watermark {
            text: "DRAFT".into(),
            font: styles::BODY_FONT.into(),
            color: Rgb(0xC0, 0xC0, 0xC0),
            diagonal: true,
            semitransparent: true,
            size: None,
        }
    }
}

impl Watermark {
    /// The box the text fills on a page `page_w` × `page_h` (points): its own size, else half the
    /// page diagonal across (half the page width when not diagonal), as high as the text's length
    /// makes it. Centred on the margins and, when diagonal, turned 45° counterclockwise (Word's
    /// `rotation:315`).
    pub fn frame(&self, page_w: f32, page_h: f32) -> [f32; 2] {
        if let Some([w, h]) = self.size.filter(|[w, h]| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0) {
            return [w.min(4000.0), h.min(4000.0)];
        }
        let (pw, ph) = (crate::geom::finite(page_w).clamp(72.0, 4000.0), crate::geom::finite(page_h).clamp(72.0, 4000.0));
        let across = if self.diagonal { (pw * pw + ph * ph).sqrt() } else { pw };
        let width = (across * 0.5).clamp(36.0, 2000.0);
        let chars = self.text.chars().take(200).count().max(1) as f32;
        [width, (width / (0.55 * chars)).clamp(12.0, 400.0)]
    }
}

/// Our default theme colours.
pub const THEME_COLORS: [Rgb; 12] = [
    Rgb(0x00, 0x00, 0x00),
    Rgb(0xFF, 0xFF, 0xFF),
    Rgb(0x0E, 0x28, 0x41),
    Rgb(0xE8, 0xE8, 0xE8),
    Rgb(0x15, 0x60, 0x82),
    Rgb(0xE9, 0x71, 0x32),
    Rgb(0x19, 0x6B, 0x24),
    Rgb(0x0F, 0x9E, 0xD5),
    Rgb(0xA0, 0x2B, 0x93),
    Rgb(0x4E, 0xA7, 0x2E),
    Rgb(0x46, 0x78, 0x86),
    Rgb(0x96, 0x60, 0x7D),
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            track_changes: false,
            track_moves: true,
            default_tab: 36.0,
            even_odd_headers: false,
            mirror_margins: false,
            gutter_at_top: false,
            auto_hyphenation: false,
            hyphenation_zone: DEFAULT_HYPHENATION_ZONE,
            hyphenate_caps: true,
            consecutive_hyphen_limit: 0,
            page_color: None,
            page_picture: None,
            page_gradient: None,
            page_pattern: None,
            page_fill_extra: PageFillExtra::default(),
            watermark: None,
            major_font: styles::HEADING_FONT.into(),
            minor_font: styles::BODY_FONT.into(),
            theme_ea_script: None,
            theme_colors: THEME_COLORS.to_vec(),
            theme_name: "Craft".into(),
            footnote_format: section::NumFormat::Decimal,
            endnote_format: section::NumFormat::LowerRoman,
            footnote_pr: section::NoteProps::default(),
            endnote_pr: section::NoteProps::default(),
            protection: None,
            protect_formatting: false,
            protect_hash: Vec::new(),
            compat_mode: Some(COMPAT_MODE_CURRENT),
            roman_fonts: Vec::new(),
            sum_paragraph_spacing: false,
            do_not_expand_shift_return: false,
            adjust_line_height_in_table: false,
            allow_space_of_same_style_in_table: false,
            grid_h: DEFAULT_GRID,
            grid_v: DEFAULT_GRID,
            math: None,
            bib_style: None,
            attached_template: None,
            link_styles: false,
            zoom: None,
            remove_personal_info: false,
            remove_date_time: false,
            hide_spelling_errors: false,
            hide_grammar_errors: false,
            odf: None,
        }
    }
}

impl Settings {
    /// The effective compatibility mode: the authored mode, or Word 2007 (`LEGACY_COMPAT_MODE` = 12)
    /// when omitted from the file.
    pub fn effective_compat_mode(&self) -> u32 {
        self.compat_mode.unwrap_or(LEGACY_COMPAT_MODE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_names_start_with_a_letter_or_underscore() {
        assert!(!PageFillExtra::writable_name("1bad"), "an XML name cannot start with a digit");
        assert!(!PageFillExtra::writable_name("o:1bad"), "nor can a prefixed one");
        assert!(!PageFillExtra::writable_name("-bad") && !PageFillExtra::writable_name("o:-bad"));
        assert!(PageFillExtra::writable_name("o:fill") && PageFillExtra::writable_name("_fill") && PageFillExtra::writable_name("v:ext"));
        assert!(!PageFillExtra::writable_name("x:fill"), "only the VML and Office namespaces are written");
        assert!(
            !PageFillExtra::writable_name("xmlns") && !PageFillExtra::writable_name("xmlns:v"),
            "a namespace declaration must not change the writer's namespace scope"
        );
        assert!(
            !PageFillExtra::writable_name("src")
                && !PageFillExtra::writable_name("o:href")
                && !PageFillExtra::writable_name("v:src")
                && !PageFillExtra::writable_name("o:althref"),
            "a direct resource reference is never written"
        );
        assert!(!PageFillExtra::writable_name("") && !PageFillExtra::writable_name("o:"));
        assert!(!PageFillExtra::writable_name(&format!("a{}", "b".repeat(MAX_FILL_EXTRA_NAME))), "a name longer than the limit");
    }
}
