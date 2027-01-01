//! A colour menu over a DrawingML scheme.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::Selection;
use craft_drawingml::color::{ColorScheme, ColorTransform, Rgba, STANDARD_COLORS, SchemeSlot, VARIANT_ROWS, variants_of};
use craft_theme::Srgba;
use craft_ui::choice::{SwatchSpacing, SwatchTable};
use craft_ui::contract::{
    Bind, BodyCx, Gap, LeadOnOpen, LeastWidth, NoValue, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _,
};
use craft_ui::display::{Divider, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::MenuItem;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::overlay;
use craft_ui::runtime::requests::{EyedropperRequest, HostAnswer};
use craft_ui::style::TypeRole;
use craft_ui::text::HexField;
use egui::{Response, Ui};

craft_ui::words! {
    /// Words for the theme colour menu, English by default.
    #[non_exhaustive]
    pub struct ThemeColorMenuWords {
        /// The heading above scheme colours.
        theme: "themeColorMenu.theme" = "Theme Colors";
        /// The heading above the standard palette.
        standard: "themeColorMenu.standard" = "Standard Colors";
        /// The hex entry's visible label and accessible name.
        more: "themeColorMenu.more" = "More Colors…";
        /// The row that requests sampling from the document.
        eyedropper: "themeColorMenu.eyedropper" = "Eyedropper";
        /// How to take a sample after choosing the eyedropper.
        eyedropper_tip: "themeColorMenu.eyedropperTip" = "Click the slide to take the colour under the pointer";
        /// `{label}` names the colour menu.
        theme_table: template "themeColorMenu.themeTable" = "{label} theme colours";
        /// `{label}` names the colour menu.
        standard_table: template "themeColorMenu.standardTable" = "{label} standard colours";
        /// `{slot}` names the base colour and `{variant}` its tint or shade.
        variant: template "themeColorMenu.variant" = "{slot}, {variant}";
    }
}

/// The byte representation keeps conversion between DrawingML, fields and swatches in one place.
struct MenuColor(craft_theme::Rgba);

impl From<Rgba> for MenuColor {
    fn from(color: Rgba) -> Self {
        Self(craft_theme::Rgba([color.r, color.g, color.b, color.a]))
    }
}

impl From<craft_theme::Rgba> for MenuColor {
    fn from(color: craft_theme::Rgba) -> Self {
        Self(color)
    }
}

impl From<Srgba> for MenuColor {
    fn from(color: Srgba) -> Self {
        Self(color.to_rgba())
    }
}

impl MenuColor {
    fn swatch(self) -> Srgba {
        self.0.into()
    }

    fn pick(self) -> ColorPick {
        let craft_theme::Rgba([r, g, b, a]) = self.0;
        ColorPick::Rgb(Rgba { r, g, b, a })
    }
}

fn style_slot(slot: SchemeSlot) -> SchemeSlot {
    match slot {
        SchemeSlot::Lt1 => SchemeSlot::Bg1,
        SchemeSlot::Dk1 => SchemeSlot::Tx1,
        SchemeSlot::Lt2 => SchemeSlot::Bg2,
        SchemeSlot::Dk2 => SchemeSlot::Tx2,
        other => other,
    }
}

/// A menu body of scheme and standard colours, an optional none row, hex entry and an eyedropper.
#[derive(Pattern)]
pub struct ThemeColorMenu<'a> {
    label: Label,
    scheme: &'a ColorScheme,
    none: Option<Label>,
    key: String,
    current: Option<(ColorPick, Rgba)>,
}

impl<'a> ThemeColorMenu<'a> {
    /// A colour menu over the scheme, named by the label.
    pub fn new(label: impl Into<Label>, scheme: &'a ColorScheme) -> Self {
        let label = label.into();
        let key = label.as_str().to_owned();
        Self { label, scheme, none: None, key, current: None }
    }

    /// Adds a row for choosing no colour.
    pub fn none(mut self, label: impl Into<Label>) -> Self {
        self.none = Some(label.into());
        self
    }

    /// Names the eyedropper request; the label's text is the default key.
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    /// Marks the swatch matching `pick` and seeds More Colors with the resolved RGB digits on opening.
    ///
    /// Scheme picks match by style alias and transforms; Lt1, Dk1, Lt2 and Dk2 count as Bg1, Tx1, Bg2 and Tx2. RGB picks match only exact standard swatches.
    /// A custom RGB value can seed the field without selecting a swatch. `ColorPick::None` resets to
    /// neutral. This display state reports no pick until the user chooses or submits a value.
    pub fn current_color(mut self, pick: ColorPick, resolved: Rgba) -> Self {
        self.current = (pick != ColorPick::None).then_some((pick, resolved));
        self
    }

    /// Shows the menu body and requests closing after a pick or an eyedropper request.
    pub fn show(self, ui: &mut Ui, cx: &mut BodyCx<'_>) -> ThemeColorMenuOutput {
        let words = cx.env.words::<ThemeColorMenuWords>();
        let label = cx.env.resolve(&self.label);
        let slots = [
            SchemeSlot::Lt1,
            SchemeSlot::Dk1,
            SchemeSlot::Lt2,
            SchemeSlot::Dk2,
            SchemeSlot::Accent1,
            SchemeSlot::Accent2,
            SchemeSlot::Accent3,
            SchemeSlot::Accent4,
            SchemeSlot::Accent5,
            SchemeSlot::Accent6,
        ];
        // Computed rows have the same length under every slot, so a row-major table preserves the columns.
        let variants: Vec<_> = slots.iter().map(|slot| variants_of(self.scheme.get(*slot), None, true)).collect();
        let mut theme = Vec::new();
        let mut picks = Vec::new();
        for row in 0..=VARIANT_ROWS {
            for (slot, variants) in slots.iter().zip(&variants) {
                let (name, color, mods) = if row == 0 {
                    (Label::from(slot.label()), self.scheme.get(*slot), Vec::new())
                } else {
                    let Some(variant) = variants.get(row - 1) else { continue };
                    let name = words.variant.fill(&[("slot", slot.label()), ("variant", &variant.label)]);
                    (Label::from(name), variant.color, variant.mods.clone().unwrap_or_default())
                };
                theme.push((name, MenuColor::from(color).swatch()));
                picks.push(ColorPick::Scheme { slot: style_slot(*slot), mods });
            }
        }
        let standard: Vec<_> = STANDARD_COLORS.iter().map(|(color, name)| (Label::from(*name), MenuColor::from(*color).swatch())).collect();
        // The rows carry style aliases, so a caller's Lt1, Dk1, Lt2 or Dk2 compares as its alias.
        let current = self.current.as_ref().map(|(pick, _)| match pick {
            ColorPick::Scheme { slot, mods } => ColorPick::Scheme { slot: style_slot(*slot), mods: mods.clone() },
            other => other.clone(),
        });
        let current = current.as_ref();
        let theme_selection = picks.iter().position(|pick| Some(pick) == current);
        let standard_selection = match current {
            Some(ColorPick::Rgb(rgb)) => STANDARD_COLORS.iter().position(|(color, _)| color == rgb),
            _ => None,
        };
        let hex_seed = self.current.as_ref().map(|(pick, color)| (MenuColor::from(*color).0, pick));
        // With a colour shown, Enter on opening must not pick the first cell of a table that shows no selection.
        let theme_lead = if self.current.is_some() { LeadOnOpen::Selected } else { LeadOnOpen::First };
        let stack = Stack::new().id(cx.id.with("theme-color-menu")).gap(Gap::None).least_width(LeastWidth::Popup);
        let mut shown = stack.show(ui, |ui, _| {
            let mut eyedropper = None;
            // The two swatch sections stand a tight gap apart; each heading sits on its table.
            let tables = Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                let themed = Stack::new().gap(Gap::None).show(ui, |ui, _| {
                    Text::new(words.theme.clone()).role(TypeRole::BodyStrong).show(ui);
                    let table = SwatchTable::new(words.theme_table.fill(&[("label", label.as_str())]), &theme)
                        .per_row(slots.len())
                        .selection(Bind::given(theme_selection.map_or_else(Selection::default, Selection::single)))
                        .lead_on_open(theme_lead)
                        .tips(true)
                        .spacing(SwatchSpacing::Spaced)
                        .show_all(ui);
                    table.selected.or(table.open).and_then(|at| picks.get(at).cloned())
                });
                let standard = Stack::new().gap(Gap::None).show(ui, |ui, _| {
                    Text::new(words.standard.clone()).role(TypeRole::BodyStrong).show(ui);
                    let table = SwatchTable::new(words.standard_table.fill(&[("label", label.as_str())]), &standard)
                        .per_row(STANDARD_COLORS.len())
                        .selection(Bind::given(standard_selection.map_or_else(Selection::default, Selection::single)))
                        .tips(true)
                        .spacing(SwatchSpacing::Spaced)
                        .show_all(ui);
                    table.selected.or(table.open).and_then(|at| STANDARD_COLORS.get(at)).map(|(color, _)| MenuColor::from(*color).pick())
                });
                standard.inner.flatten().or(themed.inner.flatten())
            });
            let mut pick = tables.inner.flatten();
            Divider::horizontal().show(ui);
            if let Some(none) = &self.none
                && MenuItem::new(none.clone()).show(ui).ran
            {
                pick = Some(ColorPick::None);
            }
            pick = more_colors(ui, &words.more, hex_seed).or(pick);
            if MenuItem::new(words.eyedropper.clone()).tooltip(words.eyedropper_tip.clone()).show(ui).ran {
                eyedropper = Some(EyedropperRequest::new(self.key.clone()));
            }
            (pick, eyedropper)
        });
        // Only the real run reports. A rerun pass receives no earlier pass's input and carries no pick forward.
        let (pick, eyedropper) = shown.settle(|_, result| std::mem::take(result)).unwrap_or_default();
        if pick.is_some() || eyedropper.is_some() {
            cx.request_close();
        }
        ThemeColorMenuOutput { response: shown.output, pick, eyedropper }
    }

    /// Removes the first eyedropper answer for the key and returns its colour as a pick.
    pub fn take_answer(answers: &mut Vec<HostAnswer>, key: &str) -> Option<ColorPick> {
        let at = answers.iter().position(|answer| matches!(answer, HostAnswer::Eyedropper { key: answer_key, .. } if answer_key == key))?;
        match answers.remove(at) {
            HostAnswer::Eyedropper { color, .. } => Some(MenuColor::from(color).pick()),
            _ => None,
        }
    }
}

/// The opt-in hex draft lives for one menu opening, including blur and refocus.
#[derive(Clone, Copy, Default)]
struct HexDraft {
    value: Option<craft_theme::Rgba>,
    opening: u64,
}

fn more_colors(ui: &mut Ui, label: &Label, current: Option<(craft_theme::Rgba, &ColorPick)>) -> Option<ColorPick> {
    // The six-digit field holds RGB only; confirming it unchanged keeps the current pick, with its theme link and alpha.
    let seed = current.map(|(color, _)| craft_theme::Rgba::rgb(color.0[0], color.0[1], color.0[2]));
    let hex = Row::new().gap(Gap::Tight).show(ui, |ui, body| {
        let mut state = body.recall::<HexDraft>();
        let mut draft = seed.map(|seed| {
            let opening = overlay::drawing_parent(ui.ctx()).map_or_else(|| body.appeared(), |layer| overlay::opening(ui.ctx(), layer));
            if opening {
                state = HexDraft { value: Some(seed), opening: ui.ctx().cumulative_frame_nr() };
            }
            state.value.unwrap_or(seed)
        });
        let value = draft.as_mut().map_or_else(Bind::kept, Bind::bound);
        Text::new(label.clone()).show(ui);
        let hash = HexField::hash_label_in(ui);
        // The previous field can still own raw text during an exit fade, even if the RGB seed is unchanged.
        let hex = HexField::hex(label.clone(), value).placeholder("RRGGBB");
        let field = if seed.is_some() {
            body.labelled(ui, ("hex", state.opening), label.clone(), hash, hex)
        } else {
            body.labelled(ui, "hex", label.clone(), hash, hex)
        };
        if draft.is_some() {
            *body.memory::<HexDraft>() = HexDraft { value: draft, ..state };
        }
        field
    });
    // Blur and Tab can commit a draft to the field. Only explicit submission picks a colour.
    let hex = hex.inner.filter(|hex| hex.submitted && !hex.unparsed)?;
    hex.shown.as_ref().and_then(|value| value.same()).map(|color| match current {
        Some((_, pick)) if Some(**color) == seed => pick.clone(),
        _ => MenuColor::from(**color).pick(),
    })
}

/// The menu's one pick or eyedropper request of this pass.
#[non_exhaustive]
pub struct ThemeColorMenuOutput {
    /// The menu's response.
    pub response: Response,
    /// The colour chosen in this pass.
    pub pick: Option<ColorPick>,
    /// The eyedropper request made in this pass.
    pub eyedropper: Option<EyedropperRequest>,
}

impl Outcome for ThemeColorMenuOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A scheme colour with transforms, an explicit colour, or no colour.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColorPick {
    /// A style-alias scheme slot and the chosen tint or shade transforms; [`ColorPick::scheme`] builds one.
    #[non_exhaustive]
    Scheme {
        /// The scheme slot's style alias.
        slot: SchemeSlot,
        /// The selected variant's transforms; empty for the base colour.
        mods: Vec<ColorTransform>,
    },
    /// A standard, hex or eyedropper colour.
    Rgb(Rgba),
    /// No colour.
    None,
}

impl ColorPick {
    /// A scheme slot with the chosen variant's transforms; empty `mods` is the base colour.
    pub fn scheme(slot: SchemeSlot, mods: Vec<ColorTransform>) -> Self {
        Self::Scheme { slot, mods }
    }
}
