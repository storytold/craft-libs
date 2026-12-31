//! A monitor's transport bar and the compact media controls.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::fit::{FitItem, FitKeep, fit_items};
use craft_behavior::{EditEvents, IconId, Metrics, NavShape, PartKey, Proposal, Roving, Sense};
use craft_theme::variant::Tone;
use craft_ui::bars::{Bar, BarBackgroundPress, BarKind, BarLook, BarWords};
use craft_ui::buttons::{ActiveLook, Button, IconButton, SwitchMeaning, ToggleButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Access, Common, Component, Cx, MeasureCx, OverlayUi, Overlays as _, PaintUi, PartsCx, Role, Styled as _, WordSetCx as _};
use craft_ui::contract::{Bind, BodyCx, Held, NoValue, Outcome, PadEdges, Pattern, PopupKind, Props, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::{Divider, Text};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::Stack;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::primitives::{HAlign, PaintShape, TextRun};
use craft_ui::runtime::access::{Name, part_key};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::TypeRole;
use craft_ui::style::{ComponentStyle, GlyphRole, Stateful, States, StyleColor, StyleCx, UiTokens};
use craft_ui::value_drag::Slider;
use egui::{CornerRadius, Rect, Response, Ui, Vec2, pos2};
use std::cell::RefCell;

/// How far the arrows and the seek keys move the position, in seconds.
const NUDGE: f64 = 0.25;

craft_ui::words! {
    /// The buttons' tooltips and names, English by default (FilmCraft's, with Premiere's keys).
    #[non_exhaustive]
    pub struct TransportWords {
        add_marker: "transport.addMarker" = "Add Marker (M)";
        mark_in: "transport.markIn" = "Mark In (I)";
        mark_out: "transport.markOut" = "Mark Out (O)";
        go_to_in: "transport.goToIn" = "Go to In (Shift+I)";
        step_back: "transport.stepBack" = "Step Back 1 Frame (Left)";
        play_stop: "transport.playStop" = "Play-Stop Toggle (Space)";
        step_forward: "transport.stepForward" = "Step Forward 1 Frame (Right)";
        go_to_out: "transport.goToOut" = "Go to Out (Shift+O)";
        insert: "transport.insert" = "Insert (,)";
        overwrite: "transport.overwrite" = "Overwrite (.)";
        lift: "transport.lift" = "Lift (;)";
        extract: "transport.extract" = "Extract (')";
        export_frame: "transport.exportFrame" = "Export Frame";
        loop_playback: "transport.loop" = "Loop";
        button_editor: "transport.buttonEditor" = "Button Editor";
        reset: "transport.reset" = "Reset";
        play_pause_media: "transport.playPauseMedia" = "Play or pause media";
        back_quarter: "transport.backQuarter" = "Back 0.25 seconds";
        forward_quarter: "transport.forwardQuarter" = "Forward 0.25 seconds";
        seek: "transport.seek" = "Seek";
        toolbar: "transport.toolbar" = "Transport";
        media_controls: "transport.mediaControls" = "Media controls";
        record: "transport.record" = "Record";
        mode: "transport.mode" = "Pattern / song mode";
        pattern: "transport.pattern" = "PAT";
        song: "transport.song" = "SONG";
        stop: "transport.stop" = "Stop";

        mode_pattern: "transport.modePattern" = "Pattern";
        mode_song: "transport.modeSong" = "Song";
    }
}

/// A transport button. The app's own buttons (Toggle Proxies, a camera angle) are `Custom` with an icon and a label
/// in the app's words.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransportButton {
    /// Add a marker at the playhead.
    AddMarker,
    /// Set the In mark at the playhead.
    MarkIn,
    /// Set the Out mark at the playhead.
    MarkOut,
    /// Move the playhead to the In mark.
    GoToIn,
    /// Step one frame back.
    StepBack,
    /// Shows Pause while playing.
    PlayStop,
    /// Step one frame forward.
    StepForward,
    /// Move the playhead to the Out mark.
    GoToOut,
    /// Insert the source into the sequence.
    Insert,
    /// Overwrite the sequence with the source.
    Overwrite,
    /// Lift the In to Out range, leaving a gap.
    Lift,
    /// Extract the In to Out range, closing the gap.
    Extract,
    /// Export the frame at the playhead.
    ExportFrame,
    /// A toggle; shown pressed while on.
    Loop,
    /// A toggle bound to the bar's `recording`; an icon-only filled circle.
    Record,
    /// The pattern/song switch of the [`TransportLook::Sequencer`] face: one click target that reports itself pressed
    /// and leaves the toggle to the host.
    Mode,
    /// A plain Stop button, never shown pressed; reports itself pressed.
    Stop,
    /// An app-defined button.
    #[non_exhaustive]
    Custom {
        /// The button's identity, to tell it from other custom buttons.
        id: String,
        /// The button's icon.
        icon: IconId,
        /// The tooltip and accessible name, in the app's words.
        label: String,
        /// Whether the button is a toggle, shown pressed while the bar's `toggled` lists it.
        toggle: bool,
    },
}

impl TransportButton {
    /// Premiere's Program monitor row; FilmCraft adds Toggle Proxies as a custom button before Loop.
    pub const PROGRAM: [TransportButton; 12] = [
        TransportButton::AddMarker,
        TransportButton::MarkIn,
        TransportButton::MarkOut,
        TransportButton::GoToIn,
        TransportButton::StepBack,
        TransportButton::PlayStop,
        TransportButton::StepForward,
        TransportButton::GoToOut,
        TransportButton::Lift,
        TransportButton::Extract,
        TransportButton::ExportFrame,
        TransportButton::Loop,
    ];

    /// Premiere's Source monitor row.
    pub const SOURCE: [TransportButton; 11] = [
        TransportButton::AddMarker,
        TransportButton::MarkIn,
        TransportButton::MarkOut,
        TransportButton::GoToIn,
        TransportButton::StepBack,
        TransportButton::PlayStop,
        TransportButton::StepForward,
        TransportButton::GoToOut,
        TransportButton::Insert,
        TransportButton::Overwrite,
        TransportButton::ExportFrame,
    ];

    /// An app-defined button `id` showing `icon`, named `label`.
    pub fn custom(id: impl Into<String>, icon: IconId, label: impl Into<String>) -> Self {
        TransportButton::Custom { id: id.into(), icon, label: label.into(), toggle: false }
    }

    /// An app-defined toggle `id` showing `icon`, named `label`.
    pub fn custom_toggle(id: impl Into<String>, icon: IconId, label: impl Into<String>) -> Self {
        TransportButton::Custom { id: id.into(), icon, label: label.into(), toggle: true }
    }

    /// The button's id: `addMarker`, `markIn`, `markOut`, `goToIn`, `stepBack`, `playStop`, `stepForward`, `goToOut`,
    /// `insert`, `overwrite`, `lift`, `extract`, `exportFrame`, `loop`, `record`, `mode`, `stop`, or a custom button's
    /// `id`.
    pub fn id(&self) -> &str {
        match self {
            Self::AddMarker => "addMarker",
            Self::MarkIn => "markIn",
            Self::MarkOut => "markOut",
            Self::GoToIn => "goToIn",
            Self::StepBack => "stepBack",
            Self::PlayStop => "playStop",
            Self::StepForward => "stepForward",
            Self::GoToOut => "goToOut",
            Self::Insert => "insert",
            Self::Overwrite => "overwrite",
            Self::Lift => "lift",
            Self::Extract => "extract",
            Self::ExportFrame => "exportFrame",
            Self::Loop => "loop",
            Self::Record => "record",
            Self::Mode => "mode",
            Self::Stop => "stop",
            Self::Custom { id, .. } => id,
        }
    }

    /// The button's icon in the standard look; Play shows as Pause while `playing`.
    pub fn icon(&self, playing: bool) -> IconId {
        self.icon_in(TransportLook::Standard, playing)
    }

    /// The button's icon in `look`; Play shows as Pause while `playing`, except in [`TransportLook::Sequencer`], where
    /// Play keeps its glyph and is lit instead.
    pub fn icon_in(&self, look: TransportLook, playing: bool) -> IconId {
        if look == TransportLook::Sequencer && *self == Self::PlayStop {
            return IconId::new("play_filled");
        }
        if look == TransportLook::Standard {
            return match self {
                Self::AddMarker => IconId::new("flag"),
                Self::MarkIn => IconId::new("mark_in"),
                Self::MarkOut => IconId::new("mark_out"),
                Self::GoToIn => IconId::new("chevrons_left"),
                Self::StepBack => IconId::new("step_back"),
                Self::PlayStop if playing => IconId::new("pause"),
                Self::PlayStop => IconId::new("play"),
                Self::StepForward => IconId::new("step_forward"),
                Self::GoToOut => IconId::new("chevrons_right"),
                Self::Insert => IconId::new("insert_clip"),
                Self::Overwrite => IconId::new("overwrite_clip"),
                Self::Lift => IconId::new("lift_clip"),
                Self::Extract => IconId::new("extract_clip"),
                Self::ExportFrame => IconId::new("image"),
                Self::Loop => IconId::new("refresh"),
                Self::Record => IconId::new("circle_filled"),
                Self::Mode => IconId::new("refresh"),
                Self::Stop => IconId::new("square"),
                Self::Custom { icon, .. } => icon.clone(),
            };
        }
        match self {
            Self::AddMarker => IconId::new("marker"),
            Self::MarkIn => IconId::new("mark_in_brace"),
            Self::MarkOut => IconId::new("mark_out_brace"),
            Self::GoToIn => IconId::new("go_to_in"),
            Self::StepBack => IconId::new("step_back_filled"),
            Self::PlayStop if playing => IconId::new("pause_filled"),
            Self::PlayStop => IconId::new("play_filled"),
            Self::StepForward => IconId::new("step_forward_filled"),
            Self::GoToOut => IconId::new("go_to_out"),
            Self::Insert => IconId::new("insert_clip_box"),
            Self::Overwrite => IconId::new("overwrite_clip_box"),
            Self::Lift => IconId::new("lift_clip_box"),
            Self::Extract => IconId::new("extract_clip_box"),
            Self::ExportFrame => IconId::new("camera"),
            Self::Loop => IconId::new("loop"),
            Self::Record => IconId::new("circle_filled"),
            Self::Mode => IconId::new("refresh"),
            Self::Stop => IconId::new("square"),
            Self::Custom { icon, .. } => icon.clone(),
        }
    }

    fn label<'a>(&'a self, words: &'a TransportWords) -> &'a str {
        match self {
            Self::AddMarker => words.add_marker.as_str(),
            Self::MarkIn => words.mark_in.as_str(),
            Self::MarkOut => words.mark_out.as_str(),
            Self::GoToIn => words.go_to_in.as_str(),
            Self::StepBack => words.step_back.as_str(),
            Self::PlayStop => words.play_stop.as_str(),
            Self::StepForward => words.step_forward.as_str(),
            Self::GoToOut => words.go_to_out.as_str(),
            Self::Insert => words.insert.as_str(),
            Self::Overwrite => words.overwrite.as_str(),
            Self::Lift => words.lift.as_str(),
            Self::Extract => words.extract.as_str(),
            Self::ExportFrame => words.export_frame.as_str(),
            Self::Loop => words.loop_playback.as_str(),
            Self::Record => words.record.as_str(),
            Self::Mode => words.mode.as_str(),
            Self::Stop => words.stop.as_str(),
            Self::Custom { label, .. } => label.as_str(),
        }
    }
}

/// The buttons a monitor's row leaves out, chosen in its button editor; the app saves one per monitor (Premiere keeps
/// the Program and Source rows apart).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TransportBarSettings {
    /// The buttons left out of the row.
    pub hidden: Vec<TransportButton>,
}

impl TransportBarSettings {
    /// Settings that leave out `hidden`.
    pub fn new(hidden: Vec<TransportButton>) -> Self {
        TransportBarSettings { hidden }
    }
}

/// What the transport row did this pass.
#[derive(Debug)]
#[non_exhaustive]
#[must_use]
pub struct TransportBarOutput {
    /// The row's response, for hover and focus.
    pub response: Response,
    /// The button pressed this pass.
    pub pressed: Option<TransportButton>,
    /// Opener for the requested button's context menu, retained while its menu is open.
    pub menu: Option<(TransportButton, Response)>,
    /// The button editor changed [`TransportBarSettings`]; the app saves them.
    pub settings_changed: bool,
}

impl Outcome for TransportBarOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Whether the button editor's popover is open.
#[derive(Clone, Debug, Default)]
struct EditorOpen(bool);

const TRANSPORT_ITEM: PartKey = PartKey::new("item");
const TRANSPORT_MORE: PartKey = PartKey::new("more");

/// The style of a transport row's buttons: the gaps between them, and the capsule of [`TransportLook::Sequencer`]. Each button
/// has its own style.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TransportItemsStyle {
    /// The least size, and the gap between two buttons while all of them fit: `space.pad.control` in the media
    /// look, else `space.gap.inline`. The buttons take the row's whole rect: padding only makes it larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The gap between two buttons once the roomy one leaves some out, never more than that one: the media look's.
    pub tight: f32,
    /// The sequencer capsule's sunken well: the field surface.
    pub well: StyleColor,
    /// The corners of the well and of the lit half of the pattern/song switch: the control radius.
    pub well_corner: CornerRadius,
    /// The rule between two parts of the capsule.
    pub divider: StyleColor,
    /// The width of that rule: `stroke.thin`.
    pub thin: f32,
    /// How far the dividers stop short of the well's top and bottom, at most a quarter of its height.
    pub divider_inset: f32,
    /// The lit half of the pattern/song switch: the strong accent.
    pub lit: Stateful<StyleColor>,
    /// The lit half's word: the text on the strong accent.
    pub on_lit: Stateful<StyleColor>,
    /// The unlit half's word.
    pub unlit: Stateful<StyleColor>,
    /// The least height of the stacked switch: `size.bar.options` on a tall bar, else 0.
    pub capsule_height: f32,
    /// The least height of the keys beside the switch: a control's padding less than the switch's on a tall bar, else 0.
    pub key_height: f32,
    /// How far the switch's halves stand in from its cell.
    pub switch_inset: Vec2,
    /// The room at each side of the switch's words.
    pub switch_pad: f32,
}

/// A word of the pattern/song switch, centred in its half.
fn switch_run(text: &str) -> TextRun<'_> {
    TextRun::new(text).role(TypeRole::Caption).align(HAlign::Center)
}

/// Whether `button` stands in the sequencer's capsule, joined to its neighbours there, rather than in a slot of its own.
fn in_capsule(button: &TransportButton) -> bool {
    matches!(button, TransportButton::Mode | TransportButton::PlayStop | TransportButton::Stop)
}

/// The words of the sequencer's pattern/song switch: its two stacked halves and its access value.
struct SwitchWords {
    pattern: String,
    song: String,
    value: String,
}

struct TransportEntry {
    button: TransportButton,
    label: String,
    key: String,
    toggle: Option<bool>,
    icon: IconId,
}

struct TransportItemsOutput {
    response: Response,
    pressed: Option<TransportButton>,
    menu: Option<TransportButton>,
}

impl Outcome for TransportItemsOutput {
    type Value = NoValue;
    fn response(&self) -> &Response {
        &self.response
    }
}

#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(unregistered, overlay)]
struct TransportItems {
    #[common]
    common: Common,
    entries: Vec<TransportEntry>,
    shown: Vec<(usize, Rect)>,
    overflow: Vec<usize>,
    more: Option<Rect>,
    pressed: Option<TransportButton>,
    menu: Option<TransportButton>,
    menus: Vec<TransportButton>,
    /// Keys the buttons `<prefix>.<id>` as whole keys ([`TransportBar::button_keys`]).
    button_prefix: Option<std::sync::Arc<str>>,
    /// The app's look: its glyphs, and whether buttons that do not fit go into More.
    look: TransportLook,
    #[style_key]
    tall_capsule: bool,
    /// Whether the song half of the pattern/song switch is lit.
    song: bool,
    switch: SwitchWords,
}

/// The media and sequencer looks share the transport glyph size.
fn icon_face(icon: IconId, label: impl Into<Label>, look: TransportLook) -> IconButton<'static> {
    let face = IconButton::new(icon).label(label);
    if look == TransportLook::Standard { face } else { face.glyphs(GlyphRole::Transport) }
}

/// The face of a toggle entry: its icon alone, named by its label; Record says what it switches, so an app that lights
/// Record in its own tone (`SwitchTones::Status`) shows it so.
fn toggle_face(entry: &TransportEntry, on: bool, look: TransportLook, tall_capsule: bool) -> ToggleButton<'static> {
    let face = ToggleButton::new(entry.label.clone(), Bind::given(on)).icon(entry.icon.clone()).icon_only();
    if look == TransportLook::Standard {
        return match entry.button {
            TransportButton::Record => face.meaning(SwitchMeaning::Record),
            _ => face,
        };
    }
    let face = face.glyphs(GlyphRole::Transport);
    if look == TransportLook::Sequencer {
        return match entry.button {
            TransportButton::Record => face.meaning(SwitchMeaning::Record).active_look(ActiveLook::Solid),
            // Play keeps its triangle while the lit tile shows that playback is running.
            TransportButton::PlayStop => {
                let play = face.active_look(ActiveLook::Solid);
                if tall_capsule { play.glyphs(GlyphRole::PrimaryTransport) } else { play }
            }
            _ => face,
        };
    }
    match entry.button {
        TransportButton::Record => face.meaning(SwitchMeaning::Record),
        // Pressed while playing, Play-Stop already shows Pause: its glyph is not lit as well.
        TransportButton::PlayStop => face.active_look(ActiveLook::Bare),
        // A transport toggle that is on (Loop, a proxy switch) lights its glyph in the accent, with no plate.
        _ => face.active_look(ActiveLook::Ink),
    }
}

impl TransportItems {
    /// Keys the node of the button `id`: under the button prefix as a whole key, else relative to the items' key.
    fn key_button(&self, node: &mut craft_ui::runtime::access::SubNode, id: &str) {
        match &self.button_prefix {
            Some(prefix) => {
                node.full_key(part_key(prefix, id));
            }
            None => {
                node.automation_key(id);
            }
        }
    }

    /// Whether entry `at` is the sequencer's pattern/song switch, whose stacked words the face paints itself.
    fn is_switch(&self, at: usize) -> bool {
        self.look == TransportLook::Sequencer && self.entries.get(at).is_some_and(|entry| entry.button == TransportButton::Mode)
    }

    /// The space before the `i`th of `order` (entry indices, in row order): none before the first, none between two
    /// parts of the sequencer's capsule, which meet at a divider, and `gap` elsewhere.
    fn gap_before(&self, order: &[usize], i: usize, gap: f32) -> f32 {
        if i == 0 {
            return 0.0;
        }
        let joined =
            self.look == TransportLook::Sequencer && in_capsule(&self.entries[order[i - 1]].button) && in_capsule(&self.entries[order[i]].button);
        if joined { 0.0 } else { gap }
    }

    /// The width of every entry in a row with `gap` between them, as [`gap_before`](Self::gap_before) spaces them.
    fn natural(&self, sizes: &[Vec2], gap: f32) -> f32 {
        let order: Vec<usize> = (0..sizes.len()).collect();
        sizes.iter().map(|size| size.x).sum::<f32>() + (0..order.len()).map(|i| self.gap_before(&order, i, gap)).sum::<f32>()
    }

    /// Paints the sequencer's capsule behind its buttons: one sunken well round each run of joined parts, a divider
    /// between two parts, and the pattern/song switch's stacked words with its lit half filled.
    fn paint_capsule(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = &cx.style;
        let draw = ui.draw();
        let mut wells: Vec<Rect> = Vec::new();
        // Each divider's x, and the well it stands in.
        let mut dividers: Vec<(f32, usize)> = Vec::new();
        let mut open = false;
        for (i, &(at, cell)) in self.shown.iter().enumerate() {
            if !in_capsule(&self.entries[at].button) {
                open = false;
                continue;
            }
            match wells.last_mut() {
                Some(well) if open => {
                    let (_, before) = self.shown[i - 1];
                    // Joined parts meet at their shared edge, whichever side of the other this one stands.
                    let x = if before.center().x < cell.center().x { cell.min.x } else { cell.max.x };
                    *well = well.union(cell);
                    dividers.push((x, wells.len() - 1));
                }
                _ => wells.push(cell),
            }
            open = true;
        }
        for well in &wells {
            draw.fill(&PaintShape::Rect(*well, style.well_corner), style.well);
        }
        for &(x, of) in &dividers {
            let well = wells[of];
            let inset = style.divider_inset.min(well.height() / 4.0);
            let rule = Rect::from_min_max(pos2(x - style.thin / 2.0, well.min.y + inset), pos2(x + style.thin / 2.0, well.max.y - inset));
            draw.fill(&PaintShape::Rect(rule, CornerRadius::ZERO), style.divider);
        }
        for &(at, cell) in &self.shown {
            if !self.is_switch(at) {
                continue;
            }
            let part = TRANSPORT_ITEM.at(at as u64);
            let inner = cell.shrink2(style.switch_inset);
            let middle = inner.center().y;
            let halves = [
                (Rect::from_min_max(inner.min, pos2(inner.max.x, middle)), &self.switch.pattern, !self.song),
                (Rect::from_min_max(pos2(inner.min.x, middle), inner.max), &self.switch.song, self.song),
            ];
            for (half, word, lit) in halves {
                if lit {
                    draw.fill(&PaintShape::Rect(half, style.well_corner), cx.resolve_part(part, &style.lit));
                }
                let ink = if lit { cx.resolve_part(part, &style.on_lit) } else { cx.resolve_part(part, &style.unlit) };
                draw.text(half, &switch_run(word).color(ink));
            }
        }
    }

    fn entry_icon(&self, entry: &TransportEntry) -> IconButton<'static> {
        let face = icon_face(entry.icon.clone(), entry.label.clone(), self.look);
        if self.tall_capsule && entry.button == TransportButton::Stop { face.glyphs(GlyphRole::PrimaryTransport) } else { face }
    }

    fn face_size(&self, cx: &MeasureCx<'_, Self>, at: usize) -> Vec2 {
        let Some(entry) = self.entries.get(at) else { return Vec2::ZERO };
        if self.is_switch(at) {
            // As high as a button, or as the two stacked words need; as wide as the wider word with room beside it.
            let button = cx.face(self.entry_icon(entry));
            let pattern = cx.layout(&switch_run(&self.switch.pattern)).size();
            let song = cx.layout(&switch_run(&self.switch.song)).size();
            let inset = cx.style.switch_inset;
            let width = pattern.x.max(song.x) + 2.0 * (inset.x + cx.style.switch_pad);
            let height = button.y.max(pattern.y + song.y + 2.0 * inset.y);
            return Vec2::new(width, height.max(cx.style.capsule_height));
        }
        let mut size =
            if let Some(on) = entry.toggle { cx.face(toggle_face(entry, on, self.look, self.tall_capsule)) } else { cx.face(self.entry_icon(entry)) };
        if in_capsule(&entry.button) {
            size.y = size.y.max(cx.style.key_height);
        }
        size
    }
}

impl Component for TransportItems {
    const ROLE: Role = Role::GROUP;
    type Style = TransportItemsStyle;
    type Output = TransportItemsOutput;

    fn style(cx: &StyleCx<'_>, key: TransportItemsStyleKey) -> TransportItemsStyle {
        // The media look sets its buttons a control's padding apart while every one fits, and closes them up to the tight
        // gap before any goes into More.
        let gap = if cx.env::<TransportLook>() == TransportLook::Media { cx.tokens.space.pad.control } else { cx.tokens.space.gap.inline };
        let color = &cx.tokens.color;
        let tight = cx.tokens.space.gap.tight;
        let pad = cx.tokens.space.pad.control;
        let capsule_height = if key.tall_capsule { cx.tokens.size.bar.options } else { 0.0 };
        TransportItemsStyle {
            metrics: Metrics::new().gap(gap),
            tight,
            well: cx.color(if key.tall_capsule { color.surface.canvas } else { color.surface.sunken }),
            well_corner: UiTokens::corner(cx.tokens.shape.radius.control),
            divider: cx.color(if key.tall_capsule && cx.contrast() == craft_theme::Contrast::Standard {
                color.line.border
            } else {
                color.line.control_edge
            }),
            thin: cx.tokens.stroke.thin,
            divider_inset: if key.tall_capsule { pad } else { cx.tokens.space.gap.inline },
            lit: {
                let rest = cx.color(color.accent.fill);
                Stateful::new(rest).off(States::new(rest, rest, rest, cx.color(color.line.divider)))
            },
            on_lit: {
                let rest = cx.color(color.text.on_accent_fill);
                Stateful::new(rest).off(States::new(rest, rest, rest, cx.color(color.text.disabled)))
            },
            unlit: {
                let rest = cx.color(color.text.muted);
                let active = cx.color(color.text.normal);
                Stateful::new(rest).off(States::new(rest, active, active, cx.color(color.text.disabled)))
            },
            capsule_height,
            key_height: (capsule_height - pad).max(0.0),
            switch_inset: Vec2::new(tight, if key.tall_capsule { pad / 2.0 } else { tight }),
            switch_pad: tight,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let sizes: Vec<_> = (0..self.entries.len()).map(|at| self.face_size(cx, at)).collect();
        let more = cx.face(icon_face(IconId::new("more"), cx.env.words::<BarWords>().items_more.clone(), self.look));
        let natural = self.natural(&sizes, cx.gap());
        let width = match self.look {
            // Every button stays in the row; a bar too narrow for it scrolls. The sequencer's capsule has no More.
            TransportLook::Standard | TransportLook::Sequencer => natural,
            _ if cx.proposal == Proposal::Min => more.x,
            _ => cx.room.map_or(natural, |room| natural.min(room)),
        };
        Vec2::new(width, sizes.iter().map(|size| size.y).fold(more.y, f32::max))
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let sizes: Vec<_> = (0..self.entries.len()).map(|at| self.face_size(cx, at)).collect();
        let more = cx.face(icon_face(IconId::new("more"), cx.env.words::<BarWords>().items_more.clone(), self.look));
        let items: Vec<_> = self
            .entries
            .iter()
            .zip(&sizes)
            .map(|(entry, size)| FitItem::new(size.x, 0, if entry.button == TransportButton::PlayStop { FitKeep::Pinned } else { FitKeep::Free }))
            .collect();
        let natural = self.natural(&sizes, cx.gap());
        let gap = if self.look == TransportLook::Media && natural > rect.width() { cx.style.tight.min(cx.gap()) } else { cx.gap() };
        let (shown, overflow): (Vec<usize>, Vec<usize>) = match self.look {
            // Every button stays in the row, as the bar's own members would; the bar scrolls.
            TransportLook::Standard | TransportLook::Sequencer => ((0..items.len()).collect(), Vec::new()),
            _ => {
                let fit = fit_items(&items, rect.width(), gap, gap, more.x);
                (fit.shown, fit.overflow)
            }
        };
        let mut x = 0.0;
        self.shown.clear();
        for (i, &at) in shown.iter().enumerate() {
            x += self.gap_before(&shown, i, gap);
            let left = if cx.flow.is_rtl() { rect.max.x - x - sizes[at].x } else { rect.min.x + x };
            let cell = Rect::from_min_size(pos2(left, rect.center().y - sizes[at].y / 2.0), sizes[at]);
            let mut sense = Sense::CLICK | Sense::FOCUS;
            if self.menus.contains(&self.entries[at].button) {
                sense |= Sense::CONTEXT_CLICK;
            }
            cx.part(TRANSPORT_ITEM.at(at as u64), cell).sense(sense).focusable().tooltip(self.entries[at].label.clone());
            self.shown.push((at, cell));
            x += sizes[at].x;
        }
        self.overflow = overflow;
        self.more = if self.overflow.is_empty() {
            None
        } else {
            if !self.shown.is_empty() {
                x += gap;
            }
            let left = if cx.flow.is_rtl() { rect.max.x - x - more.x } else { rect.min.x + x };
            let cell = Rect::from_min_size(pos2(left, rect.center().y - more.y / 2.0), more);
            let more_name = cx.words::<BarWords>().items_more.as_str().to_owned();
            cx.part(TRANSPORT_MORE, cell).sense(Sense::CLICK | Sense::FOCUS).focusable().toggles("menu").tooltip(more_name);
            Some(cell)
        };
        cx.roving(Roving::new(NavShape::Flat));
    }

    /// Play, the pattern/song switch and the toggles. Another button, such as Step Forward, acts again while its key is
    /// held.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.filter(|part| part.key == TRANSPORT_ITEM)
            .and_then(|part| self.entries.get(part.index? as usize))
            .is_some_and(|entry| entry.toggle.is_some() || matches!(entry.button, TransportButton::PlayStop | TransportButton::Mode))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // Activations belong to this pass; an input-free rerun has none to apply again.
        cx.join_roving();
        let mut asked = None;
        for &(at, _) in &self.shown {
            let button = &self.entries[at].button;
            if self.menus.contains(button) && cx.part_context_menu(TRANSPORT_ITEM.at(at as u64)).is_some() {
                asked = Some(button.clone());
            }
            if cx.part_activated(TRANSPORT_ITEM.at(at as u64)).is_some() {
                self.pressed = Some(self.entries[at].button.clone());
            }
        }
        if !self.menus.is_empty() {
            let open = craft_ui::contract::overlay::opened_from(&cx.ctx, cx.response.id);
            let kept = cx.keep::<Option<TransportButton>>();
            if asked.is_some() || !open {
                *kept = asked;
            }
            self.menu = kept.clone();
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        if self.more.is_none() {
            return;
        }
        let popup = cx.popup("menu");
        let name = cx.words::<BarWords>().items_more.clone();
        let layer = craft_ui::menu::layer(false).anchor(ui.anchor_part(TRANSPORT_MORE));
        ui.show(popup, layer, |ui, _| {
            Menu::inline(name.clone()).show(ui, |ui, _| {
                for &at in &self.overflow {
                    let entry = &self.entries[at];
                    let mut item = MenuItem::new(entry.label.clone());
                    if let Some(on) = entry.toggle {
                        item = item.check(on);
                    }
                    if item.show(ui).ran {
                        self.pressed = Some(entry.button.clone());
                    }
                }
            });
        });
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for &(at, _) in &self.shown {
            let entry = &self.entries[at];
            let node = access.node(TRANSPORT_ITEM.at(at as u64), Role::BUTTON);
            node.name = Name::Text(entry.label.clone());
            if self.is_switch(at) {
                node.value(self.switch.value.clone());
            }
            self.key_button(node, &entry.key);
        }
        if self.more.is_some() {
            let node = access.node(TRANSPORT_MORE, Role::BUTTON);
            node.name = Name::Text(cx.words::<BarWords>().items_more.as_str().to_owned());
            self.key_button(node, "more");
            node.has_popup(PopupKind::Menu);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.look == TransportLook::Sequencer {
            self.paint_capsule(ui, cx);
        }
        for &(at, _) in &self.shown {
            if self.is_switch(at) {
                continue;
            }
            let entry = &self.entries[at];
            if let Some(on) = entry.toggle {
                ui.face(TRANSPORT_ITEM.at(at as u64), toggle_face(entry, on, self.look, self.tall_capsule));
            } else {
                ui.face(TRANSPORT_ITEM.at(at as u64), self.entry_icon(entry));
            }
        }
        if self.more.is_some() {
            ui.face(TRANSPORT_MORE, icon_face(IconId::new("more"), cx.words::<BarWords>().items_more.clone(), self.look));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Self::Output {
        TransportItemsOutput { response: cx.response.clone(), pressed: self.pressed, menu: self.menu }
    }
}

fn key_id<'a>(ids: &'a [(TransportButton, &'a str)], button: &'a TransportButton) -> &'a str {
    ids.iter().find(|(item, _)| item == button).map_or_else(|| button.id(), |(_, id)| *id)
}

/// How a [`TransportBar`] draws its buttons, app-wide. An app sets it once at its root (`RootEnv::values`); the bar
/// reads it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TransportLook {
    /// Outline glyphs (a flag, brackets, chevrons, an image, a refresh arrow) at the icon buttons' own size, toggles in
    /// the toggle button's own on look, and a bar too narrow for every button scrolls.
    #[default]
    Standard,
    /// FilmCraft's: the code-drawn media glyphs (a marker, braces for In and Out, boxed clip edits, filled play, pause and
    /// steps, a camera, a loop) at the tool glyph size, a lit toggle's glyph in the accent with no plate (Play-Stop
    /// unlit while pressed), and the buttons that do not fit moved into a More menu, Play-Stop last.
    Media,
    /// The sequencer's capsule: the pattern/song switch, then Play-Stop and Stop joined in one capsule, then Record in
    /// its own slot; no button editor and no More. Play-Stop keeps the play glyph and shows the on look while playing.
    Sequencer,
}

/// A monitor's transport row (Premiere's, as FilmCraft draws it): a tool `Bar` of icon buttons centred in the room the
/// editor leaves, Pause in place of Play while playing, Loop pressed while on, and with `editable` a "+" button editor
/// at the end edge (a popover with a checkbox per button and Reset).
///
/// - Keyboard and AccessKit are the bar's: buttons named by their tooltips, Space and Enter press. The keys in the
///   tooltips (Space, I, O, Left, Right) are the app's shortcuts, not handled here.
/// - Buttons in [`TransportBarSettings::hidden`] are left out; the editor changes the settings and sets
///   [`TransportBarOutput::settings_changed`].
#[derive(Pattern, Props)]
pub struct TransportBar<'a> {
    label: Label,
    buttons: &'a [TransportButton],
    /// The row's saved settings; without them every button shows and the editor is off.
    #[prop(into)]
    settings: Option<Bind<'a, TransportBarSettings>>,
    /// Whether playback is running; Play shows as Pause while it is.
    #[prop]
    playing: bool,
    /// Play-Stop is a toggle, shown pressed while `playing` (an editor whose Play button stays down during playback).
    /// Off by default: Play-Stop is a plain button that swaps its icon.
    #[prop]
    play_pressed: bool,
    /// Whether Loop is on; the Loop button shows pressed.
    #[prop]
    looping: bool,
    /// Shows the "+" button editor; on by default. The editor needs the row's settings.
    #[prop]
    editable: bool,
    /// Whether Record is on; the Record button shows pressed.
    #[prop]
    recording: bool,
    /// Whether the song side of the [`TransportButton::Mode`] switch is lit.
    #[prop]
    song: bool,
    /// In the sequencer look, let the stacked switch use the options bar height and inset Play and Stop
    /// vertically within it. The bar keeps only its end padding. Play and Stop use full contrast on the canvas
    /// surface. Widths, glyph sizes and Record stay the same.
    #[prop]
    tall_capsule: bool,
    /// Buttons for which the host supplies a context menu via [`TransportBarOutput::menu`].
    #[prop]
    menus: &'a [TransportButton],
    /// The custom toggles that are on.
    #[prop]
    toggled: &'a [TransportButton],
    /// The settings Reset in the button editor writes.
    #[prop]
    reset_to: TransportBarSettings,
    /// The automation key id of a button, where it is not the button's own [`id`](TransportButton::id).
    #[prop]
    ids: &'a [(TransportButton, &'a str)],
    /// Host glyphs for individual buttons. Each replacement keeps the button's action, accessible
    /// name, pressed state and menu. A replacement takes precedence over playback-dependent glyphs.
    #[prop]
    icons: &'a [(TransportButton, IconId)],
    /// The bar's script name; each button is keyed under it.
    #[prop(into)]
    automation_key: Option<std::sync::Arc<str>>,
    /// Keys only the buttons, each `<prefix>.<id>` (its [`id`](TransportButton::id) or its `ids` entry), and leaves the
    /// bar's own node unkeyed: for a bar under a picture that already holds the host's key, so no two nodes share it.
    #[prop(into)]
    button_keys: Option<std::sync::Arc<str>>,
    /// A group filling the bar's start region.
    #[prop(boxed = "FnMut(&mut Ui, &mut BodyCx<'_>) + 'a")]
    leading: Option<BarGroup<'a>>,
    /// A group filling the bar's end region, before the button editor.
    #[prop(boxed = "FnMut(&mut Ui, &mut BodyCx<'_>) + 'a")]
    trailing: Option<BarGroup<'a>>,
}

/// A group the host draws in a region of the bar.
type BarGroup<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

impl<'a> TransportBar<'a> {
    /// A row named `label` of `buttons`, in order.
    pub fn new(label: impl Into<Label>, buttons: &'a [TransportButton]) -> Self {
        TransportBar {
            label: label.into(),
            buttons,
            settings: None,
            playing: false,
            play_pressed: false,
            looping: false,
            editable: true,
            recording: false,
            song: false,
            tall_capsule: false,
            menus: &[],
            toggled: &[],
            reset_to: TransportBarSettings::default(),
            ids: &[],
            icons: &[],
            automation_key: None,
            button_keys: None,
            leading: None,
            trailing: None,
        }
    }

    /// Shows the row and reports the button pressed.
    pub fn show(self, ui: &mut Ui) -> TransportBarOutput {
        let TransportBar {
            label,
            buttons,
            settings,
            playing,
            play_pressed,
            looping,
            editable,
            recording,
            song,
            tall_capsule,
            menus,
            toggled,
            reset_to,
            ids,
            icons,
            automation_key,
            button_keys,
            leading,
            mut trailing,
        } = self;
        let words = Env::of(ui).words::<TransportWords>();
        let look = Env::of(ui).get::<TransportLook>();
        let tall_capsule = tall_capsule && look == TransportLook::Sequencer;
        // The editor in the end region writes the settings the body reads; in a measuring run it runs first.
        let held = RefCell::new(settings.map(Held::new));
        // The sequencer's capsule has no button editor.
        let editor = editable && look != TransportLook::Sequencer && held.borrow().is_some();
        let has_trailing = editor || trailing.is_some();
        let (mut pressed, mut changed, mut menu) = (None, false, None);
        let trailing = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            if let Some(group) = &mut trailing {
                group(ui, cx);
            }
            if !editor {
                return;
            }
            let mut held = held.borrow_mut();
            let Some(held) = held.as_mut() else { return };
            let before = held.read(cx).unwrap_or_default();
            let mut next = before.clone();
            let mut opener = IconButton::new(IconId::new("plus")).label(words.button_editor.clone()).popup(PopupKind::Dialog);
            if let Some(key) = &automation_key {
                opener = opener.automation_key(part_key(key, "editor"));
            }
            let opener = opener.show(ui);
            let mut open = cx.keep::<EditorOpen>().0;
            if clicked(&opener) {
                open = !open;
            }
            Popover::new(words.button_editor.clone(), Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
                for button in buttons {
                    let mut visible = !next.hidden.contains(button);
                    let mut checkbox = Checkbox::new(Bind::bound(&mut visible)).label(button.label(&words).to_owned());
                    if let Some(key) = &automation_key {
                        let id = key_id(ids, button);
                        checkbox = checkbox.automation_key(part_key(&part_key(key, "editor"), id));
                    }
                    let edit = checkbox.show(ui);
                    if !edit.events.is_empty() {
                        next.hidden.retain(|hidden| hidden != button);
                        if !visible {
                            next.hidden.push(button.clone());
                        }
                    }
                }
                Divider::horizontal().show(ui);
                let mut reset = Button::new(words.reset.clone());
                if let Some(key) = &automation_key {
                    reset = reset.automation_key(part_key(&part_key(key, "editor"), "reset"));
                }
                if clicked(&reset.show(ui)) {
                    next = reset_to.clone();
                }
            });
            cx.keep::<EditorOpen>().0 = open;
            if next != before {
                changed = true;
                held.write(cx, &before, next, label.as_str());
            }
        };
        let bar = Bar::new(label.clone(), BarKind::Tool).align(RowAlign::Center);
        let bar = if tall_capsule { bar.pad_edges(PadEdges::Inline) } else { bar };
        let bar = if let Some(leading) = leading { bar.leading(leading) } else { bar };
        let bar = if has_trailing { bar.trailing(trailing) } else { bar };
        let shown = bar.show(ui, |ui, cx| {
            let shown = held.borrow_mut().as_mut().and_then(|held| held.read(cx)).unwrap_or_default();
            let entries = buttons
                .iter()
                .filter(|button| !shown.hidden.contains(button))
                .map(|button| {
                    let toggle = match button {
                        // The sequencer lights Play while playing.
                        TransportButton::PlayStop if play_pressed || look == TransportLook::Sequencer => Some(playing),
                        TransportButton::Loop => Some(looping),
                        TransportButton::Record => Some(recording),
                        TransportButton::Custom { toggle: true, .. } => Some(toggled.contains(button)),
                        _ => None,
                    };
                    let key = key_id(ids, button).to_owned();
                    TransportEntry {
                        button: button.clone(),
                        label: button.label(&words).to_owned(),
                        key,
                        toggle,
                        icon: icons.iter().find(|(id, _)| id == button).map_or_else(|| button.icon_in(look, playing), |(_, icon)| icon.clone()),
                    }
                })
                .collect();
            let mut items = TransportItems {
                common: Common::new(),
                entries,
                shown: Vec::new(),
                overflow: Vec::new(),
                more: None,
                pressed: None,
                menus: menus.to_vec(),
                menu: None,
                button_prefix: button_keys.clone(),
                look,
                tall_capsule,
                song,
                switch: SwitchWords {
                    pattern: words.pattern.as_str().to_owned(),
                    song: words.song.as_str().to_owned(),
                    value: if song { words.mode_song.as_str() } else { words.mode_pattern.as_str() }.to_owned(),
                },
            };
            if let Some(key) = &automation_key {
                items = items.automation_key(key.clone());
            }
            let out = items.show(ui);
            pressed = out.pressed;
            menu = out.menu.map(|button| (button, out.response));
        });
        TransportBarOutput { response: shown.output.response, pressed, menu, settings_changed: changed }
    }
}

/// What the media controls did this pass.
#[derive(Debug)]
#[non_exhaustive]
#[must_use]
pub struct MediaControlsOutput {
    /// The controls' response, for hover and focus.
    pub response: Response,
    /// Play or Pause was pressed.
    pub toggle: bool,
    /// -0.25 or +0.25 seconds.
    pub nudge: Option<f64>,
    /// A drag of the position slider, in seconds, as one gesture.
    pub seek: EditEvents<f64>,
}

impl Outcome for MediaControlsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Media controls under a video or sound on a slide: play or pause, back and forward a quarter second, a
/// seek track along the rest of the bar with the trim ends across it, and the time (`1:05.25` style in the mono
/// role, digits through the units), with an optional bad-tone error caption below the bar. Each button is its own
/// Tab stop, in reading order. The seek track is a `Slider` (one Tab stop; Left and Right a quarter second, Home and
/// End) reporting an `EditEvent<f64>` gesture in seconds. Empty bar space passes presses through by default;
/// [`background_press`](Self::background_press) can keep them from the canvas through release. A trim that keeps the
/// whole clip marks no ends. Controls laid over the picture they play take [`over_picture`](Self::over_picture).
#[derive(Pattern, Props)]
pub struct MediaControls {
    label: Label,
    position: f64,
    duration: f64,
    look: BarLook,
    /// Whether playback is running; Play shows as Pause while it is.
    #[prop]
    playing: bool,
    /// The trimmed start and end, in seconds, marked on the track.
    #[prop(into, quantity = "seconds")]
    trim: Option<(f64, f64)>,
    /// An error caption under the bar, in the bad tone and inside the bar's room.
    #[prop(into)]
    error: Option<Label>,
    /// Whether empty media-bar space owns a press through drag and release; pass-through by default.
    #[prop]
    background_press: BarBackgroundPress,
}

impl MediaControls {
    /// Controls named `label` at `position` of `duration` seconds.
    pub fn new(label: impl Into<Label>, position: f64, duration: f64) -> Self {
        MediaControls {
            label: label.into(),
            position,
            duration,
            look: BarLook::Chrome,
            playing: false,
            trim: None,
            error: None,
            background_press: BarBackgroundPress::PassThrough,
        }
    }

    /// Stands the controls over the picture they play ([`BarLook::OverPicture`]): the bar on the over-picture pill,
    /// its buttons flat in the scrim's ink, and the seek track filled in the accent under a small dot thumb.
    #[must_use]
    pub fn over_picture(mut self) -> Self {
        self.look = BarLook::OverPicture;
        self
    }

    /// Shows the controls and reports what the user did.
    pub fn show(self, ui: &mut Ui) -> MediaControlsOutput {
        let MediaControls { label, position, duration, look, playing, trim, error, background_press } = self;
        let env = Env::of(ui);
        let words = env.words::<TransportWords>();
        let units = env.units();
        let playable = duration.is_finite() && duration > 0.0;
        let position = if position.is_finite() { position.clamp(0.0, if playable { duration } else { 0.0 }) } else { 0.0 };
        let (mut toggle, mut nudge, mut seek) = (false, None, EditEvents::new());
        let shown = Stack::new().fill_width().show(ui, |ui, _| {
            let bar = Bar::new(label.clone(), BarKind::Tool).background_press(background_press).tab_stops();
            let bar = if look == BarLook::OverPicture { bar.over_picture() } else { bar };
            let bar = bar.show(ui, |ui, _| {
                let play = IconId::new(if playing { "pause" } else { "play" });
                toggle = clicked(&IconButton::new(play).label(words.play_pause_media.clone()).show(ui));
                if clicked(&IconButton::new(IconId::new("chevron_left")).label(words.back_quarter.clone()).show(ui)) {
                    nudge = Some(-NUDGE);
                }
                if clicked(&IconButton::new(IconId::new("chevron_right")).label(words.forward_quarter.clone()).show(ui)) {
                    nudge = Some(NUDGE);
                }
                let range = if playable { 0.0..=duration } else { 0.0..=1.0 };
                let mut slider =
                    Slider::new(Bind::given(position), range).step(NUDGE).sizing(Sizing::FillWidth).enabled(playable).label(words.seek.clone());
                if let Some((start, end)) = trim.filter(|&(start, end)| playable && (start > 0.0 || end < duration)) {
                    slider = slider.trim(start..=end);
                }
                let edit = slider.show(ui);
                seek = edit.events;
                Text::new(clock(&units, position)).role(TypeRole::Mono).show(ui);
            });
            if let Some(error) = &error {
                Text::new(error.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
            }
            bar.output
        });
        let response = shown.inner.map_or(shown.output, |bar| bar.response);
        MediaControlsOutput { response, toggle, nudge, seek }
    }
}

/// `1:05.25`: minutes, seconds and hundredths, in the locale's digits.
fn clock(units: &craft_ui::runtime::env::Units, seconds: f64) -> String {
    let hundredths = (seconds.max(0.0) * 100.0).round() as u64;
    let (minutes, rest) = (hundredths / 6000, (hundredths % 6000) as f64 / 100.0);
    let pad = if rest < 10.0 { units.number_ungrouped(0.0, 0..=0) } else { String::new() };
    format!("{}:{pad}{}", units.number_ungrouped(minutes as f64, 0..=0), units.number_ungrouped(rest, 2..=2))
}
