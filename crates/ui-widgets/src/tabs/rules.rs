//! The pure rules of a tab strip: what each kind of strip does, and which side a tab's close button is on.

use craft_behavior::fit::{TabFit, fit, fit_whole};
use craft_host::target::Os;

/// The look of document tabs ([`TabKind::Document`]) app-wide. An app sets it once at its root (`RootEnv::values`);
/// the strip and its tabs read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DocumentTabLook {
    /// Whole titles side by side, a `*` after a modified tab's text.
    #[default]
    Whole,
    /// PdfCraft's tabs: they shrink before they overflow (a name at most 22 digits wide, at its least a readable
    /// prefix), stand the inline gap apart, and a modified tab shows the marker dot in place of the `*`.
    Shrinking,
    /// VectorCraft's tabs: whole titles as [`Whole`](Self::Whole), the title and its `*` in the label's semibold face,
    /// or in the tab-title family's condensed face (`craft_theme::TypeRole::TabTitle`) where the app's font stack has it
    /// and the app's [`TabTitleWidth`] is `Condensed`. The selected tab carries an accent bar along its top edge, and an inactive tab under the pointer takes the hover
    /// fill rather than the selected tab's.
    Semibold,
    /// FilmCraft's tabs: whole titles as [`Whole`](Self::Whole), on the strip's own surface with no fill and no
    /// divider, the shown tab's label in the text colour and underlined, a tab under the pointer in the text colour,
    /// as a panel tab in [`PanelTabLook::Underline`] is.
    Underline,
    /// PhotoCraft's tabs: [`Whole`](Self::Whole)'s look, with tabs that shrink before they overflow. Whole titles while
    /// they fit; short of room the widest tabs shrink first, the shown tab keeping its width, each title cut at its
    /// end with an ellipsis, so the name before its view (" @ 50% (Layer 1, RGB/8)") stays longest, and a modified
    /// tab's `*` stays after the cut title. A tab shrinks no further than its title's first letters and the ellipsis;
    /// then the last tabs go to the overflow menu, and the first of them peeks out between the shown tabs and the
    /// overflow button, cut off, as a sign that more tabs are there: a click on it shows it, as a pick from the menu
    /// does.
    Fitting,
}

/// The height of standard-size document tabs app-wide. An app sets it at its root (`RootEnv::values`).
/// Large document tabs and other tab kinds keep their own sizes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DocumentTabHeight {
    /// The theme's document tab height.
    #[default]
    Standard,
    /// Targets one tight gap shorter than Standard while keeping room for the text, close icon and underline.
    /// Large interface text can require the standard height or more.
    Compact,
}

impl DocumentTabHeight {
    /// The standard-size tab height for this theme and document tab look.
    pub fn resolve(self, tokens: &crate::style::UiTokens, look: DocumentTabLook) -> f32 {
        match self {
            Self::Standard => tokens.size.bar.tab,
            Self::Compact => {
                let underline_gap = if look == DocumentTabLook::Underline { 2.0 * tokens.space.gap.tight } else { 0.0 };
                let title_height = tokens.typography.label.line_height + tokens.stroke.thick + underline_gap;
                let text_height = title_height.max(tokens.typography.caption.line_height);
                (tokens.size.bar.tab - tokens.space.gap.tight).max(tokens.size.icon.md).max(text_height)
            }
        }
    }
}

/// The face of a document tab's title under [`DocumentTabLook::Semibold`] app-wide. An app sets it at its
/// root (`RootEnv::values`), for example from a user preference; the tabs read it from the env. The other
/// looks are unaffected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TabTitleWidth {
    /// The tab-title family's condensed face (`craft_theme::TypeRole::TabTitle`) where the app's font stack has it.
    #[default]
    Condensed,
    /// The label's semibold face at the label's size (`craft_theme::TypeRole::Label`), as where the stack has no
    /// tab-title family.
    Regular,
}

/// The kind of tab that shows a dialog's row of categories app-wide (a tabbed form dialog's pages). An app sets it
/// once at its root (`RootEnv::values`); the dialog reads it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialogTabLook {
    /// Text tabs ([`TabKind::Text`]): the shown tab's label in the text colour and underlined.
    #[default]
    Text,
    /// Filled tabs ([`TabKind::Filled`]): the shown tab on the chosen option's fill, apart from the app's underlined panel
    /// tabs, over a rule across the dialog that parts them from the shown tab's rows. FilmCraft's.
    Filled,
}

impl DialogTabLook {
    /// Whether a rule across the dialog parts the strip from the shown tab's rows.
    pub fn rule_under(self) -> bool {
        matches!(self, Self::Filled)
    }

    /// The kind of strip a dialog's categories show in.
    pub fn kind(self) -> TabKind {
        match self {
            Self::Text => TabKind::Text,
            Self::Filled => TabKind::Filled,
        }
    }
}

/// The look of text tabs ([`TabKind::Text`]). An app sets it at its root (`RootEnv::values`) for every strip, or around
/// the strips that take it (`with_env`); the tabs read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TextTabLook {
    /// The selected tab's label in the text colour, over an underline in the same colour.
    #[default]
    Plain,
    /// PdfCraft's mode bar, and FilmCraft's Essential Graphics strip: the selected tab's label semibold in the text
    /// colour, over an underline in the accent colour; the other labels regular and muted. Weight, brightness and the
    /// underline each mark the selection, so colour is never the only signal. Every tab measures at the semibold
    /// weight, so selecting one does not move its neighbours. A tab with its own `text_role` keeps that role.
    Accent,
    /// FilmCraft's Text panel strip: the selected tab's label semibold in the text colour, over an underline in the
    /// same colour; the other labels regular and muted. Weight, brightness and the underline each mark the selection.
    /// Every tab measures at the semibold weight, as under [`Accent`](Self::Accent). A tab with its own `text_role`
    /// keeps that role.
    Strong,
    /// FilmCraft's mode tabs in its header: the plain look's labels and underline, the other labels in the faint ink,
    /// a step dimmer than the muted one, and in the text colour under the pointer, so the underline marks the shown
    /// tab and the pointer lights the one it would pick.
    Faint,
}

impl TextTabLook {
    /// Whether the selected label is semibold, every tab measured at that weight.
    pub fn semibold_shown(self) -> bool {
        matches!(self, Self::Accent | Self::Strong)
    }
}

/// The height of text tabs ([`TabKind::Text`]). An app sets it around the strips that take it (`with_env`); the tabs read
/// it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TextTabHeight {
    /// The label's line with the underline right under it.
    #[default]
    Line,
    /// A control and one regular pad: a row of tabs of its own. The label stands in the middle, and the underline lies
    /// on the tab's bottom edge, under the label and the detail, where it meets a rule under the row.
    Row,
    /// A control with a regular pad above and below it, as a toolbar beside the tabs: the label and the underline lie as
    /// in [`Row`](Self::Row).
    Toolbar,
}

impl TextTabHeight {
    /// The height of a tab whose label line with its underline is `line` high, beside controls `control` high.
    pub(crate) fn resolve(self, tokens: &crate::style::UiTokens, control: f32, line: f32) -> f32 {
        let pad = tokens.space.pad.regular;
        match self {
            Self::Line => line,
            Self::Row => line.max(control + pad),
            Self::Toolbar => line.max(control + 2.0 * pad),
        }
    }
}

/// The look of a tab's close button app-wide. An app sets it once at its root (`RootEnv::values`); the default is
/// `Button`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TabCloseLook {
    /// An icon button as tall as the tab's content, which the pointer fills.
    #[default]
    Button,
    /// The × alone, a small icon (`size.icon.sm`) in the muted ink that turns to the text colour under the pointer, with
    /// no fill; it takes clicks in a square of the button's width. Production VectorCraft's.
    Glyph,
}

/// The look of panel tabs ([`TabKind::Panel`]): a strip's choice ([`TabStrip::panel_look`](super::TabStrip)), which a
/// dock makes for its groups' tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum PanelTabLook {
    /// The shown tab on the panel surface, square and as tall as the strip.
    #[default]
    Plain,
    /// VectorCraft's tabs: the shown tab on a filled pill (`surface.control` with `shape.radius.control` corners), a
    /// small control high in the middle of the strip; a tab under the pointer shows the pill too. A dock group's panel
    /// menu button stands in the strip's middle with them.
    Pill,
    /// Pill's surfaces, shapes, strip and menu button, with the tab label set in `TypeRole::SectionCaption`: upper case
    /// at the caption size.
    PillCaption,
    /// VectorCraft 0.24's tabs: the shown tab a square `surface.control` block as tall as the strip, a tab under the
    /// pointer `state.hover`. A dock group's strip lies on `surface.canvas`, and its panel menu button stands in the
    /// strip's middle. Short of room, a cut label ends in an ellipsis, and the tabs shrink down to their first three
    /// letters and the ellipsis.
    Block,
    /// FilmCraft's tabs: labels on the panel surface with no fill, the shown tab's label in the text colour and
    /// underlined, as a text tab's is. A dock group's strip lies on `surface.panel`, and its panel menu button stands
    /// in the strip's middle. Short of room, every tab shrinks, the shown one too, and a cut label ends in an ellipsis.
    Underline,
}

impl PanelTabLook {
    /// Whether a label too long for its tab is clipped at the tab's edge, where the tab shrinks to its first letters,
    /// instead of ending in an ellipsis: every look but [`Block`](Self::Block) and [`Underline`](Self::Underline).
    pub fn clips_label(self) -> bool {
        !matches!(self, Self::Block | Self::Underline)
    }

    /// Whether a tab shrunk to its least letters keeps room for an ellipsis after them: under
    /// [`Underline`](Self::Underline) and [`Block`](Self::Block), which end a cut label in one, so the least width
    /// still shows [`least_letters`](Self::least_letters) letters and the ellipsis does not take one of them.
    pub fn least_ellipsis(self) -> bool {
        matches!(self, Self::Underline | Self::Block)
    }

    /// Whether the shown tab keeps its whole title while the other tabs shrink: every look but
    /// [`Underline`](Self::Underline), whose shown tab shrinks with the rest.
    pub fn keeps_shown_width(self) -> bool {
        self != Self::Underline
    }

    /// How many of a title's first letters a tab shrunk to its least still shows: two under
    /// [`Underline`](Self::Underline), whose crowded tabs share the strip down to about two letters and the ellipsis
    /// ("Me…") as FilmCraft's did, three under every other look.
    pub fn least_letters(self) -> usize {
        if self == Self::Underline { 2 } else { 3 }
    }
}

/// The kind of a strip. It sets the defaults below; the host picks one per strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TabKind {
    /// Document tabs: whole titles, a close button on every closable tab, every document in the overflow menu. An app
    /// may give them PdfCraft's look ([`DocumentTabLook::Shrinking`]) or tabs that shrink before they overflow
    /// ([`DocumentTabLook::Fitting`]).
    #[default]
    Document,
    /// Panel tabs: tabs shrink to their first letters before they overflow, only the hidden tabs in the overflow menu,
    /// and a close button only on the tabs the host makes closable (`Tab::closable`, `TabStrip::can_close`).
    Panel,
    /// Text tabs: only the labels, the selected one in the text colour and the others dimmed, no tab surface,
    /// divider or close button. Whole titles, every tab in the overflow menu (a row of categories in a dialog).
    Text,
    /// Ribbon tabs: label-only tabs, the shown tab in semibold, one sliding accent underline. Whole titles, overflow
    /// at the end of the strip.
    Ribbon,
    /// Filled tabs: the labels as text tabs show them, a small control high, the shown one on the fill of the app's
    /// chosen option (`list::ChosenOption`) and a tab under the pointer on the hover tint, with no divider
    /// or close button. Whole titles, every tab in the overflow menu: a dialog's row of categories where the app asks
    /// for it (`DialogTabLook::Filled`).
    Filled,
    /// Icon tabs: each tab shows its icon alone on a tool-button-square face, the label being its accessible name and
    /// tooltip. The tabs share the strip in equal pitches, each capped at the face plus the tight gap; the shown tab
    /// carries the selection edge. No overflow, close button or divider.
    Icon,
}

/// How tab widths are fitted to the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FitMode {
    /// Whole widths; only an active tab wider than the strip is cut.
    Whole,
    /// The widest tabs shrink to the minimum width, then the rest overflow. With `keep_selected` the selected tab is
    /// not among the tabs that shrink, and the overflow takes the last tabs first.
    #[non_exhaustive]
    Shrink {
        /// Whether the selected tab keeps its natural width.
        keep_selected: bool,
    },
}

impl FitMode {
    /// Fits tabs of the `natural` widths into `available`, keeping the `selected` tab. Whole widths give the tabs
    /// marked in `kept` the room before the other tabs (`fit_whole`); shrinking tabs have no kept tabs. `minimum` is
    /// the narrowest a shrinking tab becomes and `overflow` the width of the overflow button.
    pub fn fit(self, natural: &[f32], selected: usize, kept: &[bool], available: f32, minimum: f32, overflow: f32) -> TabFit {
        match self {
            FitMode::Whole => fit_whole(natural, selected, kept, available, overflow),
            FitMode::Shrink { keep_selected } => fit(natural, selected, available, minimum, overflow, keep_selected),
        }
    }
}

/// The room after each label in a strip of text tabs ([`TabKind::Text`]): a strip's choice
/// ([`TabStrip::spacing`](super::TabStrip)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum TabSpacing {
    /// The section gap after each label (`space.gap.section`), more on a large strip.
    #[default]
    Standard,
    /// The wide-tab gap after each label (`space.gap.wide_tab`), the underline running on into it: FilmCraft's Text
    /// panel and Essential Graphics strips.
    Wide,
}

/// The width of each tab in a strip of text tabs ([`TabKind::Text`]): a strip's choice
/// ([`TabStrip::width`](super::TabStrip)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum TabWidth {
    /// Each tab as wide as its label and the room after it.
    #[default]
    Natural,
    /// Every tab as wide as the widest, its label centred with a segment's pad on each side and the shown tab's
    /// underline across the whole tab; the tabs a roomy pad apart and the first set in by a regular pad from the
    /// strip's start: FilmCraft's Essential Graphics Browse and Edit. The underline's colour and the shown label's
    /// weight come from the app's [`TextTabLook`], as on every text tab.
    Even,
    /// Every tab takes an equal share of the strip's whole width, its label centred with a segment's pad on each side,
    /// the room between labels inside the shares; where a label does not fit its share the strip falls back to
    /// [`Even`](Self::Even)'s widths and gaps.
    Fill,
}

/// Which edge of the strip its shown tabs pack against when they leave room over. The fit and the overflow menu are the
/// same either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TabAlign {
    /// From the reading start.
    #[default]
    Start,
    /// Against the reading end, the overflow button and end items after them: FilmCraft's sequence tabs at the
    /// Timeline header's end.
    End,
}

/// Where the overflow button sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverflowPlace {
    /// Pinned to the reading end of the tab area.
    StripEnd,
    /// Right after the last shown tab.
    AfterTabs,
}

/// Which tabs the overflow menu lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverflowMenu {
    /// Every tab, the active one checked.
    AllTabs,
    /// The hidden tabs only.
    HiddenOnly,
}

impl TabKind {
    /// How tab widths are fitted: whole titles for document, text and ribbon tabs, shrinking for panel tabs. Icon tabs
    /// answer whole, though their strip shares its room in equal pitches and never consults this.
    pub fn fit_mode(self) -> FitMode {
        match self {
            Self::Document | Self::Text | Self::Ribbon | Self::Filled | Self::Icon => FitMode::Whole,
            Self::Panel => FitMode::Shrink { keep_selected: self.keeps_active_width() },
        }
    }

    /// How tab widths are fitted under the app's document tab look: [`DocumentTabLook::Shrinking`] shrinks document
    /// tabs as panel tabs do, [`DocumentTabLook::Fitting`] shrinks them around the shown tab, which keeps its width;
    /// every other kind and look is [`TabKind::fit_mode`].
    pub fn fit_mode_in(self, look: DocumentTabLook) -> FitMode {
        if self.shrinks_in(look) {
            FitMode::Shrink { keep_selected: self.keeps_active_width() }
        } else if self.peeks_in(look) {
            FitMode::Shrink { keep_selected: true }
        } else {
            self.fit_mode()
        }
    }

    /// Whether these are document tabs under [`DocumentTabLook::Fitting`]: overflowing, the first hidden tab peeks out
    /// before the overflow button.
    pub fn peeks_in(self, look: DocumentTabLook) -> bool {
        self == Self::Document && look == DocumentTabLook::Fitting
    }

    /// How tab widths are fitted under the app's document tab look and the strip's panel tab look: panel tabs in a
    /// look that does not keep the shown tab's width ([`PanelTabLook::keeps_shown_width`]) shrink it with the rest;
    /// every other kind and look is [`TabKind::fit_mode_in`].
    pub fn fit_mode_for(self, look: DocumentTabLook, panel: PanelTabLook) -> FitMode {
        match self.fit_mode_in(look) {
            FitMode::Shrink { keep_selected } if self == Self::Panel => FitMode::Shrink { keep_selected: keep_selected && panel.keeps_shown_width() },
            mode => mode,
        }
    }

    /// Whether these are document tabs under [`DocumentTabLook::Shrinking`].
    pub fn shrinks_in(self, look: DocumentTabLook) -> bool {
        self == Self::Document && look == DocumentTabLook::Shrinking
    }

    /// Whether the shown tab keeps its whole title while the other tabs shrink: panel tabs.
    pub fn keeps_active_width(self) -> bool {
        self == Self::Panel
    }

    /// Where the overflow button sits: at the strip's end for document and text tabs, after the last tab for panel
    /// tabs.
    pub fn overflow_place(self) -> OverflowPlace {
        match self {
            // Icon tabs never overflow (their pitch shrinks instead); the arm keeps the answer total.
            Self::Document | Self::Text | Self::Ribbon | Self::Filled | Self::Icon => OverflowPlace::StripEnd,
            Self::Panel => OverflowPlace::AfterTabs,
        }
    }

    /// Which tabs the overflow menu lists: every tab for document and text tabs, the hidden ones for panel tabs.
    pub fn overflow_menu(self) -> OverflowMenu {
        match self {
            Self::Document | Self::Text | Self::Ribbon | Self::Filled | Self::Icon => OverflowMenu::AllTabs,
            Self::Panel => OverflowMenu::HiddenOnly,
        }
    }

    /// Whether a tab closes unless the host says otherwise (`Tab::closable`, `TabStrip::can_close`): document tabs.
    pub fn closes_by_default(self) -> bool {
        self == Self::Document
    }

    /// Whether closable tabs show a close button on the tab: document and panel tabs.
    pub fn shows_close(self) -> bool {
        matches!(self, Self::Document | Self::Panel)
    }

    /// Whether a tab's close button gives way before the first letters of its title (panel tabs): the least a tab
    /// takes is its letters without the button, and it shows the button only when its rect holds both. A tab without
    /// it still closes on a middle click and from the panel menu.
    pub fn close_gives_way(self) -> bool {
        self == Self::Panel
    }

    /// Whether tabs draw only their label, with no surface, indicator or strip fill: text and ribbon tabs.
    pub fn text_only(self) -> bool {
        matches!(self, Self::Text | Self::Ribbon)
    }

    /// Whether the shown tab is marked by one accent underline that slides to the newly shown tab (ribbon tabs).
    pub fn slides_underline(self) -> bool {
        self == Self::Ribbon
    }

    /// Whether a middle click closes a closable tab: document and panel tabs.
    pub fn middle_click_closes(self) -> bool {
        matches!(self, Self::Document | Self::Panel)
    }

    /// Whether only a primary press shows a tab: a secondary click on a document tab opens its menu and a middle click
    /// closes it, and neither shows it.
    pub const fn primary_shows(self) -> bool {
        matches!(self, Self::Document)
    }

    /// Whether a drag resting over an unselected tab selects it.
    pub const fn selects_under_drag(self) -> bool {
        matches!(self, Self::Document)
    }

    /// Whether tabs draw a divider at their trailing edge, in every theme and density.
    pub fn trailing_divider(self) -> bool {
        self == Self::Document
    }
}

/// The physical side of a tab its close button is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseSide {
    /// The left side.
    Left,
    /// The right side.
    Right,
}

/// The side of the tab the close button is on: before the title on macOS, after it elsewhere, in reading order, so
/// a mirrored strip puts it on the other physical side.
pub fn close_side(os: Os, rtl: bool) -> CloseSide {
    let before_title = os == Os::Mac;
    if before_title != rtl { CloseSide::Left } else { CloseSide::Right }
}
