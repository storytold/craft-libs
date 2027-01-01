//! [`AdjustmentsPanel`]: the grid of adjustment buttons a document panel offers for adding an adjustment layer.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{ColumnWidth, Metrics, NavShape, Proposal, Roving, Sense};
use craft_ui::buttons::{Arrangement, Button, IconButton, IconButtonStyle};
use craft_ui::contract::{
    BodyLayout, Common, Component, Container, ContainerProps, Cx, Gap, Meta as _, NoValue, Outcome, Pad, Pattern, Props as _, Role, Show as _,
    ShowContainer as _, Sizing, TooltipSpec, clicked,
};
use craft_ui::display::Divider;
use craft_ui::layout::{CellAlign, GridFit};
use craft_ui::layout_components::Grid;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, GlyphRole, StyleCx, Variant};
use egui::{Response, Ui};

use super::{AdjustWords, AdjustmentKind};

/// The gap between the buttons, in the grid's layout and in the column count.
const BUTTON_GAP: Gap = Gap::Tight;

/// What the Adjustments panel reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct AdjustmentsPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// The kind whose button was activated this pass.
    pub picked: Option<AdjustmentKind>,
}

impl Outcome for AdjustmentsPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A grid of icon buttons in one roving group; the app picks which kinds it offers (default all). As
/// [`tiles`](Self::tiles), each kind shows its name under its icon, in groups.
///
/// - Each button shows the kind's icon and is named, and has its tooltip, by the kind's title. The buttons keep the
///   order of [`AdjustmentKind::ALL`], or of the subset given to [`kinds`](Self::kinds), and wrap to the width the
///   panel is given.
/// - The arrow keys move between the buttons by the grid they form; Tab leaves the group.
/// - The app names what the buttons are for (its "Add an adjustment" caption) and runs the command of the picked kind.
#[must_use = "show the panel with `show`"]
#[derive(Pattern)]
pub struct AdjustmentsPanel<'a> {
    label: Label,
    kinds: &'a [AdjustmentKind],
    disabled: &'a [(AdjustmentKind, Option<Label>)],
    glyphs: Option<GlyphRole>,
    tiles: bool,
}

impl<'a> AdjustmentsPanel<'a> {
    /// A panel named `label` offering every kind.
    pub fn new(label: impl Into<Label>) -> Self {
        AdjustmentsPanel { label: label.into(), kinds: &AdjustmentKind::ALL, disabled: &[], glyphs: None, tiles: false }
    }

    /// Offers only `kinds`, in that order.
    pub fn kinds(mut self, kinds: &'a [AdjustmentKind]) -> Self {
        self.kinds = kinds;
        self
    }

    /// Disables the buttons of these kinds, each with the reason it can't be used now, when there is one. A disabled
    /// button keeps its place and is not picked; with a reason it stays in the arrow keys' order, its tooltip shows its
    /// name and the reason ([`AdjustWords::disabled_reason`]), and the reason is its accessible description.
    pub fn disabled(mut self, kinds: &'a [(AdjustmentKind, Option<Label>)]) -> Self {
        self.disabled = kinds;
        self
    }

    /// Uses this icon style for the buttons. By default they inherit their parent's glyph role.
    pub fn glyphs(mut self, role: GlyphRole) -> Self {
        self.glyphs = Some(role);
        self
    }

    /// Shows each kind as a tile, its name under its icon on up to two lines, in place of the bare icon. The tiles are
    /// as wide as the widest name needs, and a divider sets the groups of [`AdjustmentKind::ALL`] apart; the arrow keys
    /// go on from one group to the next.
    pub fn tiles(mut self) -> Self {
        self.tiles = true;
        self
    }

    /// Draws the grid and reports the picked kind.
    pub fn show(self, ui: &mut Ui) -> AdjustmentsPanelOutput {
        if self.tiles { self.show_tiles(ui) } else { self.show_icons(ui) }
    }

    /// `button` for `kind`, named and with its tooltip: disabled, with the reason, when the app disabled the kind.
    fn offered<B: craft_ui::contract::Props>(&self, button: B, kind: AdjustmentKind, env: &Env, words: &AdjustWords) -> B {
        let name = kind.label(words);
        let mut button = button.id_salt(kind.key()).label(name.clone());
        let mut tooltip = TooltipSpec::new(name.clone());
        if let Some((_, reason)) = self.disabled.iter().find(|(refused, _)| *refused == kind) {
            button = button.enabled(false);
            if let Some(reason) = reason {
                let (name, reason) = (env.view().resolve(&name), env.view().resolve(reason));
                tooltip = tooltip.disabled_text(words.disabled_reason.fill(&[("name", name.as_str()), ("reason", reason.as_str())]));
                button = button.description(reason.as_str());
            }
        }
        button.tooltip(tooltip)
    }

    /// The tile of `kind`.
    fn tile(&self, kind: AdjustmentKind, env: &Env, words: &AdjustWords) -> Button<'static> {
        let name = kind.label(words);
        let painted = two_lines(env.view().resolve(&name).as_str());
        let tile = Button::new(name).icon(kind.icon()).painted(painted).arrangement(Arrangement::Stacked).variant(Variant::GHOST);
        let tile = match self.glyphs {
            Some(role) => tile.glyphs(role),
            None => tile,
        };
        self.offered(tile.sizing(Sizing::FillWidth), kind, env, words)
    }

    fn show_tiles(self, ui: &mut Ui) -> AdjustmentsPanelOutput {
        let env = Env::of(ui);
        let words = env.words::<AdjustWords>();
        let (gap, room) = (BUTTON_GAP.points(ui), ui.available_width());
        let ideal = |kind: &AdjustmentKind| self.tile(*kind, &env, &words).with_changes(ui).measure_in(ui, Proposal::Ideal).x;
        let side = self.kinds.iter().map(ideal).fold(0.0, f32::max).ceil().min(room);
        let groups: Vec<&[AdjustmentKind]> = self.kinds.chunk_by(|a, b| a.group() == b.group()).collect();
        let most = groups.iter().map(|group| group.len()).max().unwrap_or(1);
        let columns = vec![ColumnWidth::Fixed(side); columns_within(room, side, gap, most)];
        let mut picked = None;
        let props = ContainerProps::new().layout(BodyLayout::Stack).roving(Roving::new(NavShape::PlacedRows));
        let shown = ButtonGrid::of(self.label.clone(), props, self.glyphs).show(ui, |ui, _| {
            for (at, group) in groups.iter().enumerate() {
                if at > 0 {
                    Divider::horizontal().id_salt(("divider", at)).show(ui);
                }
                let grid = Grid::of_columns(columns.clone()).fit(GridFit::Fixed).cells(CellAlign::Top).gap(BUTTON_GAP);
                grid.id_salt(("group", at)).show(ui, |ui, _| {
                    for &kind in *group {
                        if clicked(&self.tile(kind, &env, &words).show(ui)) {
                            picked = Some(kind);
                        }
                    }
                });
            }
        });
        AdjustmentsPanelOutput { response: shown.output, picked }
    }

    fn show_icons(self, ui: &mut Ui) -> AdjustmentsPanelOutput {
        let (kinds, glyphs) = (self.kinds, self.glyphs);
        let env = Env::of(ui);
        let words = env.words::<AdjustWords>();
        let gap = BUTTON_GAP.points(ui);
        let button = || {
            let one = IconButton::new(AdjustmentKind::Curves.icon());
            let one = match glyphs {
                Some(role) => one.glyphs(role),
                None => one,
            };
            one.with_changes(ui).measure_in(ui, Proposal::Ideal).x
        };
        let columns = ButtonGrid::columns(&StyleCx::of_env(ui.ctx(), &env), ui.available_width(), gap, kinds.len(), button);
        let mut picked = None;
        let shown = ButtonGrid::new(self.label.clone(), columns, glyphs).show(ui, |ui, _| {
            for &kind in kinds {
                if clicked(&self.offered(IconButton::new(kind.icon()), kind, &env, &words).show(ui)) {
                    picked = Some(kind);
                }
            }
        });
        AdjustmentsPanelOutput { response: shown.output, picked }
    }
}

/// How many of `count` buttons of the width `side` fit across `width` with `gap` between them, at least one.
fn columns_within(width: f32, side: f32, gap: f32, count: usize) -> usize {
    (((width + gap) / (side + gap)).floor() as usize).clamp(1, count.max(1))
}

/// The name as a tile paints it. A stacked button breaks a long label at the space nearest its middle; "&" stays on the
/// first line ("Black &", "White"), and a name without a space breaks after its slash ("Hue/", "Saturation").
fn two_lines(name: &str) -> String {
    let slash = || name.split_once('/').filter(|_| !name.contains(' ')).map(|(first, rest)| (format!("{first}/"), rest));
    match name.split_once(" & ").map(|(first, rest)| (format!("{first} &"), rest)).or_else(slash) {
        Some((first, rest)) if !rest.is_empty() => format!("{first}\n{rest}"),
        _ => name.to_owned(),
    }
}

/// The style of the button grid: it paints nothing of its own.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "a plain wrapper; its columns are counted from the full width, which a padding would narrow")]
#[non_exhaustive]
struct ButtonGridStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The wrapping row of buttons, one roving group. A container's group steps over its members, which carry no row
/// lengths, so the group is a wrapped grid of the column count the caller works out from the width it gives.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(container, unregistered)]
struct ButtonGrid {
    #[common]
    common: Common,
    #[container()]
    props: ContainerProps,
}

impl ButtonGrid {
    /// How many of `count` buttons fit across `width` with `gap` between them. An icon button is square at the
    /// control height, unless an app changed it: then `button` measures one.
    fn columns(cx: &StyleCx<'_>, width: f32, gap: f32, count: usize, button: impl FnOnce() -> f32) -> usize {
        let changed = cx.adjusts::<IconButtonStyle>() && {
            let own = IconButton::style(cx, IconButton::new(AdjustmentKind::Curves.icon()).style_key());
            cx.adjusted_style(own.clone()) != own
        };
        let side = if changed { button() } else { cx.tokens.size.control.md };
        columns_within(width, side, gap, count)
    }

    fn new(label: Label, columns: usize, glyphs: Option<GlyphRole>) -> Self {
        let props = ContainerProps::new().layout(BodyLayout::row().wrap(true)).roving(Roving::new(NavShape::wrapped_grid(columns)));
        ButtonGrid::of(label, props, glyphs)
    }

    /// The group over `props`, which sets its layout and how the arrow keys move in it.
    fn of(label: Label, props: ContainerProps, glyphs: Option<GlyphRole>) -> Self {
        let mut props = props.pad(Pad::None).sizing(Sizing::FillWidth).body_gap(BUTTON_GAP);
        if let Some(role) = glyphs {
            props = props.child_glyphs(role);
        }
        ButtonGrid { common: Common::new(), props }.label(label)
    }
}

impl Component for ButtonGrid {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = ButtonGridStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ButtonGridStyleKey) -> ButtonGridStyle {
        ButtonGridStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for ButtonGrid {}
