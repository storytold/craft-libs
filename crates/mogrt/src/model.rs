use std::sync::Arc;

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Options {
    pub locale: Option<String>,
    pub limits: Limits,
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub input_bytes: u64,
    pub expanded_bytes: u64,
    pub member_bytes: u64,
    pub definition_bytes: u64,
    /// Aggregate expanded bytes of font candidates across both ZIP layers.
    pub font_bytes: u64,
    pub font_entries: u32,
    pub entries: u32,
    /// Flat source order. Filter on both visibility and role for editable properties.
    pub items: u32,
    pub diagnostics: u32,
}
#[non_exhaustive]
#[derive(Clone, PartialEq)]
pub struct ReadReport {
    pub template: Template,
    pub issues: Vec<Issue>,
    /// Structural details for retained unknown-control issues. No labels or authored values.
    pub unknown_controls: Vec<crate::UnknownControl>,
    /// Number of issues that did not fit the configured diagnostic limit.
    pub omitted: u32,
    /// True for any uncertain or unsupported content, even past the issue cap.
    pub partial: bool,
}
#[non_exhaustive]
#[derive(Clone, PartialEq)]
pub struct Template {
    /// Original, untrusted bytes. May contain personal metadata.
    pub package: Arc<[u8]>,
    pub capsule_id: String,
    pub api_version: String,
    pub name: String,
    pub locale: Option<String>,
    pub kind: Kind,
    /// In seconds, independent of the preview timeline.
    pub duration: Option<Ratio>,
    pub frame: Option<Frame>,
    /// Flat source order. Filter on both visibility and role for editable properties.
    pub items: Vec<Item>,
    /// Declared names, including those satisfied by embedded faces.
    pub fonts: Vec<String>,
    /// Project-local candidates only. Match referenced PostScript names exactly.
    pub embedded_fonts: Vec<EmbeddedFont>,
    pub effects: Vec<String>,
    pub thumbnail_png: Option<Arc<[u8]>>,
    pub preview_mp4: Option<Arc<[u8]>>,
    pub project: Option<Project>,
}
/// Plain standalone OpenType data. The reader checks structural integrity and
/// embedding flags. It cannot establish ownership or permission to redistribute.
#[non_exhaustive]
#[derive(Clone, PartialEq)]
pub struct EmbeddedFont {
    pub bytes: Arc<[u8]>,
    pub postscript_name: String,
    pub family: String,
    pub fs_type: u16,
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    AfterEffects,
    Premiere,
    Unknown(String),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Ratio {
    pub numerator: u64,
    pub denominator: u64,
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixel_aspect: Option<Ratio>,
    pub ticks_per_frame: Option<u64>,
    pub fps: Option<Ratio>,
}
#[non_exhaustive]
#[derive(Clone, PartialEq)]
pub enum Project {
    Aep { bytes: Arc<[u8]>, composition_hint: Option<String> },
    Prproj { bytes: Arc<[u8]> },
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub source_index: u32,
    /// A resolved, unique, acyclic parent. Never inferred from a label.
    pub group_id: Option<String>,
    pub hidden: bool,
    pub client_type: i64,
    pub role: Role,
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Role {
    Group { member_ids: Vec<String> },
    Comment(String),
    NativeLayerName(String),
    Editable { default: Value, font: Option<TextStyle> },
    Unknown,
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Two numeric components. Requires host confirmation before binding.
    Pair([f64; 2]),
    Angle(f64),
    /// AE menu values are one-based.
    Dropdown {
        selected: u32,
        entries: Vec<String>,
    },
    MediaReplacement {
        cache_id: String,
        width: u32,
        height: u32,
    },
    Layer(u32),
    Text(String),
    Rgba([f64; 4]),
    Slider {
        value: f64,
        min: Option<f64>,
        max: Option<f64>,
    },
    Checkbox(bool),
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub face: Option<String>,
    pub size_px: Option<f64>,
    pub edit_face: bool,
    pub edit_size: bool,
    pub edit_faux: bool,
}
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub code: IssueCode,
    pub item_index: Option<u32>,
    pub field: Option<String>,
}
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum IssueCode {
    LegacyVersion,
    UnknownAuthor,
    UnknownVersion,
    UnknownField,
    UnknownMember,
    UnknownControl,
    MissingMetadata,
    InvalidOptionalValue,
    LocaleFallback,
    GroupConflict,
    OrderUnverified,
    FlagConflict,
    MissingPreview,
    MissingProject,
    AmbiguousProject,
    UnsupportedPayload,
    ExternalFont,
    UnsupportedFont,
    AmbiguousFont,
    EffectDependency,
}
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    #[error("invalid or unsupported archive")]
    InvalidArchive,
    #[error("unsafe archive member")]
    UnsafeMember,
    #[error("duplicate archive member")]
    DuplicateMember,
    #[error("archive entry failed decoding or integrity checks")]
    IntegrityFailure,
    #[error("package exceeds a reader limit")]
    LimitExceeded,
    #[error("missing template definition")]
    MissingDefinition,
    #[error("invalid template definition")]
    InvalidDefinition,
    #[error("ambiguous template or control identity")]
    AmbiguousIdentity,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input_bytes: 64 << 20,
            expanded_bytes: 128 << 20,
            member_bytes: 64 << 20,
            definition_bytes: 2 << 20,
            font_bytes: 16 << 20,
            font_entries: 8,
            entries: 512,
            items: 4096,
            diagnostics: 128,
        }
    }
}

impl Limits {
    /// Restrict these ceilings to a smaller caller budget.
    pub fn constrained_by(&self, other: &Self) -> Self {
        Self {
            input_bytes: self.input_bytes.min(other.input_bytes),
            expanded_bytes: self.expanded_bytes.min(other.expanded_bytes),
            member_bytes: self.member_bytes.min(other.member_bytes),
            definition_bytes: self.definition_bytes.min(other.definition_bytes),
            font_bytes: self.font_bytes.min(other.font_bytes),
            font_entries: self.font_entries.min(other.font_entries),
            entries: self.entries.min(other.entries),
            items: self.items.min(other.items),
            diagnostics: self.diagnostics.min(other.diagnostics),
        }
    }
}

impl Options {
    pub fn with_locale(mut self, locale: impl Into<String>) -> Self {
        self.locale = Some(locale.into());
        self
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits.constrained_by(&Limits::default());
        self
    }
}
