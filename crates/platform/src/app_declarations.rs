//! Pure reading of the document types an app declares in its `Info.plist`.
//!
//! This reads data the app ships. It never registers, writes, or asks LaunchServices, and it
//! cannot tell an extension from a UTI: an entry that names only `CFBundleTypeExtensions` has no
//! UTI here, so the caller must resolve it with the OS before it treats it as a handler.
//!
//! Ambiguity is reported per extension, not resolved: two entries claiming `dxf` under different
//! UTIs are one ambiguous extension, and no caller may silently pick one.

use std::collections::BTreeMap;

use craft_plist::{Limits, Value, parse_binary_with_options, parse_xml_with_token_limit};

/// One entry of `CFBundleDocumentTypes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentType {
    /// UTIs the app declares for this type (`LSItemContentTypes`). Empty when it names only extensions.
    pub utis: Vec<String>,
    /// `CFBundleTypeExtensions`, lowercased without the leading dot.
    pub extensions: Vec<String>,
    /// `CFBundleTypeMIMETypes`.
    pub mime_types: Vec<String>,
    /// `CFBundleTypeRole`: `Editor`, `Viewer`, `Shell`, `Producer`, `Exporter`, `QuarantineViewer`.
    pub role: Option<String>,
    /// `LSHandlerRank`: `None`, `Owner`, `Alternate`, `All`.
    pub handler_rank: Option<String>,
    /// `CFBundleTypeName`.
    pub display_name: Option<String>,
    /// True when the app only exports this type (`Exporter`, or no handler role), so it cannot open one.
    pub export_only: bool,
}

/// Why the app's own declarations do not settle which handler the OS should prefer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Why a set of entries cannot settle one extension.
pub enum AmbiguityReason {
    /// The same extension is claimed under different UTIs.
    DistinctUtis,
    /// One entry names a UTI, another only extensions.
    MixedEvidence,
    /// Several extension-only entries claim the same extension.
    DuplicateExtensionOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// One extension whose handlers the app declares more than once.
pub struct Ambiguity {
    /// Lowercase extension without the dot.
    pub extension: String,
    /// Indices into [`AppDeclarations::document_types`] that claim it.
    pub entries: Vec<usize>,
    /// Why the choice is left to the OS.
    pub reason: AmbiguityReason,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
/// The document types an app declares, plus what is ambiguous or worth flagging.
pub struct AppDeclarations {
    /// `CFBundleIdentifier`, when the file has one.
    pub bundle_id: Option<String>,
    /// Every declared document type, including export-only and ambiguous ones.
    pub document_types: Vec<DocumentType>,
    /// Extensions the app's own declarations leave ambiguous.
    pub ambiguities: Vec<Ambiguity>,
    /// Non-fatal readings problems: skipped entries, missing roles, unknown shapes.
    pub warnings: Vec<String>,
}

impl AppDeclarations {
    /// Entries that can open a document: an editor/viewer role and not export-only.
    pub fn handlers(&self) -> impl Iterator<Item = &DocumentType> {
        self.document_types.iter().filter(|t| !t.export_only && matches!(t.role.as_deref(), Some("Editor" | "Viewer" | "QuarantineViewer")))
    }

    /// Entries claiming an extension, in declaration order.
    pub fn for_extension(&self, extension: &str) -> Vec<&DocumentType> {
        let ext = normalize_extension(extension);
        self.document_types.iter().filter(move |t| t.extensions.iter().any(|e| e == &ext)).collect()
    }

    /// True when this app's declarations leave the extension ambiguous.
    pub fn is_ambiguous_for(&self, extension: &str) -> bool {
        let ext = normalize_extension(extension);
        self.ambiguities.iter().any(|a| a.extension == ext)
    }

    /// The handlers for an extension, empty when none are declared or the extension is ambiguous.
    pub fn unambiguous_handlers_for(&self, extension: &str) -> Vec<&DocumentType> {
        let ext = normalize_extension(extension);
        if self.is_ambiguous_for(&ext) {
            return Vec::new();
        }
        self.handlers().filter(|t| t.extensions.iter().any(|e| e == &ext)).collect()
    }
}

/// Why a file could not be read as declarations.
#[derive(Debug, PartialEq, Eq)]
pub enum DeclarationError {
    /// The bytes are a plist but not a usable app declaration.
    Malformed(String),
    /// The bytes are not an XML or binary property list.
    Unsupported(String),
}

impl std::fmt::Display for DeclarationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(reason) => write!(f, "malformed Info.plist: {reason}"),
            Self::Unsupported(reason) => write!(f, "not an XML or binary property list: {reason}"),
        }
    }
}

impl std::error::Error for DeclarationError {}

const MAX_TOKENS: usize = 100_000;

/// Parses an XML or binary `Info.plist` into its document types.
pub fn parse_info_plist(data: &[u8]) -> Result<AppDeclarations, DeclarationError> {
    let value = if data.starts_with(b"bplist") {
        parse_binary_with_options(data, Limits::default(), Default::default())
    } else if looks_like_xml(data) {
        parse_xml_with_token_limit(data, Limits::default(), Default::default(), MAX_TOKENS)
    } else {
        return Err(DeclarationError::Unsupported("expected an XML or binary plist".into()));
    }
    .map_err(|e| DeclarationError::Malformed(e.to_string()))?;

    let Value::Dict(entries) = &value else {
        return Err(DeclarationError::Malformed("root is not a dictionary".into()));
    };
    let bundle_id = string_at(entries, "CFBundleIdentifier");
    let mut warnings = Vec::new();
    let document_types = document_types(lookup(entries, "CFBundleDocumentTypes"), &mut warnings);
    let mut app = AppDeclarations { bundle_id, document_types, warnings, ambiguities: Vec::new() };
    app.ambiguities = find_ambiguities(&app.document_types);
    Ok(app)
}

fn looks_like_xml(data: &[u8]) -> bool {
    data.starts_with(b"\xff\xfe")
        || data.starts_with(b"\xfe\xff")
        || data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data).trim_ascii_start().starts_with(b"<")
}

fn document_types(value: Option<&Value>, warnings: &mut Vec<String>) -> Vec<DocumentType> {
    let Some(Value::Array(entries)) = value else {
        if value.is_some() {
            warnings.push("CFBundleDocumentTypes is not an array".into());
        }
        return Vec::new();
    };
    let mut types = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let Value::Dict(entries) = entry else {
            warnings.push(format!("CFBundleDocumentTypes[{index}] is not a dictionary"));
            continue;
        };
        let mut warnings_for_entry = Vec::new();
        let ty = parse_entry(entries, &mut warnings_for_entry);
        warnings.extend(warnings_for_entry);
        types.push(ty);
    }
    types
}

fn parse_entry(entries: &[(String, Value)], warnings: &mut Vec<String>) -> DocumentType {
    let utis = string_array(lookup(entries, "LSItemContentTypes")).unwrap_or_default();
    let extensions: Vec<String> =
        string_array(lookup(entries, "CFBundleTypeExtensions")).unwrap_or_default().into_iter().map(|e| normalize_extension(&e)).collect();
    let mime_types = string_array(lookup(entries, "CFBundleTypeMIMETypes")).unwrap_or_default();
    let role = string_at(entries, "CFBundleTypeRole");
    let handler_rank = string_at(entries, "LSHandlerRank");
    let display_name = string_at(entries, "CFBundleTypeName");

    if utis.is_empty() && extensions.is_empty() {
        warnings.push("document type declares neither a UTI nor an extension".into());
    }
    if role.is_none() {
        warnings.push("document type has no CFBundleTypeRole".into());
    }
    let export_only = matches!(role.as_deref(), None | Some("Exporter" | "None"));

    DocumentType { utis, extensions, mime_types, role, handler_rank, display_name, export_only }
}

fn lookup<'a>(entries: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn string_at(entries: &[(String, Value)], key: &str) -> Option<String> {
    entries.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.as_str().map(str::to_owned))
}

fn string_array(value: Option<&Value>) -> Option<Vec<String>> {
    match value? {
        Value::Array(items) => Some(items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()),
        _ => None,
    }
}

/// Lowercases and strips one leading dot; an empty or dot-only extension is kept empty.
fn normalize_extension(extension: &str) -> String {
    extension.trim().trim_start_matches('.').to_ascii_lowercase()
}

fn find_ambiguities(types: &[DocumentType]) -> Vec<Ambiguity> {
    let mut by_extension = BTreeMap::<&str, Vec<usize>>::new();
    for (index, ty) in types.iter().enumerate() {
        for extension in &ty.extensions {
            let entries = by_extension.entry(extension).or_default();
            if entries.last() != Some(&index) {
                entries.push(index);
            }
        }
    }

    let normalized_utis: Vec<_> = types
        .iter()
        .map(|ty| {
            let mut utis: Vec<_> = ty.utis.iter().map(String::as_str).collect();
            utis.sort_unstable();
            utis.dedup();
            utis
        })
        .collect();
    by_extension
        .into_iter()
        .filter_map(|(extension, entries)| {
            if entries.len() < 2 {
                return None;
            }
            let mut evidence: Vec<_> = entries.iter().map(|&i| normalized_utis[i].as_slice()).collect();
            evidence.sort_unstable();
            evidence.dedup();
            let reason = match evidence.as_slice() {
                [[]] => AmbiguityReason::DuplicateExtensionOnly,
                [_] => return None,
                [[], _] => AmbiguityReason::MixedEvidence,
                _ => AmbiguityReason::DistinctUtis,
            };
            Some(Ambiguity { extension: extension.to_owned(), entries, reason })
        })
        .collect()
}
