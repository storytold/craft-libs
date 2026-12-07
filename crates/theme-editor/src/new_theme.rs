//! File › New Theme: the suite's New Document dialog over themes. Every listed theme is a card (built-ins, then the
//! library), with its thumbnail; the details column holds the name and the base. Create makes a copy of the picked
//! theme under the new name, based on it ([`ThemeDocuments`](crate::ThemeDocuments) puts it into the library).

use crate::code::base_code;
use crate::listing::{ListedTheme, ThemeList, ThemeOrigin};
use crate::thumbnail::Specimens;
use craft_theme::{BasedOn, ThemeDef, ThemeId};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::patterns::form_dialogs::{
    CardCx, CardSource, DetailsCx, DocumentCard, DocumentSettings, DocumentTabs, HostedNewDocument, NewDocumentDialog, PresetCategory,
};
use egui::Ui;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What New Theme creates: the name typed and the id of the theme it copies.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NewTheme {
    /// The new theme's name; its id is the name's [`slug`](crate::slug).
    pub name: String,
    /// The id of the theme the new one copies and is based on.
    pub base: String,
}

impl NewTheme {
    /// A new theme named `name`, copying the theme `base`.
    pub fn new(name: impl Into<String>, base: &ThemeId) -> Self {
        NewTheme { name: name.into(), base: base.as_str().to_owned() }
    }

    /// The theme the new one is made of: `base`'s definition under the new id and name, version 1, based on `base`.
    /// `None` when the name gives no id.
    pub(crate) fn theme(&self, base: &ThemeDef) -> Option<ThemeDef> {
        let id = crate::slug(&self.name)?;
        let mut theme = base.clone();
        theme.based_on = Some(BasedOn { id: base.id.clone(), version: base.version });
        theme.id = id;
        theme.name = self.name.trim().to_owned();
        theme.version = 1;
        Some(theme)
    }
}

/// A card of the dialog: a listed theme.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeCard {
    id: String,
    name: String,
    /// The code of the theme's own base, the card's second line.
    base: Option<String>,
}

impl ThemeCard {
    fn of(listed: &ListedTheme) -> Self {
        let base = listed.theme.based_on.as_ref().map(|base| base_code(base.id.as_str()));
        ThemeCard { id: listed.id.as_str().to_owned(), name: listed.name.clone(), base }
    }
}

impl DocumentSettings for NewTheme {
    type Preset = ThemeCard;
    type Setup = ();
    type Memory = ();

    fn name(&self) -> &str {
        &self.name
    }

    fn set_name(&mut self, name: String) {
        self.name = name;
    }

    fn page(&self) -> (f64, f64) {
        (1.0, 1.0)
    }

    fn same_document(&self, other: &Self) -> bool {
        self.base == other.base
    }

    fn fits(&self) -> bool {
        crate::slug(&self.name).is_some() && !self.base.is_empty()
    }

    fn open(&mut self, _: &(), _untitled: &str) {}

    fn preset_card(card: &ThemeCard, _: &CardCx<'_, Self>) -> DocumentCard<Self> {
        let settings = NewTheme { name: String::new(), base: card.id.clone() };
        DocumentCard::new(card.name.clone(), card.base.clone().unwrap_or_default(), settings, CardSource::preset(None)).picture(card.id.clone())
    }

    fn shows_card(&self, card: &Self) -> bool {
        self.base == card.base
    }

    fn recent_cards(_: &CardCx<'_, Self>) -> Vec<DocumentCard<Self>> {
        Vec::new()
    }

    fn saved_card(name: &str, saved: &Self, _: &CardCx<'_, Self>) -> DocumentCard<Self> {
        DocumentCard::new(name.to_owned(), String::new(), saved.clone(), CardSource::Recent)
    }

    fn apply_card(&mut self, card: &DocumentCard<Self>, _: &(), _: &mut ()) {
        self.base.clone_from(&card.settings.base);
    }

    fn details(ui: &mut Ui, values: &mut Self, _: &mut DetailsCx<'_, Self>) {
        Field::new("Base").show(ui, |ui, _| {
            Text::new(base_code(&values.base)).show(ui);
        });
    }
}

/// The New Theme dialog on the host's dialog stack, opening on `base` (the theme shown) with an empty name. Its cards
/// are the themes of `list`, built-ins first, painted from `specimens`.
pub(crate) fn dialog(ctx: &egui::Context, list: &ThemeList, specimens: Specimens, base: &ThemeId) -> HostedNewDocument<NewTheme> {
    let card = |origin: fn(&ThemeOrigin) -> bool| list.iter().filter(|listed| origin(&listed.origin)).map(ThemeCard::of).collect::<Vec<_>>();
    let mut categories = vec![PresetCategory::new("builtin", "Built-in", card(|origin| matches!(origin, ThemeOrigin::Builtin)))];
    let library = card(|origin| matches!(origin, ThemeOrigin::Library(_)));
    if !library.is_empty() {
        categories.push(PresetCategory::new("library", "Library", library));
    }
    let specimens = Arc::new(specimens);
    HostedNewDocument::new(ctx, NewTheme::new(String::new(), base), move |values| {
        let specimens = Arc::clone(&specimens);
        NewDocumentDialog::over(Bind::bound(values)).title("New Theme").categories(categories.clone()).tabs(DocumentTabs::Presets).pictures(
            move |id, cx, rect| {
                if let Some(specimen) = specimens.get(id) {
                    specimen.paint(cx, rect);
                }
            },
        )
    })
}
