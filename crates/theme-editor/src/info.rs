//! File › Theme Info: the answer of the suite's properties dialog over a theme's own facts. Name, author, description,
//! variants and contrast intent are edited (OK writes the changed ones as one undo step); id, version and base are read
//! only. A built-in theme shows every row read only.

use craft_theme::edit::{Edit, Meta};
use craft_theme::{ContrastIntent, ThemeDef, Variants};

/// What Theme Info answers: the values of its editable rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct InfoAnswer {
    /// The name; blank keeps the theme's.
    pub name: String,
    /// The author; blank removes it.
    pub author: String,
    /// The description; blank removes it.
    pub description: String,
    /// The variants; none keeps the theme's.
    pub variants: Option<Variants>,
    /// The contrast intent; none keeps the theme's.
    pub contrast_intent: Option<ContrastIntent>,
}

impl InfoAnswer {
    /// The answer holding these values.
    pub fn new(
        name: impl Into<String>,
        author: impl Into<String>,
        description: impl Into<String>,
        variants: Option<Variants>,
        contrast_intent: Option<ContrastIntent>,
    ) -> Self {
        InfoAnswer { name: name.into(), author: author.into(), description: description.into(), variants, contrast_intent }
    }
}

/// The edits that make `theme` hold the dialog's `answer`: one per value that changed. A blank name keeps the name; a
/// blank author or description removes it.
pub(crate) fn edits(theme: &ThemeDef, answer: &InfoAnswer) -> Vec<Edit> {
    let optional = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    let mut edits = Vec::new();
    let name = answer.name.trim();
    if !name.is_empty() && name != theme.name {
        edits.push(Edit::SetMeta(Meta::Name(name.to_owned())));
    }
    let author = optional(&answer.author);
    if author != theme.author {
        edits.push(Edit::SetMeta(Meta::Author(author)));
    }
    let description = optional(&answer.description);
    if description != theme.description {
        edits.push(Edit::SetMeta(Meta::Description(description)));
    }
    if let Some(variants) = answer.variants
        && variants != theme.variants
    {
        edits.push(Edit::SetMeta(Meta::Variants(variants)));
    }
    if let Some(intent) = answer.contrast_intent
        && intent != theme.contrast_intent
    {
        edits.push(Edit::SetMeta(Meta::ContrastIntent(intent)));
    }
    edits
}
