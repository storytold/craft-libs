//! The Preview's context bar: the scene, the modes, the contrast, the density and the app scope it shows, Before and
//! After and Highlight Uses, and the count of highlighted places. Each control binds the value its View or Theme
//! command sets, so the bar and the menus always agree.

use crate::viewer::{DENSITIES, Preview, PreviewModes, PreviewState, ViewCommands};
use craft_behavior::IconId;
use craft_theme::{AppId, Contrast, Variants};
use craft_theme_editor::code::{Coded, Mark};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::ToggleButton;
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Text};
use craft_ui::pickers::Select;
use egui::Ui;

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
    /// The document's variants: a mode it lacks is off.
    pub variants: Variants,
    /// The compared theme's code, while the preview compares with another theme.
    pub compared: Option<String>,
    /// How many places are outlined, while Highlight Uses is on.
    pub places: Option<usize>,
}

impl<'a> ContextBar<'a> {
    /// The bar over `scene` and `state`, with the app scope `app` among `apps`.
    pub fn new(scene: &'a mut Preview, state: &'a mut PreviewState, app: &'a mut Option<AppId>, apps: &'a [AppId]) -> Self {
        ContextBar { scene, state, app, apps, variants: Variants::Both, compared: None, places: None }
    }

    /// Shows the bar.
    pub fn show(self, ui: &mut Ui) {
        let ContextBar { scene, state, app, apps, variants, compared, places } = self;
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
        let scopes: Vec<Entry<Option<AppId>>> =
            std::iter::once(Entry::new(None, "All apps")).chain(apps.iter().map(|id| Entry::new(Some(id.clone()), id.as_str().to_owned()))).collect();
        Bar::new("Preview", BarKind::Tool)
            .wrap()
            .trailing(move |ui, _| {
                if let Some(code) = &compared {
                    Text::new(code.clone()).show(ui);
                }
                if let Some(places) = places {
                    Coded::new([Mark::Seen], places.to_string()).show(ui);
                }
            })
            .show(ui, |ui, _| {
                Select::new("Scene", Bind::bound(&mut *scene), &scenes).sizing(Sizing::Content).show(ui);
                Segmented::new("Mode", Bind::bound(&mut state.modes), &modes).show(ui);
                Segmented::new("Contrast", Bind::bound(&mut state.contrast), &contrasts).show(ui);
                Select::new("Density", Bind::bound(&mut state.density), &densities).sizing(Sizing::Content).show(ui);
                Select::new("Scope", Bind::bound(&mut *app), &scopes).sizing(Sizing::Content).show(ui);
                Divider::vertical().show(ui);
                ToggleButton::command(ViewCommands::PickTool).icon(IconId::new("target")).icon_only().show(ui);
                ToggleButton::command(ViewCommands::BeforeAfter).icon(IconId::new("contrast")).icon_only().show(ui);
                ToggleButton::command(ViewCommands::HighlightUses).icon(IconId::new("eye")).icon_only().show(ui);
                ToggleButton::command(ViewCommands::HighlightChanges).icon(IconId::new(Mark::Changed.icon_name())).icon_only().show(ui);
            });
    }
}
