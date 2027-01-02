//! `ColorPickerDialog` (F04.03): Photoshop's Color Picker as one value an app opens on its `DialogHost` and one result
//! it reads back.
//!
//! ```ignore
//! dialogs.open(ColorPickerDialog::foreground(foreground));
//! dialogs.run(ui);
//! if let Some(DialogResult::Ok(ColorPickerResult { picked, .. })) = dialogs.take::<ColorPickerDialog>() {
//!     foreground = picked.color;
//! }
//! ```

use craft_behavior::{CursorIcon, Mixed, Selection, SelectionChange, keyed};
use craft_cms::convert::CmykConverter;
use craft_host::Host;
use craft_host::target::Caps;
use craft_settings::Remembered;
use craft_theme::variant::Tone;
use craft_theme::{ChannelPrecision, ColorModel, DefaultOn, ModelValues, RgbModel, Srgba, builtin_models};
use craft_ui::choice::{SwatchArrangement, SwatchSpacing, SwatchTable};
use craft_ui::contract::{
    Bind, CanvasGesture, CollectionEvent, Entry, FooterSlot, Gap, LeastWidth, Sampler as _, SaveKey, Show as _, ShowCollection as _,
    ShowContainer as _,
};
use craft_ui::dialog::{
    Alert, BlockingOverlay, ButtonPlace, Dialog, DialogId, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id, serde_fields,
    set_serde_field, whole_number,
};
use craft_ui::display::Text;
use craft_ui::layout::{CellAlign, GridFit};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::patterns::form_dialogs::{HostRequests, ResetFooter};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::overlay::{Backdrop, CloseReason};
use craft_ui::runtime::requests::{ColorRequest, EyedropperRequest, HostAnswer};
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::tabs::{DialogTabLook, Tab, TabStrip};
use craft_ui::text::TextWords;
use egui::{Context, Id, Ui};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::Arc;

use super::picker::TWO_COLUMNS;
use super::{
    ColorPicker, ColorPickerLayout, ColorPickerWords, ColorWarning, CompareSwatch, Gamut, HeldInput, PaletteCell, PickedColor, ScreenPickGesture,
    SwatchPalette,
};
use crate::system_panel::{self, Answer, Shown};
use crate::{AreaMode, CmykModel, not_web_safe, web_safe};

type StandardColors = (Vec<(Label, Srgba)>, Vec<(Label, Srgba)>);

craft_ui::words! {
    /// The Color Picker dialog's own words, English by default. The picker body's words are `ColorPickerWords`; OK and
    /// Cancel are the common words.
    #[non_exhaustive]
    pub struct ColorPickerDialogWords {
        /// The title when a component's request gives none.
        title: "colorPickerDialog.title" = "Color Picker";
        foreground_title: "colorPickerDialog.foregroundTitle" = "Color Picker (Foreground Color)";
        background_title: "colorPickerDialog.backgroundTitle" = "Color Picker (Background Color)";
        add_to_swatches: "colorPickerDialog.addToSwatches" = "Add to Swatches";
        out_of_gamut: "colorPickerDialog.outOfGamut" = "Out of gamut for printing: click for the nearest printable color";
        not_web_color: "colorPickerDialog.notWebColor" = "Not a web color: click for the nearest web color";
        color_swatches: "colorPickerDialog.colorSwatches" = "Color Swatches";
        color_models: "colorPickerDialog.colorModels" = "Color Models";
        library: "colorPickerDialog.library" = "Swatch library";
        standard_tab: "colorPickerDialog.standardTab" = "Standard";
        custom_tab: "colorPickerDialog.customTab" = "Custom";
        standard_colors: "colorPickerDialog.standardColors" = "Standard colors";
        greys: "colorPickerDialog.greys" = "Shades of gray";
        colors_heading: "colorPickerDialog.colorsHeading" = "Colors:";
    }
}

/// What the picker keeps across opens and runs (`Remembered` under the scope `colorPicker.memory`): the component the
/// field shows and Only Web Colors, as Photoshop. Stored when the dialog closes with OK.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[non_exhaustive]
pub struct ColorPickerMemory {
    /// The component the area and strip edit.
    pub mode: AreaMode,
    /// Only Web Colors: snap to the 216 web-safe colours.
    pub web_colors: bool,
    /// The Color Swatches view is shown in place of the Color Models.
    pub swatches: bool,
    /// The index of the swatch library the Color Swatches view shows.
    pub library: usize,
    /// The tab a tabbed dialog showed last.
    pub tab: ColorPickerTab,
    /// The id of the model the Custom tab's model switch showed last; `None` while no switch shows.
    pub model: Option<String>,
}

/// A named library of colours the Color Swatches view of a [`ColorPickerDialog`] shows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PickerLibrary {
    /// The library's name in the library `Select`.
    pub name: Label,
    /// The library's swatches, each a name and a colour.
    pub swatches: Vec<(Label, Srgba)>,
}

impl PickerLibrary {
    /// A library named `name` of `swatches`.
    pub fn new(name: impl Into<Label>, swatches: Vec<(Label, Srgba)>) -> Self {
        PickerLibrary { name: name.into(), swatches }
    }
}

/// What the Color Swatches view of a [`ColorPickerDialog`] shows: the libraries to choose from, and the notice for an
/// empty library.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PickerSwatches {
    /// The libraries, in the order of the library `Select`.
    pub libraries: Vec<PickerLibrary>,
    /// The notice shown for an empty library.
    pub empty: Label,
}

impl PickerSwatches {
    /// Swatch libraries `libraries`, with `empty` as the notice for an empty one.
    pub fn new(libraries: Vec<PickerLibrary>, empty: impl Into<Label>) -> Self {
        PickerSwatches { libraries, empty: empty.into() }
    }
}

/// The Color Swatches view: the library `Select` over the chosen library's spaced palette, whose cell equal to the colour
/// in `held` is marked and whose pick replaces `held`; the notice for a library without swatches. `library` is the
/// remembered index, which may lie past the end; it is written only when the user chooses another. The library and its
/// palette keep one width, a dialog paragraph's line (`LeastWidth::Palette`), so the palette wraps its swatches into
/// rows of that width whatever the library holds. The dialog's buttons stand in the cell after it, as they head the Full
/// picker's second column. `selected`, the swatch the colour was picked from, is the marked cell when its library is
/// shown. `drawn` gives the color a cell draws in place of its own. Returns the swatch clicked this pass, also one with
/// the colour already held, whose colour `held` then takes.
fn show_swatches(
    ui: &mut Ui,
    view: &PickerSwatches,
    library: &mut usize,
    held: &mut Mixed<PickedColor>,
    selected: Option<PickedSwatch>,
    library_label: &Label,
    drawn: Option<&DrawnSwatch>,
) -> Option<PickedSwatch> {
    let mut chosen = (*library).min(view.libraries.len().saturating_sub(1));
    let mut clicked = None;
    Grid::new(TWO_COLUMNS).fit(GridFit::Fixed).cells(CellAlign::Top).gap(Gap::Section).show(ui, |ui, _| {
        Stack::new().width(LeastWidth::Palette).show(ui, |ui, _| {
            if !view.libraries.is_empty() {
                let entries: Vec<Entry<usize>> = view.libraries.iter().enumerate().map(|(i, lib)| Entry::new(i, lib.name.clone())).collect();
                let shown = Select::new(library_label.clone(), Bind::given(chosen), &entries).show(ui);
                if let Some(next) = shown.value().copied() {
                    chosen = next;
                    *library = next;
                }
            }
            match view.libraries.get(chosen).filter(|lib| !lib.swatches.is_empty()) {
                Some(lib) => {
                    // A colour that is not set marks no cell of a library without it; black stands for "none yet".
                    let color = held.same().map_or(Srgba::BLACK, |picked| picked.color);
                    let marked = selected.filter(|s| s.library == chosen).map(|s| s.index);
                    let mut palette = SwatchPalette::new(lib.name.clone(), Bind::given(color), &lib.swatches)
                        .spacing(SwatchSpacing::Spaced)
                        .selected_swatch(marked);
                    if let Some(drawn) = drawn {
                        palette = palette.drawn(move |cell| match cell {
                            PaletteCell::Swatch(index) => drawn(PickedSwatch { library: chosen, index }),
                            PaletteCell::Recent(_) => None,
                        });
                    }
                    let shown = palette.show(ui);
                    if let Some(picked) = shown.edit.as_ref().and_then(|edit| edit.value()).copied() {
                        *held = Mixed::Same(PickedColor::rgb(picked));
                    }
                    // The clicked swatch's own colour, also when the palette files no edit for it (the colour held, or
                    // one that rounds to it).
                    if let Some((index, (_, color))) = shown.picked_swatch.and_then(|index| Some((index, lib.swatches.get(index)?))) {
                        *held = Mixed::Same(PickedColor::rgb(*color));
                        clicked = Some(PickedSwatch { library: chosen, index });
                    }
                }
                None => {
                    Notice::new(Tone::Neutral, view.empty.clone()).layout(NoticeLayout::Centred).show(ui);
                }
            }
        });
        let _ = FooterSlot::new().show(ui);
    });
    clicked
}

/// A swatch of a [`ColorPickerDialog`]'s Color Swatches view, by its place in the [`PickerSwatches`] the app gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PickedSwatch {
    /// The index of its library in [`PickerSwatches::libraries`].
    pub library: usize,
    /// The index of the swatch in that library's [`PickerLibrary::swatches`].
    pub index: usize,
}

impl PickedSwatch {
    /// The swatch at `index` of library `library`.
    pub fn new(library: usize, index: usize) -> Self {
        PickedSwatch { library, index }
    }
}

/// The color a swatch of the Color Swatches view draws in place of its own ([`ColorPickerDialog::swatches_drawn`]).
type DrawnSwatch = Box<dyn Fn(PickedSwatch) -> Option<Srgba> + Send + Sync>;

/// The model values a swatch of the Color Swatches view stands for ([`ColorPickerDialog::swatch_values`]).
type SwatchValues = Box<dyn Fn(PickedSwatch) -> Option<ModelValues> + Send + Sync>;

/// The remembered scope of [`ColorPickerMemory`].
const MEMORY_SCOPE: &str = "colorPicker.memory";

/// What a [`ColorPickerDialog`] answers with OK: the key it was opened with (which colour it was for) and the colour.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ColorPickerResult {
    /// The dialog's key: `"foreground"`, `"background"`, or the app's own.
    pub key: String,
    /// The colour, with the model values the user typed while they still give it (CMYK inks, Lab values outside sRGB),
    /// or the ones [`ColorPickerDialog::swatch_values`] gives for the swatch picked.
    pub picked: PickedColor,
    /// The swatch of the Color Swatches view the colour was picked from, when the last change to the colour was a click
    /// on that swatch; `None` when the colour was set any other way, or changed after the click.
    pub swatch: Option<PickedSwatch>,
}

/// How a [`ColorPickerDialog`] lays out its body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColorPickerDialogLayout {
    /// Photoshop's Color Picker: the Full picker.
    #[default]
    Full,
    /// Word's Colors dialog: a Standard tab with the honeycomb and a Custom tab with the compact picker.
    Tabbed,
}

/// The tab a tabbed [`ColorPickerDialog`] shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum ColorPickerTab {
    /// The Standard honeycomb and the greys.
    #[default]
    Standard,
    /// The compact picker.
    Custom,
}

/// The dialog's title: given by the app, or one of the two the library words.
#[derive(Clone, Debug, PartialEq)]
enum Title {
    Default,
    Foreground,
    Background,
    Given(Label),
}

/// Photoshop's Color Picker dialog on the `DialogHost`: the Full `ColorPicker` with the compare block, the
/// out-of-gamut and web-colour warnings, Only Web Colors and the eyedroppers, and OK, Cancel and Add to Swatches as the
/// dialog's buttons, which stand in the picker's actions cell over its second field group (`ButtonPlace::Body`). The
/// dialog takes the picker's size: one arrangement in every room.
///
/// - **Opening:** the hex field has the focus with its text selected, so typing replaces it. The field shows the
///   component and view it showed last time and Only Web Colors is as it was left ([`ColorPickerMemory`]); with Only Web Colors
///   on, the opening colour is snapped to the nearest web colour and the compare swatch's "current" half shows the
///   snapped colour, so OK without an edit changes nothing (storytold/photocraft#4995).
/// - **Warnings:** the out-of-gamut chip shows when the colour leaves the [`gamut`](Self::gamut) (the CMYK gamut of the
///   [`cmyk`](Self::cmyk) converter when none is given); with Only Web Colors off, the web-colour chip shows for a colour
///   that is not one. A click on a chip takes its nearest colour.
/// - **Eyedroppers:** while the dialog is the top dialog it files an `EyedropperRequest` through
///   [`requests`](Self::requests); the host runs its canvas dropper, which samples under the dialog (the dialog
///   registers [`canvas`](Self::canvas) with the sampler) and answers with `HostRequests::answer_eyedropper`. The
///   picker's screen-pick press is kept for the host ([`take_screen_pick`](Self::take_screen_pick)), which drives
///   its `ScreenPick` and answers with [`set_color`](Self::set_color).
/// - **Buttons:** Enter is OK and Esc is Cancel (not while a popup is open or a gesture runs). Alt turns Cancel into
///   Reset: the colour from when the dialog opened, and the dialog stays open. Add to Swatches keeps the dialog open;
///   the app takes the colour with [`take_add_to_swatches`](Self::take_add_to_swatches). An Enter or OK that commits a
///   field's input held to its range does not confirm: the dialog stays open on the closest value and holds the
///   alert for [`take_range_alert`](Self::take_range_alert); the next Enter or OK confirms.
/// - **Preview:** [`current`](Self::current) follows every edit, so an app that previews reads it each pass through
///   `DialogHost::get_by_id` and shows it live; Cancel is the app's cue to put the old colour back.
#[derive(craft_ui::contract::Pattern)]
pub struct ColorPickerDialog {
    id: DialogId,
    /// Which of several pickers of the same key this is ([`instance`](Self::instance)).
    instance: Option<DialogId>,
    key: String,
    title: Title,
    title_args: Vec<(String, String)>,
    /// The colour the dialog opened with; `None` for a request whose items have different colours.
    opening: Option<PickedColor>,
    /// The colour as it stands; `None` until the first pick when the dialog opened without one.
    current: Option<PickedColor>,
    /// The last colour the caller set or the user picked from a swatch. While the dialog holds it, the fields show its
    /// model values as given.
    given: Option<PickedColor>,
    /// The colour was set by the caller ([`set_color`](Self::set_color), [`pick_swatch`](Self::pick_swatch)); the
    /// Only Web Colors snap at the start then leaves it as it is.
    color_set: bool,
    compare: bool,
    /// [`no_current`](Self::no_current).
    no_current: bool,
    remember: bool,
    placement: Option<SaveKey>,
    add_to_swatches: bool,
    cmyk: Option<CmykConverter>,
    working_rgb: Option<Box<dyn ColorModel + Send + Sync>>,
    gamut: Option<Gamut<'static>>,
    swatches: Option<PickerSwatches>,
    /// [`swatches_drawn`](Self::swatches_drawn).
    swatches_drawn: Option<DrawnSwatch>,
    /// [`swatch_values`](Self::swatch_values).
    swatch_values: Option<SwatchValues>,
    /// The swatch the current colour was picked from, while no other change has followed the click.
    picked_swatch: Option<PickedSwatch>,
    restored_swatch: bool,
    eyedropper: bool,
    canvas_samples: bool,
    canvas: Option<Id>,
    screen_busy: bool,
    memory: ColorPickerMemory,
    pending_swatch: Option<PickedColor>,
    pending_screen: Option<ScreenPickGesture>,
    /// Input the picker held to its range in the last pass, with the title and scope that word its alert.
    pending_alert: Option<(Label, HeldInput, Env)>,
    focus_lab_lightness: bool,
    lab_values_as_shown: bool,
    requests: HostRequests,
    sampling: bool,
    sample: Option<Srgba>,
    host: Option<Arc<Host>>,
    started: bool,
    /// The system Colors panel while it stands in for the dialog ([`use_system_color_panel`](super::use_system_color_panel)).
    system: Option<Shown>,
    /// The system panel couldn't show (another dialog has it, or off the main thread): this dialog stays in the window.
    in_window: bool,
    open: bool,
    layout: ColorPickerDialogLayout,
    /// The Standard tab's honeycomb cells and grey row.
    standard: Option<StandardColors>,
    /// The tab the app asked to open on; it wins over the remembered one, once.
    tab: Option<ColorPickerTab>,
    /// The request asked to open on the Color Swatches view ([`ColorRequest::on_swatches`]); it wins over the
    /// remembered view, once.
    on_swatches: bool,
    /// Whether the hex fields also take `0x` digits, `rgb(r, g, b)` and three channel values.
    hex_notations: bool,
    /// [`external`](Self::external).
    external: bool,
}

/// What the tabbed body shows besides the memory and the colour it edits.
struct TabbedBody<'a> {
    title: &'a Label,
    working_rgb: Option<&'a dyn ColorModel>,
    words: &'a ColorPickerDialogWords,
    standard: Option<&'a StandardColors>,
    compare: Option<Mixed<PickedColor>>,
    hex_notations: bool,
    /// The compare block's current half shows no colour and restores nothing.
    no_current: bool,
    /// The colors whose model values the app gave with them.
    given: [Option<PickedColor>; 2],
}

/// The built-in models `on` takes, the host's working RGB in place of the built-in RGB.
fn models_with(working_rgb: Option<&dyn ColorModel>, on: impl Fn(DefaultOn) -> bool) -> Vec<&dyn ColorModel> {
    let models = builtin_models().into_iter().filter(|model| on(model.default_on()));
    models.map(|model| working_rgb.filter(|_| model.id() == RgbModel.id()).unwrap_or(model)).collect()
}

/// The selection of the entry whose colour is exactly `current`.
fn chosen(entries: &[(Label, Srgba)], current: Option<Srgba>) -> Selection<usize> {
    current.and_then(|color| entries.iter().position(|(_, entry)| *entry == color)).map_or_else(Selection::default, Selection::single)
}

impl TabbedBody<'_> {
    /// The tab strip over the page of `memory.tab`: the honeycomb and the greys, or the compact picker with the compare
    /// swatch. A pick on either page sets `held`.
    fn show(&self, ui: &mut Ui, memory: &mut ColorPickerMemory, held: &mut Mixed<PickedColor>) {
        let words = self.words;
        Stack::new().show(ui, |ui, _| {
            let tabs = [(ColorPickerTab::Standard, words.standard_tab.clone()), (ColorPickerTab::Custom, words.custom_tab.clone())];
            let source = keyed(&tabs[..], |tab: &(ColorPickerTab, Label)| tab.0).with_text(|tab| Cow::Borrowed(tab.1.as_str()));
            let out =
                TabStrip::new(self.title.clone()).kind(Env::of(ui).get::<DialogTabLook>().kind()).shown(memory.tab).natural_height(true).show_items(
                    ui,
                    &source,
                    &mut |key, _| Tab::new(tabs.iter().find(|tab| tab.0 == *key).map_or_else(Label::default, |tab| tab.1.clone())),
                );
            for event in out.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                    && let Some(picked) = keys.last()
                {
                    memory.tab = *picked;
                }
            }
            match memory.tab {
                ColorPickerTab::Standard => self.standard_page(ui, held),
                ColorPickerTab::Custom => self.custom_page(ui, memory, held),
            }
        });
    }

    /// The honeycomb over the row of greys; the selection follows the colour by exact match.
    fn standard_page(&self, ui: &mut Ui, held: &mut Mixed<PickedColor>) {
        let (cells, greys) = self.standard.map_or((&[][..], &[][..]), |(cells, greys)| (cells.as_slice(), greys.as_slice()));
        let current = held.same().map(|picked| picked.color);
        let mut pick = None;
        let mut restore = None;
        // The compare block stands beside the honeycomb, as it does beside the Custom page's area.
        Row::new().show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                Text::new(self.words.colors_heading.clone()).show(ui);
                let honeycomb = SwatchTable::new(self.words.standard_colors.clone(), cells)
                    .arrangement(SwatchArrangement::Honeycomb)
                    .tips(true)
                    .selection(Bind::given(chosen(cells, current)))
                    .show_all(ui);
                if let Some(at) = honeycomb.selected {
                    pick = cells.get(at).map(|(_, color)| *color);
                }
                let row = SwatchTable::new(self.words.greys.clone(), greys)
                    .per_row(greys.len().max(1))
                    .tips(true)
                    .selection(Bind::given(chosen(greys, current)))
                    .show_all(ui);
                if let Some(at) = row.selected {
                    pick = greys.get(at).map(|(_, color)| *color);
                }
            });
            if let Some(compare) = self.compare {
                let new = held.same().map_or(Mixed::Mixed, |picked| Mixed::Same(picked.color));
                let current = match compare {
                    Mixed::Same(current) => Mixed::Same(current.color),
                    Mixed::Mixed => Mixed::Mixed,
                };
                let label = Env::of(ui).words::<ColorPickerWords>().new_color.clone();
                if CompareSwatch::new(label, new, current).no_current(self.no_current).show(ui).restore
                    && let Mixed::Same(current) = compare
                {
                    restore = Some(current);
                }
            }
        });
        if let Some(color) = pick {
            *held = Mixed::Same(PickedColor::rgb(color));
        }
        if let Some(current) = restore {
            *held = Mixed::Same(current);
        }
    }

    /// The compact picker over the colour, the compare swatch beside its area; the model switch is the memory's.
    fn custom_page(&self, ui: &mut Ui, memory: &mut ColorPickerMemory, held: &mut Mixed<PickedColor>) {
        let models = models_with(self.working_rgb, |on| on.compact);
        let mut model: Option<&'static str> = memory.model.as_deref().and_then(|id| models.iter().map(|known| known.id()).find(|known| *known == id));
        let mut picker = ColorPicker::new(self.title.clone(), Bind::bound_mixed(held))
            .layout(ColorPickerLayout::Compact)
            .models(models)
            .shown_model(Bind::bound(&mut model))
            .given(self.given)
            .hex_notations(self.hex_notations);
        if let Some(compare) = self.compare {
            picker = picker.compare(compare).compare_none(self.no_current);
        }
        Text::new(self.words.colors_heading.clone()).show(ui);
        let _ = picker.show(ui);
        memory.model = model.map(str::to_owned);
    }
}

impl ColorPickerDialog {
    /// A picker for what a component's `ColorRequest` asked: its key, its title (the default title when it has none)
    /// and its colour. The app opens it on its `DialogHost` and answers the component with the result's `key` and
    /// `picked.color`.
    pub fn from_request(request: ColorRequest) -> ColorPickerDialog {
        let ColorRequest { key, title, color, on_swatches, .. } = request;
        let title = title.map_or(Title::Default, Title::Given);
        ColorPickerDialog { on_swatches, ..ColorPickerDialog::with_title(key, title, color) }
    }

    /// A picker for the colour `key` names, titled `title`, opening on `color`.
    pub fn new(key: impl Into<String>, title: impl Into<Label>, color: Srgba) -> ColorPickerDialog {
        ColorPickerDialog::with_title(key.into(), Title::Given(title.into()), Some(color))
    }

    /// The foreground colour's picker: key `"foreground"`, "Color Picker (Foreground Color)".
    pub fn foreground(color: Srgba) -> ColorPickerDialog {
        ColorPickerDialog::with_title("foreground".into(), Title::Foreground, Some(color))
    }

    /// The background colour's picker: key `"background"`, "Color Picker (Background Color)".
    pub fn background(color: Srgba) -> ColorPickerDialog {
        ColorPickerDialog::with_title("background".into(), Title::Background, Some(color))
    }

    fn with_title(key: String, title: Title, color: Option<Srgba>) -> ColorPickerDialog {
        let opening = color.map(PickedColor::rgb);
        ColorPickerDialog {
            id: dialog_id(("color-picker", key.as_str())),
            instance: None,
            key,
            title,
            title_args: Vec::new(),
            opening,
            current: opening,
            given: None,
            color_set: false,
            compare: true,
            no_current: false,
            remember: true,
            placement: None,
            add_to_swatches: true,
            cmyk: None,
            working_rgb: None,
            gamut: None,
            swatches: None,
            swatches_drawn: None,
            swatch_values: None,
            picked_swatch: None,
            restored_swatch: false,
            eyedropper: true,
            canvas_samples: true,
            external: false,
            canvas: None,
            screen_busy: false,
            memory: ColorPickerMemory::default(),
            pending_swatch: None,
            pending_screen: None,
            pending_alert: None,
            focus_lab_lightness: false,
            lab_values_as_shown: false,
            requests: HostRequests::new(),
            sampling: false,
            sample: None,
            host: None,
            started: false,
            system: None,
            in_window: false,
            open: true,
            layout: ColorPickerDialogLayout::default(),
            standard: None,
            tab: None,
            on_swatches: false,
            hex_notations: false,
        }
    }

    /// In the Full layout, a body button after Cancel switches between Color Models and Color Swatches: a library `Select` over a spaced
    /// `SwatchPalette` with the current colour's cell marked, a pick being an edit. Without it there is no button. A swatch
    /// picked from the view it replaces is no longer named.
    #[must_use]
    pub fn swatch_view(mut self, swatches: PickerSwatches) -> ColorPickerDialog {
        self.swatches = Some(swatches);
        self.picked_swatch = None;
        self
    }

    /// The color each swatch of the [`swatch_view`](Self::swatch_view) draws in place of its own, for a host that
    /// previews how a color comes out (its nearest printable one). It is asked for the shown library's swatches while
    /// the view shows; `None` draws the swatch's own color. Display only: a pick, the marked cell, the names and the
    /// accessible values keep the colors of the view.
    #[must_use]
    pub fn swatches_drawn(mut self, drawn: impl Fn(PickedSwatch) -> Option<Srgba> + Send + Sync + 'static) -> ColorPickerDialog {
        self.swatches_drawn = Some(Box::new(drawn));
        self
    }

    /// The model values for a picked swatch, such as its CMYK inks. The fields show these even if the dialog would
    /// convert the color differently. If any channel is non-finite, the fields convert the color. An edit keeps the
    /// other channels. With [`lab_values_as_shown`](Self::lab_values_as_shown), it rounds the other Lab channels to
    /// their displayed precision.
    /// Float (`ChannelPrecision::Float32`) working RGB fields use the color itself and ignore mismatched RGB values.
    /// OK returns the kept values. A [`working_rgb`](Self::working_rgb) model that changes the color drops the values,
    /// as does an edit that snaps the color to a web color with Only Web Colors on. The callback returns `None` to
    /// pick the color alone. Set it before [`pick_swatch`](Self::pick_swatch).
    #[must_use]
    pub fn swatch_values(mut self, values: impl Fn(PickedSwatch) -> Option<ModelValues> + Send + Sync + 'static) -> ColorPickerDialog {
        self.swatch_values = Some(Box::new(values));
        self
    }

    /// The gamut the out-of-gamut chip tests with `Gamut::nearest`; without it the `cmyk` converter gives
    /// `Gamut::cmyk`.
    #[must_use]
    pub fn gamut(mut self, gamut: Gamut<'static>) -> ColorPickerDialog {
        self.gamut = Some(gamut);
        self
    }

    /// Sets the dialog's layout: Full (Photoshop) or Tabbed (Word's Colors dialog).
    /// A layout other than Full clears the picked swatch and keeps the current color.
    #[must_use]
    pub fn layout(mut self, l: ColorPickerDialogLayout) -> ColorPickerDialog {
        self.layout = l;
        if l != ColorPickerDialogLayout::Full {
            self.picked_swatch = None;
        }
        self
    }

    /// Sets the Standard tab's honeycomb `cells` and `greys`, each a name and a colour.
    #[must_use]
    pub fn standard(mut self, cells: Vec<(Label, Srgba)>, greys: Vec<(Label, Srgba)>) -> ColorPickerDialog {
        self.standard = Some((cells, greys));
        self
    }

    /// Sets the tab a tabbed dialog shows.
    #[must_use]
    pub fn tab(mut self, t: ColorPickerTab) -> ColorPickerDialog {
        self.tab = Some(t);
        self
    }

    /// Fills `{name}` in a given title with `value`, after the title is translated: the title follows a language
    /// switch while the dialog is open. The value is shown as given, never translated.
    #[must_use]
    pub fn arg(mut self, name: impl Into<String>, value: impl Into<String>) -> ColorPickerDialog {
        self.title_args.push((name.into(), value.into()));
        self
    }

    /// The fields show the original model values, such as a CMYK fill's inks.
    /// This holds even if the dialog's converter maps those values to a different sRGB color (storytold/photocraft#4196).
    /// Float (`ChannelPrecision::Float32`) working RGB fields use the color itself and ignore mismatched RGB values.
    #[must_use]
    pub fn kept(mut self, values: ModelValues) -> ColorPickerDialog {
        let keep_current = self.picked_swatch.is_none() || self.restored_swatch;
        if let Some(held) = &mut self.opening {
            held.model = Some(values);
        }
        if keep_current && let Some(held) = &mut self.current {
            held.model = Some(values);
            self.given = self.current;
        }
        self
    }

    /// Whether the compare block's current half shows the colour the dialog opened with; on by default. Off, it shows the
    /// colour at the picker's first show.
    #[must_use]
    pub fn compare(mut self, on: bool) -> ColorPickerDialog {
        self.compare = on;
        self
    }

    /// The target has no colour to return to (unset or Automatic): the compare block's current half shows the "no
    /// colour" diagonal and is not a restore button, while the dialog still opens on the colour it was given and
    /// Reset returns to it.
    #[must_use]
    pub fn no_current(mut self) -> ColorPickerDialog {
        self.no_current = true;
        self
    }

    /// Whether the compare block has no current colour ([`no_current`](Self::no_current)).
    pub fn has_no_current(&self) -> bool {
        self.no_current
    }

    /// Whether the field's component and Only Web Colors are recalled on open and stored on OK
    /// ([`ColorPickerMemory`]); on by default. A picker opened by a feature that wants its own start turns it off.
    #[must_use]
    pub fn web_colors_remembered(mut self, on: bool) -> ColorPickerDialog {
        self.remember = on;
        self
    }

    /// Remembers where this dialog was dragged, including on Cancel. Pickers can
    /// share a placement by using the same key. This does not change how the
    /// picker sizes itself or which colour settings it remembers.
    #[must_use]
    pub fn remember_placement(mut self, key: SaveKey) -> Self {
        self.placement = Some(key);
        self
    }

    /// The Add to Swatches button; on by default.
    #[must_use]
    pub fn add_to_swatches(mut self, on: bool) -> ColorPickerDialog {
        self.add_to_swatches = on;
        self
    }

    /// The document's CMYK converter: the C, M, Y, K fields convert through it, and it is the out-of-gamut chip's gamut
    /// when [`gamut`](Self::gamut) gives none. Without it the dialog uses the built-in coated converter, as PhotoCraft
    /// does for a document without a CMYK profile.
    #[must_use]
    pub fn cmyk(mut self, converter: &CmykConverter) -> ColorPickerDialog {
        self.cmyk = Some(converter.clone());
        self
    }

    /// The host's working-RGB colour model, whose channels replace the built-in RGB fields in both layouts: a wide
    /// working space shows its own numbers, and [`kept`](Self::kept) values in it stay as given.
    #[must_use]
    pub fn working_rgb(mut self, model: impl ColorModel + Send + Sync + 'static) -> ColorPickerDialog {
        let current = self.current;
        if model.channel_precision() == ChannelPrecision::Float32 {
            for held in [&mut self.opening, &mut self.current] {
                *held = held.filter(|picked| [picked.color.r, picked.color.g, picked.color.b, picked.color.a].iter().all(|v| v.is_finite())).map(
                    |mut picked| {
                        let color = picked.color;
                        let constrained = model.to_srgb(&model.from_srgb(color).values).with_alpha(color.a);
                        if color != constrained {
                            picked.model = None;
                        }
                        picked.color = constrained;
                        picked
                    },
                );
            }
        }
        if self.current != current {
            self.picked_swatch = None;
            self.restored_swatch = false;
        }
        self.working_rgb = Some(Box::new(model));
        self
    }

    /// Whether the hex fields also take a colour written as `0x` digits, `rgb(r, g, b)` or three channel values, as
    /// WordCraft's custom colour field did; off by default.
    #[must_use]
    pub fn hex_notations(mut self, on: bool) -> ColorPickerDialog {
        self.hex_notations = on;
        self
    }

    /// The screen eyedropper button; on by default, and shown only where the platform can capture the screen.
    #[must_use]
    pub fn eyedropper(mut self, on: bool) -> ColorPickerDialog {
        self.eyedropper = on;
        self
    }

    /// Whether the canvas samples into the dialog while it is the top dialog; on by default.
    #[must_use]
    pub fn canvas_samples(mut self, on: bool) -> ColorPickerDialog {
        self.canvas_samples = on;
        self
    }

    /// Another dialog stands in for this one, such as the operating system's colour dialog: the picker draws only a
    /// modal layer with no look that takes the window's input, and answers when the app calls [`set_color`](Self::set_color)
    /// and confirms it on the host (`DialogHost::confirm_by_id`), or cancels it. Escape does not close it; the stand-in
    /// owns the keys. Off by default; [`set_external`](Self::set_external) turns it off when the stand-in cannot open.
    #[must_use]
    pub fn external(mut self, on: bool) -> ColorPickerDialog {
        self.external = on;
        self
    }

    /// Turns [`external`](Self::external) on or off while the dialog is open: off shows the picker itself from the
    /// next pass.
    pub fn set_external(&mut self, on: bool) {
        self.external = on;
    }

    /// Whether another dialog stands in for this one ([`external`](Self::external)).
    pub fn is_external(&self) -> bool {
        self.external
    }

    /// The canvas whose presses pass through the dialog's modal layer while the dropper is armed
    /// (`Sampler::pass_canvas_gesture`), and whose view stays usable (`keep_view_open`).
    #[must_use]
    pub fn canvas(mut self, canvas: Id) -> ColorPickerDialog {
        self.canvas = Some(canvas);
        self
    }

    /// Opens the full picker with the Lab lightness field focused and selected instead of the hex field.
    #[must_use]
    pub fn focus_lab_lightness(mut self) -> Self {
        self.focus_lab_lightness = true;
        self
    }

    /// In the Full layout, a typed Lab channel keeps the other Lab channels as their fields show them, for a host whose
    /// document is Lab ([`ColorPicker::lab_values_as_shown`]). The Compact layout does not use it.
    #[must_use]
    pub fn lab_values_as_shown(mut self) -> Self {
        self.lab_values_as_shown = true;
        self
    }

    /// The dialog for one target among several of the same key: its id is `dialog_id(("color-picker", key,
    /// instance))`, and [`StackDialog::instance`] returns it, so the host replaces a picker only for the same target.
    #[must_use]
    pub fn instance(mut self, instance: impl std::hash::Hash + std::fmt::Debug) -> Self {
        self.id = dialog_id(("color-picker", self.key.as_str(), instance));
        self.instance = Some(self.id);
        self
    }

    /// Whether a screen pick is running; the picker's screen-pick button is disabled meanwhile. The host sets it each
    /// pass from its `ScreenPick`.
    pub fn screen_busy(&mut self, busy: bool) {
        self.screen_busy = busy;
    }

    /// The key the dialog was opened with.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The colour as it stands this pass.
    pub fn current(&self) -> Option<PickedColor> {
        self.current
    }

    /// The colour the dialog opened with: as given, until the first pass; then, with Only Web Colors on, snapped to the
    /// nearest web colour, which is what the compare swatch's "current" half shows and what Reset returns to.
    pub fn opening(&self) -> Option<PickedColor> {
        self.opening
    }

    /// Sets the colour as an edit would, for automation, scripts and the host's screen pick: the fields show `picked`'s
    /// model values when it has them, and the colour is what OK answers. The compare swatch keeps the opening colour.
    pub fn set_color(&mut self, picked: PickedColor) {
        let Some(picked) = self.constrain_color(picked) else {
            return;
        };
        self.current = Some(picked);
        self.given = self.current;
        if let Some(system) = &self.system
            && system.set(picked.color).is_err()
        {
            // Keep the edit in the window if the panel would still show the previous colour.
            self.system = None;
            self.in_window = true;
        }
        self.restored_swatch = false;
        self.color_set = true;
        self.picked_swatch = None;
    }

    fn constrain_color(&self, mut picked: PickedColor) -> Option<PickedColor> {
        if let Some(model) = self.exact_rgb() {
            let color = picked.color;
            if ![color.r, color.g, color.b, color.a].iter().all(|v| v.is_finite()) {
                return None;
            }
            let constrained = model.to_srgb(&model.from_srgb(color).values).with_alpha(color.a);
            if constrained != color {
                picked.model = None;
            }
            picked.color = constrained;
        }
        Some(picked)
    }

    /// The swatch of the Color Swatches view the colour was picked from, while no other change has followed the click
    /// (what OK answers as [`ColorPickerResult::swatch`]).
    pub fn picked_swatch(&self) -> Option<PickedSwatch> {
        self.picked_swatch
    }

    /// Restores a swatch selection while preserving the current and opening colors.
    /// Returns `None` when the layout is not Full or the swatches view has no such swatch.
    pub fn restore_swatch(&mut self, swatch: PickedSwatch) -> Option<()> {
        if self.layout != ColorPickerDialogLayout::Full {
            return None;
        }
        self.swatches.as_ref()?.libraries.get(swatch.library)?.swatches.get(swatch.index)?;
        self.restored_swatch |= self.picked_swatch.is_none() && self.current == self.opening;
        self.color_set = true;
        self.memory.library = swatch.library;
        self.picked_swatch = Some(swatch);
        Some(())
    }

    /// Picks `swatch` as a click in the Color Swatches view would.
    /// Sets the color with its [`swatch_values`](Self::swatch_values) and shows its library.
    /// Returns `None` outside the Full layout or when the swatch is missing.
    /// With a float working RGB model, it also returns `None` if any color channel is non-finite.
    pub fn pick_swatch(&mut self, swatch: PickedSwatch) -> Option<()> {
        if self.layout != ColorPickerDialogLayout::Full {
            return None;
        }
        self.current = Some(self.constrain_color(self.swatch_color(swatch)?)?);
        self.given = self.current;
        self.restored_swatch = false;
        self.color_set = true;
        self.memory.library = swatch.library;
        self.picked_swatch = Some(swatch);
        Some(())
    }

    /// What a pick of `swatch` gives: its color with its model values, or without them when one is not a finite number:
    /// the fields convert the color then. `None` when the view has no such swatch.
    fn swatch_color(&self, swatch: PickedSwatch) -> Option<PickedColor> {
        let (_, color) = self.swatches.as_ref()?.libraries.get(swatch.library)?.swatches.get(swatch.index)?;
        let model = self.swatch_values.as_ref().and_then(|values| values(swatch));
        Some(PickedColor { color: *color, model: model.filter(|model| model.values.iter().all(|value| value.is_finite())) })
    }

    fn exact_rgb(&self) -> Option<&dyn ColorModel> {
        self.working_rgb.as_deref().filter(|model| model.channel_precision() == ChannelPrecision::Float32).map(|model| model as &dyn ColorModel)
    }

    /// The colour Add to Swatches was pressed for, once; `None` otherwise.
    pub fn take_add_to_swatches(&mut self) -> Option<PickedColor> {
        self.pending_swatch.take()
    }

    /// The picker's screen-pick press, once: the host starts or feeds its `ScreenPick` with it.
    pub fn take_screen_pick(&mut self) -> Option<ScreenPickGesture> {
        self.pending_screen.take()
    }

    /// The alert for input the picker held to its range and replaced with the closest value, once, titled like the
    /// dialog: "A number between 000000 and ffffff is required. Closest value inserted." for the hex field, "An integer
    /// between 0 and 255 is required. Closest value inserted." for a channel field (its range, without the unit), or "A
    /// number between ..." for one that takes decimals. The host opens it over the picker.
    pub fn take_range_alert(&mut self) -> Option<Alert<'static>> {
        let (title, message) = self.range_alert_words()?;
        self.pending_alert = None;
        Some(Alert::new(title, message))
    }

    /// The title and message of the range alert the dialog holds.
    fn range_alert_words(&self) -> Option<(Label, Label)> {
        let (title, held, env) = self.pending_alert.as_ref()?;
        let words = env.words::<TextWords>();
        let message = match held {
            HeldInput::Hex => Label::from(words.range_number.fill(&[("low", "000000"), ("high", "ffffff")])),
            HeldInput::Number(alert) => {
                let units = env.units();
                let low = units.number(*alert.range.start(), alert.decimals.clone());
                let high = units.number(*alert.range.end(), alert.decimals.clone());
                let sentence = if alert.whole { &words.range_integer } else { &words.range_number };
                Label::from(sentence.fill(&[("low", low.as_str()), ("high", high.as_str())]))
            }
        };
        Some((title.clone(), message))
    }

    /// The held alert's title and message as text, taken once, for the tests.
    #[cfg(test)]
    pub(crate) fn take_alert_text(&mut self) -> Option<(String, String)> {
        let (title, message) = self.range_alert_words()?;
        self.pending_alert = None;
        Some((title.as_str().to_owned(), message.as_str().to_owned()))
    }

    /// What the dialog asks of the host (the canvas eyedropper) and the host's answers.
    pub fn requests(&mut self) -> &mut HostRequests {
        &mut self.requests
    }

    /// What OK does: stores the remembered field component and Only Web Colors, and answers with the colour.
    fn accept(&mut self, _: &Context) -> Option<ColorPickerResult> {
        let picked = self.current?;
        self.requests.cancel();
        if self.remember
            && let Some(host) = &self.host
        {
            Remembered::<ColorPickerMemory>::new(MEMORY_SCOPE).store(host, &self.memory);
        }
        Some(ColorPickerResult { key: self.key.clone(), picked, swatch: self.picked_swatch })
    }

    /// Runs the dialog's start for automation that reaches it before its first pass.
    fn start_headless(&mut self, ctx: &Context) {
        if !self.started {
            let host = Env::of_root(ctx).view().host().cloned();
            self.start(host.as_ref());
        }
    }

    /// Sets one JSON field after the dialog's start: `swatch`, `color` or a memory field.
    fn set_field(&mut self, field: &str, value: serde_json::Value) -> Result<(), String> {
        if field == "swatch" {
            if value.is_null() {
                self.picked_swatch = None;
                return Ok(());
            }
            let index = |i: usize| value.get(i).and_then(whole_number::<usize>);
            let swatch = match (value.as_array().map(Vec::len), index(0), index(1)) {
                (Some(2), Some(library), Some(index)) => PickedSwatch { library, index },
                _ => return Err(FieldRefusal::Rejects(&value).message(field)),
            };
            return self.pick_swatch(swatch).ok_or_else(|| FieldRefusal::Rejects(&value).message(field));
        }
        if field != "color" {
            return set_serde_field(&mut self.memory, field, value);
        }
        let exact = self.exact_rgb().is_some();
        let parsed = value.as_str().and_then(Srgba::from_hex).or_else(|| {
            let values = value.as_array().filter(|v| exact && v.len() == 3)?;
            let channel = |i: usize| values[i].as_f64().map(|v| v as f32).filter(|v| v.is_finite());
            Some(Srgba::rgb(channel(0)?, channel(1)?, channel(2)?))
        });
        let mut color = parsed.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
        if exact {
            color.a = self.current.map_or(1.0, |current| current.color.a);
        }
        self.set_color(PickedColor { color, model: None });
        Ok(())
    }

    /// The first pass: recalls the remembered field component and Only Web Colors, and with Only Web Colors on snaps
    /// the opening colour, which the compare swatch's current half follows (storytold/photocraft#4995).
    fn start(&mut self, host: Option<&Arc<Host>>) {
        self.started = true;
        self.host = host.cloned();
        if self.remember
            && let Some(host) = &self.host
            && let Some(memory) = Remembered::<ColorPickerMemory>::new(MEMORY_SCOPE).recall(host)
        {
            self.memory = memory;
        }
        if let Some(tab) = self.tab.take() {
            self.memory.tab = tab;
        }
        self.memory.swatches |= self.on_swatches;
        if self.memory.web_colors
            && self.layout == ColorPickerDialogLayout::Full
            && let Some(opening) = self.opening
        {
            let [r, g, b] = web_safe([opening.color.r, opening.color.g, opening.color.b]);
            self.opening = Some(PickedColor { color: Srgba { r, g, b, a: opening.color.a }, model: None });
            if !self.color_set {
                self.current = self.opening;
            }
        }
        if let Some(swatch) = self.picked_swatch {
            self.memory.library = swatch.library;
        }
    }

    /// A pass with the system Colors panel standing in for the dialog: it opens on the first pass, blocks the window
    /// behind it, as the modal dialog does, and answers as OK or Cancel would. `None` when the panel can't show (off the
    /// main thread, as in headless tests, or no single colour to show), so the dialog shows in the window. Below a
    /// child dialog (`top` false) the panel's answer waits: taking it would close the child with this dialog.
    fn show_system(&mut self, ui: &mut Ui, top: bool) -> Option<Option<DialogResult<ColorPickerResult>>> {
        if self.in_window {
            return None;
        }
        if self.system.is_none() {
            // Mixed colours: the panel always shows one, so OK there would answer it unpicked; the in-window dialog
            // keeps OK off until a colour is picked.
            let Some(picked) = self.current.or(self.opening) else {
                self.in_window = true;
                return None;
            };
            let common = Env::of(ui).words::<CommonWords>();
            self.system = Shown::open(picked.color, common.ok.as_str(), common.cancel.as_str());
            self.in_window = self.system.is_none();
        }
        // A panel that failed to open leaves the in-window dialog, with nothing drawn over it.
        let system = self.system.as_ref()?;
        let answer = if top {
            // The window stays blocked while the panel is up, as under any stand-in (`external`).
            let env = Env::of(ui);
            let title = self.title_label(&env, &env.words::<ColorPickerDialogWords>());
            BlockingOverlay::new(title).cursor(CursorIcon::Default).show(ui, |_, _| {});
            system.poll()
        } else {
            None
        };
        let Some(answer) = answer else {
            // The panel is another window: its clicks don't wake this one.
            craft_ui::runtime::frame::request_repaint_after(ui.ctx(), 0.1);
            return Some(None);
        };
        self.system = None;
        Some(match answer {
            Answer::Ok(color) => {
                self.take_panel_color(color);
                self.accept(ui.ctx()).map(DialogResult::Ok)
            }
            Answer::Cancel => {
                self.requests.cancel();
                Some(DialogResult::Cancel)
            }
        })
    }

    /// Takes the system panel's colour as the current one. The panel shows no alpha, so the colour keeps the dialog's;
    /// a colour the panel left as it was keeps its model values.
    fn take_panel_color(&mut self, color: Srgba) {
        let held = self.current.or(self.opening);
        let color = Srgba { a: held.map_or(1.0, |picked| picked.color.a), ..color };
        if held.is_none_or(|picked| picked.color != color) {
            self.set_color(PickedColor::rgb(color));
        }
    }

    /// Files or withdraws the canvas eyedropper request as the dialog gains or loses the top.
    fn follow_top(&mut self, top: bool) {
        let sampling = self.canvas_samples && top && self.layout == ColorPickerDialogLayout::Full;
        if sampling && !self.sampling {
            self.requests.request_eyedropper(EyedropperRequest::new(self.key.clone()));
        } else if !sampling && self.sampling {
            self.requests.cancel_eyedropper();
        }
        self.sampling = sampling;
    }
}

impl ColorPickerDialog {
    /// The title the dialog shows, in the view's language with its arguments filled in.
    fn title_label(&self, env: &Env, words: &ColorPickerDialogWords) -> Label {
        match &self.title {
            Title::Default => words.title.clone(),
            Title::Foreground => words.foreground_title.clone(),
            Title::Background => words.background_title.clone(),
            Title::Given(label) => {
                let resolved = env.view().resolve(label);
                if self.title_args.is_empty() {
                    resolved
                } else {
                    let args: Vec<(&str, &str)> = self.title_args.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
                    Label::from(craft_i18n::fmt(resolved.as_str(), &args))
                }
            }
        }
    }
}

impl StackDialog for ColorPickerDialog {
    type Result = ColorPickerResult;

    fn id(&self) -> DialogId {
        self.id
    }

    fn key(&self) -> Option<&str> {
        Some(&self.key)
    }

    /// Answers OK as the OK button would, without drawing: the dialog's start (recalled memory, the Only Web Colors
    /// snap) has run, the memory is stored, and the colour is the current one.
    fn confirm(&mut self, ctx: &Context) -> Option<ColorPickerResult> {
        self.start_headless(ctx);
        // With the system panel up, OK there would answer the colour it shows (the dialog keeps its alpha).
        if let Some(color) = self.system.as_ref().and_then(Shown::color) {
            self.take_panel_color(color);
        }
        self.accept(ctx)
    }

    fn instance(&self) -> Option<DialogId> {
        self.instance
    }

    /// `color` (`#rrggbb` or an RGB array with an exact-float working model, null when empty),
    /// `swatch` (`[library, index]` of the swatch the colour was picked from, or null), and the memory's own
    /// `mode`, `webColors`, `swatches`, `library`, `tab` and `model`.
    fn json_fields(&self) -> Option<serde_json::Value> {
        let mut fields = serde_fields(&self.memory)?;
        let color = self.current.map_or(serde_json::Value::Null, |picked| {
            if self.exact_rgb().is_some() { serde_json::json!(picked.color.to_rgb_array()) } else { picked.color.to_hex().into() }
        });
        let swatch = self.picked_swatch.map_or(serde_json::Value::Null, |s| serde_json::json!([s.library, s.index]));
        let object = fields.as_object_mut()?;
        object.insert("color".to_owned(), color);
        object.insert("swatch".to_owned(), swatch);
        Some(fields)
    }

    fn set_json_field(&mut self, ctx: &Context, field: &str, value: serde_json::Value) -> Result<(), String> {
        self.set_json_fields(ctx, &[(field.to_owned(), value)])
    }

    /// Sets the fields in order; when one is refused, the fields and startup state are restored to their earlier values.
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, serde_json::Value)]) -> Result<(), String> {
        if fields.is_empty() {
            return Ok(());
        }
        let before = (
            self.started,
            self.host.clone(),
            self.opening,
            self.current,
            self.given,
            self.color_set,
            self.picked_swatch,
            self.restored_swatch,
            self.memory.clone(),
            self.tab,
            self.on_swatches,
        );
        self.start_headless(ctx);
        for (field, value) in fields {
            if let Err(refusal) = self.set_field(field, value.clone()) {
                (
                    self.started,
                    self.host,
                    self.opening,
                    self.current,
                    self.given,
                    self.color_set,
                    self.picked_swatch,
                    self.restored_swatch,
                    self.memory,
                    self.tab,
                    self.on_swatches,
                ) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }

    /// The host closed the dialog from outside: its dropper ends with it.
    fn cancelled(&mut self, _: &Context) {
        self.requests.cancel();
        self.system = None;
    }

    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<ColorPickerResult>> {
        let env = Env::of(ui);
        let words = env.words::<ColorPickerDialogWords>();
        if self.external {
            // The stand-in shows the colour; the window stays blocked until the app answers for it.
            BlockingOverlay::new(self.title_label(&env, &words)).cursor(CursorIcon::Default).show(ui, |_, _| {});
            return None;
        }
        let common = env.words::<CommonWords>();
        if !self.started {
            self.start(env.view().host());
        }
        // A panel already up stays in charge until it answers, even if the setting is turned off meanwhile: the
        // in-window dialog and the panel would otherwise hold two colours.
        if (system_panel::wanted() || self.system.is_some())
            && let Some(answer) = self.show_system(ui, stack.is_top(self.id))
        {
            return answer;
        }
        self.follow_top(stack.is_top(self.id));
        let answered = self.requests.take_answers().into_iter().rev().find_map(|answer| match answer {
            HostAnswer::Eyedropper { key, color, .. } if key == self.key => Some(color),
            _ => None,
        });
        self.sample = answered.or(self.sample.take());

        let title = self.title_label(&env, &words);
        let cmyk = CmykModel::new(self.cmyk.clone().unwrap_or_else(|| CmykConverter::coated().clone()));
        let fallback;
        let gamut = match &self.gamut {
            Some(gamut) => gamut,
            None => {
                fallback = Gamut::cmyk(cmyk.converter().clone());
                &fallback
            }
        };
        let footer = ResetFooter::new(ui, None, true);
        // A swatch picked at the opening colour is a change Reset takes back.
        let changed = self.current != self.opening || self.picked_swatch.is_some();
        let mut buttons = footer.buttons(FooterButton::new(common.ok.clone(), DialogRole::Accept).enabled(self.current.is_some()), changed).to_vec();
        let full = self.layout == ColorPickerDialogLayout::Full;
        // The buttons after OK and Cancel are placed by position; their indices are read back from the list.
        let mut toggle_at = None;
        if self.swatches.is_some() && full {
            toggle_at = Some(buttons.len());
            let label = if self.memory.swatches { words.color_models.clone() } else { words.color_swatches.clone() };
            buttons.push(FooterButton::new(label, DialogRole::Other).stays_open(true));
        }
        let mut add_at = None;
        if self.add_to_swatches && full {
            add_at = Some(buttons.len());
            buttons.push(FooterButton::new(words.add_to_swatches.clone(), DialogRole::Other).stays_open(true));
        }

        let arm = self.sampling.then_some(self.canvas).flatten();
        let keep_open = self.canvas;
        let screen = self.eyedropper && full && env.view().shell().caps.contains(Caps::SCREEN_CAPTURE);
        let hex_notations = self.hex_notations;
        // The Full picker keeps a cell for the buttons; the tabbed body has none, so they stand in the side column, as in
        // Word's Colors dialog.
        let place = if full { ButtonPlace::Body } else { ButtonPlace::Side };
        // The colors whose model values the app gave with them.
        let given = [self.opening, self.given];
        let Self {
            current,
            opening,
            compare,
            no_current,
            memory,
            screen_busy,
            sample,
            pending_screen,
            pending_alert,
            focus_lab_lightness,
            lab_values_as_shown,
            open,
            layout,
            standard,
            swatches: view,
            swatches_drawn,
            picked_swatch,
            working_rgb,
            placement,
            ..
        } = self;
        let working_rgb = working_rgb.as_deref().map(|model| model as &dyn ColorModel);
        let mut held: Mixed<PickedColor> = current.map_or(Mixed::Mixed, Mixed::Same);
        let (sampled, busy, compare_with) = (sample.take(), *screen_busy, compare.then(|| opening.map_or(Mixed::Mixed, Mixed::Same)));
        let color = current.map(|current| current.color);
        let web_only = memory.web_colors;
        // A field that held its input to the range in this pass raises the alert; the Enter that committed it then does
        // not confirm, so the dialog stays on the host's stack for the host to take the alert. The next Enter confirms.
        let held_now = std::cell::Cell::new(false);
        let mut clicked = None;
        let mut restored = false;
        let mut sample_processed = false;
        // The body has one size, so no edge is a grip: a press beside the title moves the dialog.
        let dialog = Dialog::new(title.clone()).resizable(false);
        let picker_dialog = match placement {
            Some(key) => dialog.remember(key.clone()),
            None => dialog,
        };
        let shown = picker_dialog
            .opened(Bind::bound(open))
            .buttons(buttons)
            .button_place(place)
            .close_on_enter(true)
            .initial_focus(Initial::Keep)
            .backdrop(Backdrop::None)
            .roomy(true)
            .close_guard(|button, _| button.role() != DialogRole::Accept || !held_now.get())
            .show(ui, |ui, cx| {
                if let Some(canvas) = keep_open {
                    cx.keep_view_open(canvas);
                }
                if let Some(canvas) = arm {
                    cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
                }
                if *layout == ColorPickerDialogLayout::Tabbed {
                    let body = TabbedBody {
                        title: &title,
                        working_rgb,
                        words: &words,
                        standard: standard.as_ref(),
                        compare: compare_with,
                        no_current: *no_current,
                        hex_notations,
                        given,
                    };
                    body.show(ui, &mut *memory, &mut held);
                    return;
                }
                // PLAN: the swatch view should keep the value fields and replace only the area and strip, which the picker body
                // (picker/mod.rs, not in this set) lays out; here it replaces the whole picker body.
                if let Some(view) = view.as_ref().filter(|_| memory.swatches) {
                    clicked = show_swatches(ui, view, &mut memory.library, &mut held, *picked_swatch, &words.library, swatches_drawn.as_ref());
                    return;
                }
                let mut models = models_with(working_rgb, |on| on.full);
                models.push(&cmyk);
                let mut warnings = Vec::new();
                if let Some(color) = color {
                    let rgb = [color.r, color.g, color.b];
                    if let Some(nearest) = gamut.nearest(color) {
                        warnings.push(ColorWarning::new(words.out_of_gamut.clone(), Srgba { a: color.a, ..nearest }));
                    }
                    if !web_only && let Some(nearest) = not_web_safe(rgb) {
                        warnings.push(ColorWarning::web_colors(
                            words.not_web_color.clone(),
                            Srgba { r: nearest[0], g: nearest[1], b: nearest[2], a: color.a },
                        ));
                    }
                }
                let mut picker = ColorPicker::new(title.clone(), Bind::bound_mixed(&mut held))
                    .layout(ColorPickerLayout::Full)
                    .models(models)
                    .mode(Bind::bound(&mut memory.mode))
                    .web_colors(Bind::bound(&mut memory.web_colors))
                    .warnings(warnings)
                    .eyedropper(screen)
                    .eyedropper_busy(busy)
                    .hex_notations(hex_notations)
                    .given(given)
                    .focus_lab_lightness(*focus_lab_lightness)
                    .lab_values_as_shown(*lab_values_as_shown);
                if let Some(sampled) = sampled {
                    picker = picker.sampled(sampled);
                    sample_processed = true;
                }
                if let Some(compare) = compare_with {
                    picker = picker.compare(compare);
                }
                picker = picker.compare_none(*no_current);
                let output = picker.show(ui);
                restored = output.restored;
                if let Some(gesture) = output.screen_pick {
                    *pending_screen = Some(gesture);
                }
                if let Some(held) = output.held {
                    *pending_alert = Some((title.clone(), held, Env::of(ui)));
                    held_now.set(true);
                }
            });
        let after = clicked.and_then(|swatch| self.swatch_color(swatch)).or_else(|| held.same().copied());
        let constrained = after.and_then(|picked| self.constrain_color(picked));
        if after.is_none() || constrained.is_some() {
            // A swatch click names the swatch; any other change to the colour leaves it picked from no swatch.
            if clicked.is_some() {
                self.picked_swatch = clicked;
                self.given = constrained;
                self.restored_swatch = false;
            } else if restored || sample_processed || after != self.current {
                self.picked_swatch = None;
                self.restored_swatch = false;
            }
            self.current = constrained;
        }

        let (picked, closed) = (shown.output.picked, shown.output.closed);
        if picked.is_some() && picked == toggle_at {
            self.memory.swatches = !self.memory.swatches;
            return None;
        }
        let ok = (picked == Some(0) || closed == Some(CloseReason::Enter)) && self.current.is_some() && !held_now.get();
        if picked == Some(0) && held_now.get() {
            return None;
        }
        if closed == Some(CloseReason::Enter) && held_now.get() {
            // With OK off (no colour yet) Enter dismissed the dialog in the press that inserted the closest value: it stays
            // open over that value for the alert, as when OK takes the Enter.
            self.open = true;
            return None;
        }
        if !ok && picked == Some(1) && footer.resetting() {
            self.current = self.opening;
            self.picked_swatch = None;
            self.restored_swatch = false;
            return None;
        }
        if picked.is_some() && picked == add_at {
            self.pending_swatch = self.current;
            return None;
        }
        match (ok, closed) {
            (true, _) => self.accept(ui.ctx()).map(DialogResult::Ok),
            (false, Some(_)) => {
                self.requests.cancel();
                Some(DialogResult::Cancel)
            }
            (false, None) => None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn the_panel_colour_keeps_the_dialog_alpha_and_an_unchanged_colour_keeps_its_model_values() {
        let black = Srgba { r: 0.0, g: 0.0, b: 0.0, a: 0.5 };
        let held = PickedColor::cmyk(black, [0.0, 0.0, 0.0, 100.0]);
        let mut dialog = ColorPickerDialog::new("fill", "Fill", black);
        dialog.set_color(held);
        dialog.take_panel_color(Srgba { a: 1.0, ..black });
        assert_eq!(dialog.current, Some(held), "the panel left the colour as it was");
        let red = Srgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
        dialog.take_panel_color(red);
        assert_eq!(dialog.current, Some(PickedColor { color: Srgba { a: 0.5, ..red }, model: None }), "a new colour drops them");
    }
}
