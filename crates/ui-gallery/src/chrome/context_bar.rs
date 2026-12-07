//! The Preview's context bar: the scene, the modes, the contrast, the density and the app scope it shows, Before and
//! After and Show Uses, and while outlines show, the legend of what they mark. Each control binds the value its View
//! or Theme command sets, so the bar and the menus always agree.

use crate::viewer::{DENSITIES, Preview, PreviewModes, PreviewState, ViewCommands};
use craft_behavior::IconId;
use craft_theme::{AppId, Contrast, Variants};
use craft_theme_editor::SuiteApp;
use craft_theme_editor::code::Mark;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::{IconButton, ToggleButton};
use craft_ui::choice::Segmented;
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::{AppIcon, AppIconSize, Divider, Shade, Text};
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use egui::Ui;

/// What the bar says while the pick tool is on.
pub const PICK_HINT: &str = "Click a part to inspect it \u{b7} Esc to stop";

/// What the context bar shows and edits.
#[non_exhaustive]
pub struct ContextBar<'a> {
    /// The scene, which View › Scene sets.
    pub scene: &'a mut Preview,
    /// The preview's look and comparisons.
    pub state: &'a mut PreviewState,
    /// The app scope, which Theme › Scope sets.
    pub app: &'a mut Option<AppId>,
    /// The apps the scope offers.
    pub apps: &'a [AppId],
    /// The suite's apps: their names and icons.
    pub suite: &'a [SuiteApp],
    /// How many roles the chosen app's section sets itself.
    pub app_roles: Option<usize>,
    /// The document's variants: a mode it lacks is off.
    pub variants: Variants,
    /// The compared theme's code, while the preview compares with another theme.
    pub compared: Option<String>,
    /// What the outlines mark, while Show Uses outlines something.
    pub legend: Option<Legend>,
    /// Whether the pick tool is on: the bar says what a click does and how to stop.
    pub pick: bool,
}

/// What Show Uses outlines: the selection's code with its colour, the Used by row when one is chosen, and the number
/// of places.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Legend {
    /// The role's or the seed's code.
    pub code: String,
    /// The role's colour in the shown mode; none for a seed.
    pub color: Option<craft_theme::Rgba>,
    /// The Used by row whose places alone are outlined, `Tab › underline · selected`.
    pub group: Option<String>,
    /// The outlined places.
    pub places: usize,
}

impl Legend {
    /// The legend of `places` places of `code`.
    pub fn new(code: impl Into<String>, color: Option<craft_theme::Rgba>, places: usize) -> Self {
        Legend { code: code.into(), color, group: None, places }
    }

    /// The chip: the swatch, the code (and the Used by row), the count, and × to clear the outlines, which sets
    /// `cleared`.
    fn show(&self, ui: &mut Ui, cleared: &mut bool) {
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            if let Some(color) = self.color {
                Swatch::new(format!("Colour of {}", self.code), craft_theme::Srgba::from(color)).show(ui);
            }
            let tooltip = "Outlined in the preview";
            Text::new(self.code.clone()).tooltip(tooltip).show(ui);
            if let Some(group) = &self.group {
                Text::new(group.clone()).shade(Shade::Muted).tooltip("Only this Used by row's places").show(ui);
            }
            Text::new(self.places.to_string()).shade(Shade::Muted).tooltip("Places outlined").show(ui);
            if clicked(&IconButton::new(IconId::new("close")).label("Clear outlines").tooltip("Clear outlines").show(ui)) {
                *cleared = true;
            }
        });
    }
}

impl<'a> ContextBar<'a> {
    /// The bar over `scene` and `state`, with the app scope `app` among `apps`.
    pub fn new(scene: &'a mut Preview, state: &'a mut PreviewState, app: &'a mut Option<AppId>, apps: &'a [AppId]) -> Self {
        ContextBar { scene, state, app, apps, suite: &[], app_roles: None, variants: Variants::Both, compared: None, legend: None, pick: false }
    }

    /// Shows the bar; whether the legend's × asked to clear the outlines.
    pub fn show(self, ui: &mut Ui) -> bool {
        let ContextBar { scene, state, app, apps, suite, app_roles, variants, compared, legend, pick } = self;
        let scenes = ViewCommands::SCENES.map(|(command, preview)| Entry::new(preview, super::menus::label_of(command)));
        let both = variants == Variants::Both;
        let modes = [
            Entry::new(PreviewModes::Light, "Light").icon(IconId::new(Mark::Light.icon_name())).enabled(both || variants == Variants::LightOnly),
            Entry::new(PreviewModes::Dark, "Dark").icon(IconId::new(Mark::Dark.icon_name())).enabled(both || variants == Variants::DarkOnly),
            Entry::new(PreviewModes::Both, "Light and dark side by side").icon(IconId::new("split_vertical")).enabled(both),
        ];
        let contrasts = [
            Entry::new(Contrast::Standard, "Standard contrast").icon(IconId::new("circle")),
            Entry::new(Contrast::High, "High contrast").icon(IconId::new(Mark::HighContrast.icon_name())),
        ];
        let densities = DENSITIES.entries();
        let mut cleared = false;
        let listed = |id: &AppId| suite.iter().find(|app| &app.id == id);
        let name_of = |id: &AppId| listed(id).map_or_else(|| id.as_str().to_owned(), |app| app.name.clone());
        let scopes: Vec<Entry<Option<AppId>>> = std::iter::once(Entry::new(None, "All apps (the theme)"))
            .chain(apps.iter().map(|id| Entry::new(Some(id.clone()), name_of(id))))
            .collect();
        let chosen = app.clone().map(|id| (name_of(&id), listed(&id).and_then(|app| app.shipped.clone()), id));
        Bar::new("Preview", BarKind::Tool)
            .wrap()
            .trailing(|ui, _| {
                if pick {
                    Text::new(PICK_HINT).show(ui);
                }
                if let Some(code) = &compared {
                    Text::new(code.clone()).show(ui);
                }
                if let Some(legend) = &legend {
                    legend.show(ui, &mut cleared);
                }
            })
            .show(ui, |ui, _| {
                Select::new("Scene", Bind::bound(&mut *scene), &scenes).sizing(Sizing::Content).show(ui);
                Segmented::new("Mode", Bind::bound(&mut state.modes), &modes).show(ui);
                Segmented::new("Contrast", Bind::bound(&mut state.contrast), &contrasts).show(ui);
                Select::new("Density", Bind::bound(&mut state.density), &densities).sizing(Sizing::Content).show(ui);
                if let Some((name, shipped, id)) = &chosen {
                    let _ = AppIcon::of(name.clone(), id.as_str(), shipped.clone()).extent(AppIconSize::Icon).show(ui);
                }
                Select::new("App", Bind::bound(&mut *app), &scopes).sizing(Sizing::Content).show(ui);
                if let (Some((name, ..)), Some(roles)) = (&chosen, app_roles) {
                    Text::new(format!("{name} \u{b7} {roles} own roles"))
                        .tooltip("The roles the app sets itself; the rest come from the theme")
                        .show(ui);
                }
                Divider::vertical().show(ui);
                ToggleButton::command(ViewCommands::PickTool).icon(IconId::new("eyedropper")).icon_only().show(ui);
                ToggleButton::command(ViewCommands::BeforeAfter).icon(IconId::new("contrast")).icon_only().show(ui);
                ToggleButton::command(ViewCommands::ShowUses).icon(IconId::new("eye")).icon_only().show(ui);
                ToggleButton::command(ViewCommands::HighlightChanges).icon(IconId::new(Mark::Changed.icon_name())).icon_only().show(ui);
                ToggleButton::command(ViewCommands::PreviewInEditor).icon(IconId::new("palette")).icon_only().show(ui);
            });
        cleared
    }
}
