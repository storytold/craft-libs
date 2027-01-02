//! Shape, space, size and stroke tokens in logical pixels.

use crate::theme::EdgeSeed;

use crate::color::Rgba;

/// Corner radii in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct RadiusSet {
    /// Small parts: half of `control`, rounded; resolved after a theme's own shape applies, so it
    /// is not in a size set file.
    pub sm: f32,
    /// Buttons other than pills, fields, small controls.
    pub control: f32,
    /// Popups and menus.
    pub surface: f32,
    /// Windows and dialogs.
    pub window: f32,
    /// Docked panels.
    pub panel: f32,
    /// Push buttons; `Radius::Full` gives pills.
    pub button: f32,
    /// Pill-shaped parts (switch, slider, progress, badge); each clamps it to half its height.
    /// `Radius::Full` gives pills, 0 squares them.
    pub pill: f32,
}

/// How surfaces draw their edge. Only the `Surface` primitive reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Edge {
    /// No edge effect.
    #[default]
    Flat,
    /// A bevel of two rings, each `width` wide, drawn in four tones as Windows draws its 3D edges. Which tone goes
    /// on which ring and side depends on the surface kind (raised, window, sunken, pressed, etched).
    Bevel {
        /// The brightest tone (Windows' 3DHILIGHT).
        light: Rgba,
        /// The tone between the face and `light` (Windows' 3DLIGHT).
        midlight: Rgba,
        /// The tone between the face and `dark` (Windows' 3DSHADOW).
        shadow: Rgba,
        /// The darkest tone (Windows' 3DDKSHADOW).
        dark: Rgba,
        /// The width of each ring in logical pixels.
        width: f32,
    },
}

impl Edge {
    /// The seed this edge resolves from; a bevel drops its colours.
    pub fn seed(self) -> EdgeSeed {
        match self {
            Edge::Flat => EdgeSeed::Flat,
            Edge::Bevel { width, .. } => EdgeSeed::Bevel { width },
        }
    }
}

/// The shape of the knob a value track's thumb is drawn as (a slider's, a range slider's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, craft_ui_macros::PlainData)]
pub enum KnobShape {
    /// A round knob as wide as it is tall.
    #[default]
    Round,
    /// An upright tab, taller than it is wide.
    Tab,
}

/// The shape of a colour well that stands on its own: the wells of a foreground and background pair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, craft_ui_macros::PlainData)]
pub enum WellShape {
    /// A square with the small corner radius.
    #[default]
    Square,
    /// A circle.
    Round,
}

/// Corner radii, edge style, knob shape and well shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeTokens {
    /// Corner radii.
    pub radius: RadiusSet,
    /// Edge style.
    pub edge: Edge,
    /// How the thumbs of value tracks are drawn.
    pub knob: KnobShape,
    /// How colour wells that stand on their own are drawn.
    pub wells: WellShape,
}

/// Gaps between neighbouring elements, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gaps {
    /// Between tightly packed items.
    pub tight: f32,
    /// Between items on one line.
    pub inline: f32,
    /// Between the rows of a panel body (PhotoCraft's `ROW_GAP`) and around a section header.
    pub row: f32,
    /// Between stacked rows.
    pub stack: f32,
    /// Between neighbouring controls in a bar, and between a bar caption and its control.
    pub item: f32,
    /// Between groups.
    pub section: f32,
    /// Between the columns of a grid of cards, outline included.
    pub card_column: f32,
    /// Between the rows of a grid of cards.
    pub card_row: f32,
    /// After each label in a widely spaced strip of text tabs (`TabSpacing::Wide` in craft-ui-widgets): the room the
    /// label's underline runs on into before the next tab.
    pub wide_tab: f32,
}

/// Inner padding, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pads {
    /// Inside controls.
    pub control: f32,
    /// Inside panels.
    pub regular: f32,
    /// Inside default dialog frames. An app that sets `space.pad.regular` and not this keeps its dialogs padded as its
    /// panels are.
    pub dialog: f32,
    /// Inside roomy dialogs.
    pub roomy: f32,
    /// Inside badges, key caps and chips: tighter than a control.
    pub chip: f32,
    /// Beside the label of a medium segment of a segmented control.
    pub segment: f32,
    /// Beside a message box's content (`Pad::Message`); the roomy pad unless the app sets its own.
    pub message_x: f32,
    /// Above and under a message box's content (`Pad::Message`); the roomy pad unless the app sets its own.
    pub message_y: f32,
}

/// Spacing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpaceTokens {
    /// Gaps.
    pub gap: Gaps,
    /// Padding.
    pub pad: Pads,
    /// Insets from the edges of the screen.
    pub inset: Insets,
}

/// The gaps floating layers keep from the edges of the screen, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    /// The gap a floating layer (a dialog, a floating window) keeps from the screen edge.
    pub screen: f32,
    /// The page view's side margin: kept clear at each side of the pages, so a page fitted to the width stands this far
    /// from the view's edges.
    pub page_side: f32,
    /// The page view's margin above the first and below the last row of pages.
    pub page_margin: f32,
    /// The gap between pages and rows of pages.
    pub page_gap: f32,
    /// The room a canvas's Fit on Screen leaves around the document at each side.
    pub fit: f32,
}

/// One length per control size, in logical pixels: control heights, field widths.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControlSizes {
    /// Small controls.
    pub sm: f32,
    /// Standard controls.
    pub md: f32,
}

/// Icon sizes, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IconSizes {
    /// Inline and small-control icons.
    pub sm: f32,
    /// Standard icons.
    pub md: f32,
    /// Rail and toolbar icons.
    pub lg: f32,
    /// The glyph of a small icon-only button: smaller than `sm`, so it reads below the cap height of the text beside it.
    pub glyph_sm: f32,
    /// The glyph of a standard icon-only button.
    pub glyph_md: f32,
}

/// Tool-rail sizes, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RailSizes {
    /// Rail width.
    pub width: f32,
    /// Square button inside the rail.
    pub button: f32,
}

/// Bar heights, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BarSizes {
    /// Window title bar.
    pub title: f32,
    /// A dialog's flat title strip, as high as the close square in its corner.
    pub dialog_title: f32,
    /// Tab strip.
    pub tab: f32,
    /// Tab strip in its large form: large document tabs.
    pub tab_large: f32,
    /// Status bar.
    pub status: f32,
    /// Tool options bar.
    pub options: f32,
    /// Tool options bar in its narrow form, for a window too small for the full bar.
    pub options_narrow: f32,
    /// A dock column's bar, with its collapse chevron: a small control's height in the built-in sets.
    pub column: f32,
    /// A timeline's overview strip: the whole timeline in miniature, with the shown window on it.
    pub overview: f32,
}

/// Fixed sizes of controls and chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SizeTokens {
    /// Control heights.
    pub control: ControlSizes,
    /// The height of a standard push button, a text button's face (a small one stands `control.sm` high). An app that
    /// sets `size.control.md` and not this keeps its buttons a control high.
    pub button: f32,
    /// Icon sizes.
    pub icon: IconSizes,
    /// Tool rail.
    pub rail: RailSizes,
    /// Bars.
    pub bar: BarSizes,
    /// Panel header height.
    pub panel_header: f32,
    /// Least width of a popup surface: a menu or a popup list.
    pub popup_min: f32,
    /// Most width of a popover that names it (`Popover::max_width`): its content elides or wraps to it instead of
    /// widening the popover to its longest line.
    pub popover_max: f32,
    /// Thumbnail sides.
    pub thumb: ThumbSizes,
    /// Canvas drag handles.
    pub handle: HandleSizes,
    /// Pointer tolerance.
    pub hit: HitSizes,
    /// Side of a checkerboard cell in UI swatches and thumbnails.
    pub checker: f32,
    /// The least size of a plot or two-dimensional value area: the well of a point picker, before the
    /// picker's own fitting.
    pub plot: PlotSizes,
    /// Lengths of controls that stretch along one axis.
    pub length: LengthSizes,
    /// Row heights other than a control's.
    pub row: RowSizes,
    /// The thickness of the groove of a value track (a slider, a range slider, a progress bar).
    pub groove: f32,
    /// Gradient ramps: the colours a value runs through, drawn as a bar or as the groove of a track.
    pub ramp: RampSizes,
    /// Where a tip that follows the pointer (a gesture readout) sits from the pointer.
    pub pointer_tip: PointerTipOffset,
    /// The windows a dock floats its panels in.
    pub float: FloatSizes,
    /// The app's windows.
    pub window: WindowSizes,
    /// The panes a dock splits its area into.
    pub pane: PaneSizes,
    /// The docks' columns.
    pub dock: DockColumnSizes,
    /// What a drop shows where it would land.
    pub drop: DropSizes,
    /// A fader's track.
    pub fader: FaderSizes,
    /// Dialogs: their content width and their buttons.
    pub dialog: DialogSizes,
    /// A command palette's box.
    pub palette: PaletteSizes,
    /// Full-window pages.
    pub page: PageSizes,
    /// The small labels a canvas draws on its marks: a smart guide's distance.
    pub tag: TagSizes,
    /// The cards that stand over the content at a corner: toasts and a job strip.
    pub card: CardSizes,
}

/// The cards that stand over the content at a corner (a toast stack, a job strip), one width for all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CardSizes {
    /// The width of a card, padding included, where the room allows.
    pub width: f32,
}

/// The small labels a canvas draws on its marks (a smart guide's distance), constant on screen at every zoom.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TagSizes {
    /// The text size in points; it follows the text size setting as the type roles do.
    pub text: f32,
    /// The side of the square left out of each corner of the label's square fill, in whole physical pixels at every
    /// display scale: 0 leaves the corners whole.
    pub notch: f32,
    /// From the label's left edge to its text.
    pub pad_start: f32,
    /// From the label's text to its right edge.
    pub pad_end: f32,
}

impl TagSizes {
    /// The text size multiplied by `factor` and rounded to `step` points, as the type roles are.
    pub(crate) fn text_scaled(self, factor: f32, step: f32) -> TagSizes {
        TagSizes { text: (self.text * factor / step).round() * step, ..self }
    }
}

/// The sizes of a full-window page (a start page), in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageSizes {
    /// The widest a page's centred column of content grows; a narrower room keeps the page's margin at each side.
    pub column: f32,
    /// The room above and below a page's centred column.
    pub margin: f32,
    /// The height of a page's call to action (`ControlPlace::CallToAction`).
    pub action: f32,
    /// The height of a page's New and Open (`ControlPlace::PageAction`). An app that sets `size.button` and not this
    /// keeps them a push button high.
    pub button: f32,
    /// The least room at each side of a page action's label; 0 keeps a push button's.
    pub button_side: f32,
    /// A page's rhythm, each following the gap it stands in for unless an app sets it (`Gap::Page*`).
    pub gap: PageGaps,
    /// The least height of a page's link row; 0 keeps a link its text's height.
    pub link: f32,
}

/// The gaps of a full-window page's column, in logical pixels (`Gap::PageTitle` and its siblings). The size sets give
/// each the value of the gap it follows, so a page keeps that rhythm unless an app sets its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageGaps {
    /// Between the title and the subtitle (follows `space.gap.tight`).
    pub title: f32,
    /// Between the title and subtitle and New and Open under them (follows `space.gap.section`).
    pub lead: f32,
    /// Between New and Open (follows `space.gap.stack`).
    pub actions: f32,
    /// Between the column's sections (follows `space.gap.section`).
    pub section: f32,
    /// Between a section's heading and its body (follows `space.gap.stack`).
    pub heading: f32,
    /// Between the links (follows `space.gap.stack`).
    pub link: f32,
}

/// The sizes of the panes of a dock's split, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaneSizes {
    /// The least extent of a pane along a split, of a dock, and of an edge pane its grip is dragged to: a floor
    /// beneath the panels' own limits, not a width their content is laid out to fit. A task pane's least body width
    /// is its own (`PaneSpec::limits`), from its content.
    pub least: f32,
    /// The gap between two docked panes, and between a dock and its neighbour, where the window's background shows
    /// (follows `space.gap.tight`).
    pub gap: f32,
}

/// The sizes of a dock's columns, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DockColumnSizes {
    /// The width an expanded column has until the user resizes it.
    pub column: f32,
}

/// The sizes of what a drop shows where it would land, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DropSizes {
    /// The width of the ghost box a drop of items whose length is not known yet (files from outside) shows at its
    /// insertion point; the box's label elides inside it.
    pub ghost: f32,
}

/// The sizes of a fader, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FaderSizes {
    /// The least length of a fader's track: a mixer strip keeps its fader at least this long, and a room too short for
    /// it scrolls rather than cutting the strip (follows `size.control.md`).
    pub least: f32,
}

/// The sizes of a command palette, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaletteSizes {
    /// The width of the palette's box: it keeps one width while its results change instead of following its widest
    /// row.
    pub width: f32,
}

/// The sizes of a dialog, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DialogSizes {
    /// The least width of a dialog's content: a dialog of a few short fields opens this wide.
    pub least: f32,
    /// The least width of the content of a dialog whose body is a list the user picks from (a preset manager), so the
    /// dialog keeps one width while a search or filter changes the rows it shows. An app that sets `least` and not
    /// this keeps its list dialogs as wide as its others.
    pub list: f32,
    /// The least width of the content of a dialog whose body is a table of several columns (a relink dialog's missing
    /// files), so its columns and the option rows under them read on the lines the app laid them out on instead of
    /// following the table's natural width. An app that sets `least` and not this keeps its table dialogs as wide as
    /// its others.
    pub table: f32,
    /// The line length a dialog's paragraphs wrap at; content wider than it widens the dialog.
    pub wrap: f32,
    /// The least room a preferences page lays its groups out in two columns in (`PageArrangement::Two`); a narrower
    /// room stacks them.
    pub columns: f32,
    /// The least width of a wide dialog (an About dialog whose tabs hold credit tables). Its own size, not one made
    /// from the paragraph line: an app that shortens its paragraphs keeps its wide dialogs wide.
    pub wide: f32,
    /// The line length of a message prompt's sentences: its own size, so an app whose form dialogs wrap short
    /// paragraphs keeps a message's sentence on one line.
    pub message: f32,
    /// The least width of a footer button.
    pub button: f32,
    /// The height of a footer button. An app that sets `size.button` and not this keeps its footer buttons a push
    /// button high.
    pub button_height: f32,
    /// The height of a message box's answers (`ThemeScope::message_box`). An app that sets `size.dialog.button_height`
    /// and not this keeps its message boxes' answers that high.
    pub message_button: f32,
    /// The least width of a button in a column beside the body.
    pub side_button: f32,
    /// The side of the large icon beside a message prompt's sentences (a message box's warning).
    pub message_icon: f32,
}

/// The sizes of a floating dock window, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloatSizes {
    /// The width a floating dock window opens at.
    pub width: f32,
    /// The height a floating dock window opens at.
    pub height: f32,
}

/// The sizes of the app's windows, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowSizes {
    /// The offset between cascaded windows (document windows and floating dock windows), along both axes.
    pub cascade: f32,
}

/// The offset of a pointer-following tip from the pointer, toward the reading end and down, and the gap of one placed at
/// a corner of the pointer, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerTipOffset {
    /// Toward the reading end.
    pub x: f32,
    /// Down.
    pub y: f32,
    /// From the pointer to a readout placed at one of its corners (above or below, to the left or the right), across
    /// and up or down alike.
    pub corner: f32,
}

/// Lengths of controls that stretch along one axis, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LengthSizes {
    /// The width of a text or value field, one per control size: a field in a small options bar is narrower than one
    /// in a dialog.
    pub field: ControlSizes,
    /// The length of a value track (a slider, a range slider, a thumb row).
    pub track: f32,
    /// The width of a short field, such as a number beside a slider.
    pub short: f32,
    /// The width of a number field over a slider, one per control size.
    pub number: ControlSizes,
    /// The width of a mixer's channel strip.
    pub strip: f32,
    /// The width of a mixer desk's narrow channel strip.
    pub strip_narrow: f32,
    /// The width of a mixer desk's wide channel strip.
    pub strip_wide: f32,
    /// The width of a mixer desk's large channel strip.
    pub strip_large: f32,
    /// The width of the master's strip beside narrow strips.
    pub strip_master_narrow: f32,
    /// The width of the master's strip beside wide strips.
    pub strip_master_wide: f32,
    /// The width of the master's strip beside large strips.
    pub strip_master_large: f32,
    /// The longest run of a channel strip's name turned to read upward, before it elides.
    pub strip_name: f32,
}

impl LengthSizes {
    /// The field widths multiplied by `factor` and rounded to whole pixels: a field holds a number of characters, so
    /// its width follows the text size. The track holds no text and keeps its length.
    pub(crate) fn text_scaled(self, factor: f32) -> LengthSizes {
        let round = |v: f32| (v * factor).round();
        let sizes = |c: ControlSizes| ControlSizes { sm: round(c.sm), md: round(c.md) };
        LengthSizes { field: sizes(self.field), short: round(self.short), number: sizes(self.number), ..self }
    }
}

/// Row heights other than a control's, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowSizes {
    /// The height of a row that shows text only: one body line and `space.gap.tight`. Read-only display tables (a
    /// metadata table) take it; rows the user picks from stay a control high.
    pub text: f32,
    /// The height of a menu's row. An app that sets `size.control.md` and not this keeps its menu rows a control high.
    pub menu: f32,
    /// The height of a row the user picks from in a list, tree or table at the medium control size. An app that sets
    /// `size.control.md` and not this keeps its rows a control high.
    pub item: f32,
    /// The height of a row of a tree at the medium control size; a plain list's and a table's rows keep `item`. An app
    /// that sets `item` and not this keeps its tree rows as high as its table rows.
    pub tree: f32,
}

/// Thicknesses of gradient ramps, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RampSizes {
    /// A colour band: a ramp drawn as a bar of its own (the output bar of a levels editor, a gradient's thumb row) or
    /// as the face of a triangle-pointer channel slider (the Color panel's channels).
    pub bar: f32,
    /// A gradient drawn as the groove of a value track (a faced slider: hue/saturation, levels, adjustment sliders,
    /// blend-if) and the span a gradient's thumb row draws between two thumbs.
    pub groove: f32,
}

/// Plot sizes, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlotSizes {
    /// Least width.
    pub width: f32,
    /// Least height.
    pub height: f32,
    /// The height of a plot that is an editor's main surface, whose points the user drags (a parametric
    /// equaliser's response). An app that sets `height` and not this keeps its editor plots as tall as its others.
    pub editor: f32,
    /// The greatest height of a plot that grows with the width it is given (a curve as wide as its panel).
    pub grown: f32,
    /// The height of a level lane docked under a note grid (a piano roll's velocity lane).
    pub lane: f32,
    /// The height of a note grid's key row (a piano roll's) unless its host zooms the rows.
    pub key_row: f32,
    /// The least height a note grid's zoom gives its key rows.
    pub key_row_least: f32,
    /// The greatest height a note grid's zoom gives its key rows.
    pub key_row_most: f32,
}

/// How tall a plot is, in control heights: the one plot-height measure, so a histogram and a property row's graph
/// scale with the control height together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlotHeight {
    /// Four control heights: a plot that stands alone, and a property row's value graph.
    #[default]
    Standard,
    /// Two control heights: the plots of an arrangement of several, such as All Channels, and a property row's speed
    /// graph, which reads one curve against zero.
    Short,
    /// The room the parent gives, at least a short plot: Levels and Threshold.
    Fill,
}

impl PlotHeight {
    /// The plot's height (the least, for [`PlotHeight::Fill`]) in control heights.
    #[must_use]
    pub const fn controls(self) -> f32 {
        match self {
            Self::Standard => 4.0,
            Self::Short | Self::Fill => 2.0,
        }
    }
}

/// Canvas drag handle sizes, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HandleSizes {
    /// Small handle: side or diameter.
    pub sm: f32,
    /// Standard handle: side or diameter.
    pub md: f32,
    /// The radius of the ring a pin's fixed rotation is set on.
    pub ring: f32,
}

/// Pointer tolerances, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HitSizes {
    /// How far a press may move and still be a click.
    pub slop: f32,
    /// The least hit size of a part, in logical pixels; a thin handle or line is padded to it.
    pub target: f32,
    /// The least press side of a small marker or grip (a ruler's indent marker, tab stop or row grip), centred on it,
    /// even where the drawn mark is smaller: WCAG 2.5.8's 24 px.
    pub grab: f32,
    /// The band inside the edge of a canvas's view in which a tool that autoscrolls on hover (a Polygonal Lasso's
    /// rubber band) scrolls the view.
    pub edge: f32,
}

/// Line widths, dash lengths and gaps in points, and the icon line as a share of the icon side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StrokeTokens {
    /// Hairline.
    pub thin: f32,
    /// Standard line.
    pub medium: f32,
    /// Heavy line.
    pub thick: f32,
    /// Heaviest line: an arc or indicator that must read at a glance.
    pub heavy: f32,
    /// The keyboard focus ring.
    pub focus: f32,
    /// Length of a dash.
    pub dash: f32,
    /// Gap between dashes.
    pub dash_gap: f32,
    /// The part of a stroke-set icon's line that grows with the icon, as a share of its side.
    pub icon: f32,
    /// The part of a stroke-set icon's line that doesn't grow with the icon, in points. The line is `icon_base` plus
    /// `icon` of the side: a large icon's line grows more slowly than the icon, so it stays near the weight of the text
    /// beside it instead of outweighing it, and a small icon's line stays near the label's stems.
    pub icon_base: f32,
}

/// Thumbnail sides, in logical pixels, for the three user settings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThumbSizes {
    /// Small.
    pub sm: f32,
    /// Medium.
    pub md: f32,
    /// Large.
    pub lg: f32,
    /// The picture side of a tile card at zoom 1: the cards of a tile grid.
    pub card: f32,
    /// The height of a brush preview band across a panel's width: the one height of that role.
    pub band: f32,
    /// The samples of a thumbnail size choice in a panel's options dialog (Layers, Channels, Paths).
    pub sample: ThumbSamples,
    /// The boxes a fitted thumbnail's picture keeps its own shape in (a Layers panel's layer pictures).
    pub fit: ThumbFits,
}

/// The square boxes a fitted thumbnail's picture fits into at the three thumbnail settings, in logical pixels, inside
/// the thumbnail's frame: the picture's longer side is the box's side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThumbFits {
    /// The box of the small size.
    pub sm: f32,
    /// The box of the medium size.
    pub md: f32,
    /// The box of the large size.
    pub lg: f32,
}

/// The sample pictures beside the three thumbnail size choices of a panel's options dialog, in logical pixels: larger
/// than the panel's own thumbnails, so the three read apart at a glance.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThumbSamples {
    /// The sample of the small size.
    pub sm: f32,
    /// The sample of the medium size.
    pub md: f32,
    /// The sample of the large size.
    pub lg: f32,
}
