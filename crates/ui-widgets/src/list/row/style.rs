//! The look of a row: ListRowStyle, the fill and ink rules of its flags.

use super::placement::Sizes;
use crate::display::divider::SeparatorRule;
use crate::style::{ComponentStyle, DataColor, Flags, FocusLook, IconLook, StyleColor, StyleCx, SurfaceLook, TextLook};
use craft_behavior::Metrics;
use craft_theme::{Contrast, Rgba, Stateful, States, contrast_ratio, identifiable_outline, over};

/// Least contrast ratio of a selected fill on the panel for it to identify the row alone: standard, high.
const OUTLINE_MIN: (f64, f64) = (3.0, 4.5);

/// The look of a row.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ListRowStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The least height, `sizes.row`.
    #[style(metrics)]
    #[style(closed = "the row places its parts by `sizes`, and its list places it by the same height; a `TokenAdjust` changes both")]
    pub(super) metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The label. Its role also gives the height of the label's line, and a row that is measured grows with it: a source that
    /// fixes its rows' heights and a tile grid's headers keep theirs.
    #[style(text)]
    pub text: TextLook,
    /// The row's icon. Its ink only: the side is `sizes.mark`.
    #[style(icon)]
    pub icon: IconLook,
    /// The row's trailing icons. Their ink only: the side is `sizes.icon`.
    #[style(icon)]
    pub trailing_icon: IconLook,
    /// The ink of a strong trailing text part by the part's own state (`part_enabled`): none of its own while enabled,
    /// so the part reads in the row's muted ink, and `text.disabled` while disabled.
    pub part_text: Stateful<Option<StyleColor>>,
    /// The ink of the row's buttons, lamp toggles and disclosure arrow while they are disabled, on a fill that `fill_ink` is
    /// for: `text.disabled`, moved to read on that fill at high contrast.
    pub part_on_fill: Stateful<StyleColor>,
    /// The ink of the row's buttons and its disclosure arrow on a fill that replaces the panel under the row: the
    /// selection's, or the accent's on a command highlight, as `text` has it for the label there: change the two
    /// together. `None` on a row that sits on the panel or under a hover tint, where they keep their own ink.
    pub fill_ink: Stateful<Option<StyleColor>>,
    /// The glyph of a toggle cell that is on and of a link between thumbnails that links: `text.muted` at rest, the
    /// normal ink under the pointer. Its ink only: a toggle's side is `sizes.mark`, a link's `sizes.icon`.
    #[style(icon)]
    pub toggle: IconLook,
    /// The glyph of a toggle cell that is off or mixed and of a link that does not link: `text.faint` at rest, the
    /// normal ink under the pointer. Its ink only: the side is as `toggle`'s.
    #[style(icon)]
    pub toggle_off: IconLook,
    /// The detail line, the wrapped lines and, in the row's lead role, the leading text.
    #[style(text)]
    pub detail: TextLook,
    /// The ink of `lines` that stay readable on a disabled row (`ListRow::lines_readable`).
    pub reason: Stateful<StyleColor>,
    /// A text cell and a status cell's text.
    #[style(text)]
    pub cell: TextLook,
    /// A text cell of a column that reads muted.
    #[style(text)]
    pub cell_muted: TextLook,

    /// `accent.text`: the ink of a lead column's time line ([`LeadColumn::time`](super::LeadColumn::time)), as every
    /// time value reads, and of an accent trailing text ([`ListRow::trailing_short`](super::ListRow::trailing_short)).
    pub accent_text: StyleColor,
    /// The edge of an off toggle cell's empty box (`ToggleCell::off_box`): `line.control_edge`, `stroke.thin` wide.
    pub toggle_box: StyleColor,
    /// The inside of that box: `surface.sunken`, a little darker than the row.
    pub toggle_box_fill: StyleColor,
    /// The dash inside an enabled lamp toggle when off, made to stand out on `toggle_box_fill`: change the two together.
    pub lamp_mark: StyleColor,
    /// The frame at the edge of each thumbnail's slot, around its picture: `line.frame`, `stroke.thin` wide.
    pub thumb_frame: StyleColor,
    /// The rule of a separator row and its room, as a menu's separator has.
    pub separator: SeparatorRule,
    /// A job card's fill ([`ProgressLayout::Card`](super::ProgressLayout::Card)), which it paints under the room it
    /// keeps above itself; `None` for every other row, whose surface is its fill.
    pub card_fill: Option<Stateful<StyleColor>>,
    /// The row's height, the room around and between its parts, and the sizes of its icons and thumbnails.
    pub sizes: Sizes,
}

/// Which rules a row's fill and ink follow.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowForm {
    /// An item of a list.
    List,
    /// A row of a menu, or an option that runs a command: the lead row is the command highlight.
    Command,
    /// An option of a listbox: the chosen row keeps the selected fill, the lead row the hover fill.
    Option,
}

impl RowForm {
    /// The form of a row that is an `option` and runs a `command` or not.
    pub(super) fn of(option: bool, command: bool) -> RowForm {
        match () {
            _ if option && command => RowForm::Command,
            _ if option => RowForm::Option,
            _ => RowForm::List,
        }
    }
}

/// How the active row of a menu, a popup list's command rows and the palette, and an open menu bar title, show it. An
/// app sets it once at its root (`RootEnv::values`); the default is the accent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum CommandHighlight {
    /// `accent.fill` with `text.on_accent_fill`.
    #[default]
    Accent,
    /// The hover tint (`state.hover`) with the row's own ink, as a row with an open submenu shows it.
    Hover,
}

/// The fill of a hovered and of a highlighted (`ListRow::highlight`) row, as the host tints it. A host sets it on the
/// scope of its list (`with_env`); the default `None` keeps the theme's hover token (`state.hover`) everywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
pub struct HoverTint(Option<DataColor>);

impl HoverTint {
    /// The host's tint for the hovered and the highlighted row.
    pub const fn new(color: DataColor) -> Self {
        HoverTint(Some(color))
    }
}

impl std::hash::Hash for HoverTint {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // (a colour folded into the style key by its four bytes)
        self.0.map(|color| color.0.to_array()).hash(state);
    }
}

/// A colour from data laid over the selection's fill of a selected row, as the host tints it (photocraft#17796: in Quick
/// Mask the active layer row takes the overlay colour at its opacity). The colour's alpha is how much of it covers the
/// selection's fill. A host sets it on the scope of its list (`with_env`); the default `None` keeps the theme's
/// selection fill (`state.selected`).
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
pub struct SelectedTint(Option<DataColor>);

impl SelectedTint {
    /// The host's tint over the selected rows' fill.
    pub const fn new(color: DataColor) -> Self {
        SelectedTint(Some(color))
    }
}

impl std::hash::Hash for SelectedTint {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // (a colour folded into the style key by its four bytes)
        self.0.map(|color| color.0.to_array()).hash(state);
    }
}

/// How the chosen row of a listbox (a select's or a combo box's open list) shows it. An app sets it once at its root
/// (`RootEnv::values`); the default is the selection's fill, as a list's selected row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ChosenOption {
    /// `state.selected` with `text.on_selected`, and a check mark before the chosen row's text.
    #[default]
    Selected,
    /// `accent.fill` with `text.on_accent_fill`, apart from a list's selected rows, and no mark column: the fill alone
    /// marks the chosen row. FilmCraft's.
    Accent,
    /// No fill: every option shows a radio mark, the chosen one's filled (●) and the others' empty (○), so the list
    /// reads as the one choice it is. LoopCraft's.
    Radio,
}

impl ChosenOption {
    /// The fill and the ink of a chosen option: a list's chosen row, a filled tab, the current row of a filled value
    /// menu. Under [`ChosenOption::Radio`] a list's option shows its mark instead, and the rest take the selection's.
    pub fn fill_and_ink(self, colors: &craft_theme::ColorTokens) -> (Rgba, Rgba) {
        match self {
            ChosenOption::Selected | ChosenOption::Radio => (colors.state.selected, colors.text.on_selected),
            ChosenOption::Accent => (colors.accent.fill, colors.text.on_accent_fill),
        }
    }
}

/// How tall a row with a thumbnail stands, and how far a tree row indents per level. An app sets it at its root or on
/// the scope of a list (`with_env`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ThumbRows {
    /// The thumbnail with `space.gap.stack` around it, at least a standard control and the panel padding high; a level
    /// of indent is an icon slot.
    #[default]
    Roomy,
    /// The thumbnail with `space.gap.tight` around it, at least the row's own height; a level of indent is a small
    /// icon and `space.gap.tight`: VectorCraft's Layers panel.
    Tight,
}

/// How far a tree row indents per level, in points: a host whose tree narrows its step as it deepens sets it on the
/// scope of the lists (`with_env`), and changes it when the room its names need does. `0`, the default, keeps the size
/// set's own step: an icon slot, or `ThumbRows::Tight`'s small icon and `space.gap.tight`. The label, the icon and the
/// disclosure all follow it, and so does the `AccessKit` tree's level: only the step changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
pub struct TreeIndent(f32);

impl TreeIndent {
    /// A host's step, in points; `0` (or no value) keeps the size set's own step.
    pub const fn new(step: f32) -> Self {
        TreeIndent(step)
    }

    /// The step in points, as given.
    pub const fn step(self) -> f32 {
        self.0
    }
}

impl std::hash::Hash for TreeIndent {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // (a length folded into the style key by its bits: `f32` has no `Hash` of its own)
        std::hash::Hash::hash(&self.0.to_bits(), state);
    }
}

/// What the row fill depends on.
#[derive(Clone, Copy)]
pub(super) struct FillKey {
    pub(super) striped: bool,
    pub(super) surface: Option<crate::style::SurfaceKind>,
    pub(super) layer: bool,
    pub(super) form: RowForm,
}

/// The fill of a row: a stripe at rest, the hover and pressed tints over it, the selection's
/// fills, and the lead row's hover tint (selected hover on a selected row). An emphasized row that is not selected
/// keeps its hover tint.
pub(super) fn fill_of(cx: &StyleCx<'_>, key: FillKey) -> Stateful<StyleColor> {
    let state = &cx.tokens.color.state;
    let clear = Rgba::TRANSPARENT;
    let rest = match key.surface {
        Some(kind) if cx.contrast() == Contrast::Standard => Rgba::from(cx.surface(kind).fill),
        _ if key.striped => state.stripe,
        _ => clear,
    };
    // A host's tint (`HoverTint`) stands in for the theme's hover token on the scope it set it on; `None` keeps the token.
    let hover = match cx.env::<HoverTint>().0 {
        Some(tint) => Rgba(tint.0.to_array()),
        None => state.hover,
    };
    let c = |rgba: Rgba| cx.color(rgba);
    // `over` keeps the alpha of what is under it, so over a clear rest the tint is the token itself.
    let tinted = if rest.a() == 0 { hover } else { over(hover, rest) };
    let pressed = if rest.a() == 0 { state.pressed } else { over(state.pressed, rest) };
    // A host's tint (`SelectedTint`) lies over the selection's fills on the scope it set it on; `None` keeps them.
    let selection = |token: Rgba| match cx.env::<SelectedTint>().0 {
        Some(tint) => over(Rgba(tint.0.to_srgba_unmultiplied()), token),
        None => token,
    };
    let selected = selection(state.selected);
    let selected_hover = if key.layer { selected } else { selection(state.selected_hover) };
    let mut fill = Stateful::new(c(rest)).off(States::new(c(rest), c(tinted), c(pressed), c(rest))).on(States::new(
        c(selected),
        c(selected_hover),
        c(selected_hover),
        c(selected),
    ));
    if key.form != RowForm::List {
        // A command row and an option are active by their lead alone: the pointer moves the lead, so the pointer
        // resting on a row adds nothing, and a chosen option keeps the selected fill.
        fill = fill.off(States::new(c(rest), c(rest), c(rest), c(rest)));
    }
    let chosen = cx.env::<ChosenOption>();
    if key.form == RowForm::Option {
        // A radio list's chosen row shows its mark alone, on the rest fill.
        let on = if chosen == ChosenOption::Radio { rest } else { chosen.fill_and_ink(&cx.tokens.color).0 };
        // A grey chosen row keeps the quiet selection, on which its words are read, not the chosen fill.
        let grey = if chosen == ChosenOption::Radio { rest } else { selected };
        fill = fill.on(States::new(c(on), c(on), c(on), c(grey)));
    }
    for rule in flag_rules(key.form, cx.env::<CommandHighlight>(), chosen) {
        let rgba = match rule.fill {
            RuleFill::Tinted => tinted,
            RuleFill::Selected => selected,
            RuleFill::SelectedHover => selected_hover,
            RuleFill::Accent => cx.tokens.color.accent.fill,
            RuleFill::Hover => hover,
        };
        fill = fill.when(rule.flags, c(rgba));
    }
    fill
}

/// The outline of a selected layer row: only where the selected fill is a tint over the panel, and in high contrast
/// where the fill alone does not show on the panel; otherwise transparent.
pub(super) fn selected_outline(cx: &StyleCx<'_>) -> Rgba {
    let colors = &cx.tokens.color;
    let high = cx.contrast() == Contrast::High;
    let panel = colors.surface.panel;
    let selected = colors.state.selected;
    let min = if high { OUTLINE_MIN.1 } else { OUTLINE_MIN.0 };
    let shows = contrast_ratio(over(selected, panel), panel) >= min;
    let tint = selected.0[3] < 255;
    if tint || (high && !shows) { identifiable_outline(colors.line.control_edge, selected, &[panel], high) } else { Rgba::TRANSPARENT }
}

/// Which fill a flag rule paints.
#[derive(Clone, Copy)]
enum RuleFill {
    Tinted,
    Selected,
    SelectedHover,
    Accent,
    /// The hover token itself: translucent, so it tints the surface under a row of a menu.
    Hover,
}

/// The ink paired with a rule's fill.
#[derive(Clone, Copy)]
enum RuleInk {
    Base,
    OnSelected,
    OnAccentFill,
}

/// A flag rule of a row: the fill it paints and whether its ink is the selection's paired ink.
struct FlagRule {
    flags: Flags,
    fill: RuleFill,
    ink: RuleInk,
}

/// The flag rules of a row in priority order. Fill and ink both derive from this list, so an ink always pairs with
/// the fill under it: the lead row on a selected row paints the selected hover fill with `text.on_selected`, a
/// selected row shows its selection whether or not it is emphasized, an emphasized row that is not selected keeps its
/// hover-like fill and base ink, and the lead row alone keeps the hover tint. The command
/// form of a menu paints the lead row as `highlight` says: `accent.fill` with `text.on_accent_fill`, or the hover tint with
/// the base ink. The option form paints the chosen row as `chosen` says, `state.selected` with `text.on_selected` or
/// `accent.fill` with `text.on_accent_fill`, lead or not, and the lead row alone with `state.hover`.
fn flag_rules(form: RowForm, highlight: CommandHighlight, chosen: ChosenOption) -> Vec<FlagRule> {
    let emphasized = FlagRule { flags: Flags::EMPHASIZED, fill: RuleFill::Tinted, ink: RuleInk::Base };
    match form {
        RowForm::Command => {
            let emphasized = FlagRule { fill: RuleFill::Hover, ..emphasized };
            let lead = match highlight {
                CommandHighlight::Accent => FlagRule { flags: Flags::LEAD, fill: RuleFill::Accent, ink: RuleInk::OnAccentFill },
                CommandHighlight::Hover => FlagRule { flags: Flags::LEAD, ..emphasized },
            };
            return vec![emphasized, lead];
        }
        RowForm::Option => {
            let lead = FlagRule { flags: Flags::LEAD, fill: RuleFill::Hover, ink: RuleInk::Base };
            let chosen = match chosen {
                ChosenOption::Selected => FlagRule { flags: Flags::SELECTED, fill: RuleFill::Selected, ink: RuleInk::OnSelected },
                ChosenOption::Accent => FlagRule { flags: Flags::SELECTED, fill: RuleFill::Accent, ink: RuleInk::OnAccentFill },
                // The mark shows the choice: the chosen row is a row like the others, lit as they are when it leads.
                ChosenOption::Radio => return vec![lead],
            };
            return vec![chosen, lead];
        }
        RowForm::List => {}
    }
    vec![
        FlagRule { flags: Flags::LEAD | Flags::SELECTED, fill: RuleFill::SelectedHover, ink: RuleInk::OnSelected },
        FlagRule { flags: Flags::EMPHASIZED | Flags::SELECTED, fill: RuleFill::Selected, ink: RuleInk::OnSelected },
        emphasized,
        FlagRule { flags: Flags::LEAD, fill: RuleFill::Tinted, ink: RuleInk::Base },
    ]
}

/// The row looks of the collection items, on a `StyleCx`: lists, menus and popup lists share them.
pub trait RowStyleCx {
    /// The fill of a row of a menu or popup list: the active (lead) row is the command highlight ([`CommandHighlight`]),
    /// and a row with an open submenu (emphasized) keeps the hover tint.
    fn command_row_surface(&self) -> Stateful<StyleColor>;

    /// The surface of a face of a menu: the command highlight on square corners, as the old menu rows and bar titles
    /// drew it. A face selects it with `SurfaceLook`'s fill from here and `command_row_ink` for its text and icons.
    fn command_row_look(&self) -> SurfaceLook;

    /// The ink of a collection item's text or icon: `base`, the theme's paired `text.on_selected` on the selection
    /// fills, and `text.disabled` on a disabled item.
    fn row_ink(&self, base: Rgba) -> Stateful<StyleColor>;

    /// The ink of a menu or popup list row: `base`, the command highlight's ink on the active row, and `text.disabled` on
    /// a disabled row.
    fn command_row_ink(&self, base: Rgba) -> Stateful<StyleColor>;
}

impl RowStyleCx for StyleCx<'_> {
    fn command_row_surface(&self) -> Stateful<StyleColor> {
        fill_of(self, FillKey { striped: false, surface: None, layer: false, form: RowForm::Command })
    }

    fn command_row_look(&self) -> SurfaceLook {
        SurfaceLook::new(self.command_row_surface()).radius(egui::CornerRadius::ZERO)
    }

    fn row_ink(&self, base: Rgba) -> Stateful<StyleColor> {
        row_ink_of(self, self.color(base), RowForm::List)
    }

    fn command_row_ink(&self, base: Rgba) -> Stateful<StyleColor> {
        row_ink_of(self, self.color(base), RowForm::Command)
    }
}

/// The ink of a row's toggle and link glyphs: `row_ink_of` on `rest`, whose off states are the quiet ink's with `rest`
/// at rest, so the glyph reads in `text.normal` under the pointer and while pressed. The flag rules keep every fill's
/// paired ink.
pub(super) fn quiet_row_ink(cx: &StyleCx<'_>, form: RowForm, rest: Rgba) -> Stateful<StyleColor> {
    let rest = cx.color(rest);
    let mut ink = row_ink_of(cx, rest, form);
    ink.off = States { rest, ..cx.quiet_ink().off };
    ink
}

/// The ink of a part a hue inks (`ListRow::hue`): the hue read against `surface`, the row's own fill over what it
/// sits on, pushed to the text contrast (`StyleCx::hue_ink`). It pairs with the fills as `row_ink_of` pairs every
/// base, so a selected row keeps the selection's ink and a disabled row `text.disabled`.
pub(super) fn hued_ink(cx: &StyleCx<'_>, hue: crate::style::Hue, surface: Rgba, form: RowForm) -> Stateful<StyleColor> {
    row_ink_of(cx, cx.hue_ink(hue, surface), form)
}

/// `row_ink` for a base that is already a style colour (a tone). A disabled row's ink is `text.disabled`, moved to read on
/// the selection's fill at high contrast.
pub(super) fn row_ink_of(cx: &StyleCx<'_>, base: StyleColor, form: RowForm) -> Stateful<StyleColor> {
    // The chosen option of a list stands on the selection's fill while it is grey ([`fill_of`]), in that fill's ink:
    // the grey of a disabled row is not read on it.
    // A radio list's stays on the rest fill, where the muted shade is read and the disabled one is not.
    let chosen_grey = match cx.env::<ChosenOption>() {
        _ if form != RowForm::Option => disabled_ink_on_selection(cx, form),
        ChosenOption::Radio => cx.color(cx.tokens.color.text.muted),
        ChosenOption::Selected | ChosenOption::Accent => cx.color(cx.tokens.color.text.on_selected),
    };
    paired_ink(cx, form, base, (cx.color(cx.tokens.color.text.disabled), chosen_grey), |ink| ink)
}

/// `text.disabled` on the fill of a selected row of `form` (`StyleCx::disabled_ink_on`).
fn disabled_ink_on_selection(cx: &StyleCx<'_>, form: RowForm) -> StyleColor {
    let fill = fill_of(cx, FillKey { striped: false, surface: None, layer: false, form });
    cx.disabled_ink_on(Rgba::from(fill.on.unwrap_or(fill.off).disabled.egui()))
}

/// `text.disabled` on each of the row's fills: at high contrast moved to read there, as a selection's may be darker than
/// any surface.
pub(super) fn disabled_ink_on(cx: &StyleCx<'_>, fills: &Stateful<StyleColor>) -> Stateful<StyleColor> {
    let ink = |fill: StyleColor| cx.disabled_ink_on(Rgba::from(fill.egui()));
    let states = |fills: &States<StyleColor>| States::new(ink(fills.rest), ink(fills.hover), ink(fills.pressed), ink(fills.disabled));
    let mut inks = Stateful::new(ink(fills.off.rest)).off(states(&fills.off));
    inks.on = fills.on.as_ref().map(states);
    fills.when.iter().fold(inks, |inks, (mask, fill)| inks.when(*mask, ink(*fill)))
}

/// The ink the row's flags pair with a fill that replaces the panel under it, and `None` where the row keeps its base
/// ink: at rest, under a hover tint and while disabled. At high contrast a disabled row that is selected has the disabled
/// ink that reads on its selection.
pub(super) fn fill_ink_of(cx: &StyleCx<'_>, form: RowForm) -> Stateful<Option<StyleColor>> {
    let selected = (cx.contrast() == Contrast::High).then(|| disabled_ink_on_selection(cx, form));
    paired_ink(cx, form, None, (None, selected), Some)
}

/// `base` on the panel and under a hover tint, `disabled` on a disabled row (not selected, then selected), and the paired
/// ink of the selection's and the accent's fills as `on_fill` gives it.
fn paired_ink<T: Copy>(cx: &StyleCx<'_>, form: RowForm, base: T, disabled: (T, T), on_fill: impl Fn(StyleColor) -> T) -> Stateful<T> {
    let on_selected = on_fill(cx.color(cx.tokens.color.text.on_selected));
    let on_accent = on_fill(cx.color(cx.tokens.color.text.on_accent_fill));
    let chosen = cx.env::<ChosenOption>();
    // A radio list's chosen option sits on the rest fill, so it keeps the base ink.
    let on = if form == RowForm::Option && chosen == ChosenOption::Radio { base } else { on_selected };
    let mut ink = Stateful::new(base).off(States::new(base, base, base, disabled.0)).on(States::new(on, on, on, disabled.1));
    for rule in flag_rules(form, cx.env::<CommandHighlight>(), chosen) {
        ink = ink.when(
            rule.flags,
            match rule.ink {
                RuleInk::Base => base,
                RuleInk::OnSelected => on_selected,
                RuleInk::OnAccentFill => on_accent,
            },
        );
    }
    ink
}
