//! [`LevelsPanel`]: the Levels adjustment around the [`LevelsEditor`]: the point pickers, the
//! Channel select, Auto and the editor over the shown channel's histogram. A host dialog with a button column takes
//! Auto ([`LevelsPanel::auto_button`]) and the pickers there, and the editor stands in a group box.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::sync::Arc;

use craft_behavior::{ColumnWidth, EditEvent, EditEvents, Mixed};
use craft_keymap::{Chord, Mods, Trigger};
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Bind, CommandSet as _, Commands as _, Entry, NoValue, Outcome, Pad, Pattern, Props, Remember as _, Show as _, ShowContainer as _, Sizing, clicked,
};
use craft_ui::display::{ChordWrite, DisplayWords, Kbd, Shade, Text};
use craft_ui::layout::CellAlign;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{DataChannel, SurfaceKind, TypeRole};
use egui::{Id, Response, Ui};

use super::context::{read_shown, write_shown};
use super::{
    AdjustContext, AdjustWords, Levels, LevelsClip, LevelsEditor, ToneAutoCommands, ToneChannelCommands, ToneChannels, TonePicker, TonePickerRow,
};
use crate::ui::histogram::{ChannelColor, HistogramData, HistogramScale};

impl Levels {
    /// Photoshop's Auto: the black and white inputs clip 0.1 % of the pixels at each end of
    /// `counts` (256 bins over the levels), gamma back to 1, the outputs kept.
    ///
    /// PhotoCraft's rule, copied exactly: `clip = total / 1000` (integer); from the bottom, add
    /// bins while `lo < 253` and the running sum plus the next bin stays `<= clip`; from the top
    /// likewise while `hi > lo + 2`. A histogram with no sample ([`has_samples`](Self::has_samples):
    /// a selection or mask that excludes every pixel) has nothing to measure, and the levels come back
    /// unchanged (the loops alone would put the inputs at 253 and 255 whatever they were).
    pub fn auto(&self, counts: &[u32; 256]) -> Levels {
        if !Self::has_samples(counts) {
            return *self;
        }
        // pc: crates/ui-egui/src/dialogs/adjust_editors/levels.rs:42-57 `auto_levels`, :78-85 (gamma
        // to 1).
        let total: u64 = counts.iter().map(|&n| u64::from(n)).sum();
        let clip = total / 1000;
        let (mut sum, mut lo) = (0u64, 0usize);
        while lo < 253 && sum + u64::from(counts[lo]) <= clip {
            sum += u64::from(counts[lo]);
            lo += 1;
        }
        let (mut sum, mut hi) = (0u64, 255usize);
        while hi > lo + 2 && sum + u64::from(counts[hi]) <= clip {
            sum += u64::from(counts[hi]);
            hi -= 1;
        }
        Levels { in_black: lo as f64, gamma: 1.0, in_white: hi as f64, ..*self }
    }
}

impl Levels {
    /// Whether `counts` holds any sample: an all-zero histogram (a selection or mask that excludes every pixel) has nothing
    /// for [`auto`](Self::auto) to measure. [`LevelsPanel`] disables its Auto button without.
    pub fn has_samples(counts: &[u32; 256]) -> bool {
        counts.iter().any(|&n| n > 0)
    }
}

/// The columns of the pickers beside the editor: the picker column as wide as its buttons, the editor the rest.
const PICKERS_BESIDE: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::fill(1.0)];

/// What the panel's pickers take from the document: built again for each run of the body that shows them.
#[derive(Clone, Copy)]
struct PickerSetup {
    unavailable: bool,
    canvas: Option<Id>,
    /// Whether each of [`TonePicker::ALL`] takes input.
    usable: [bool; 3],
}

impl PickerSetup {
    /// The pickers over the host's `armed` one.
    fn row<'r>(self, armed: &'r mut Bind<'_, Option<TonePicker>>) -> TonePickerRow<'r> {
        let mut row = TonePickerRow::new(armed.reborrowed());
        if self.unavailable {
            row = row.unavailable();
        }
        if let Some(canvas) = self.canvas {
            row = row.canvas(canvas);
        }
        for (each, usable) in TonePicker::ALL.into_iter().zip(self.usable) {
            row = row.enabled_picker(each, usable);
        }
        row
    }
}

/// What [`LevelsPanel::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct LevelsPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// The edit of this pass on the per-channel values: the editor's gestures for the shown channel, and Auto as
    /// one `Set`. A binding that writes through has it applied already.
    pub edit: EditEvents<Vec<Levels>>,
    /// The channel the edit is for, and the one shown: an index into the panel's [`ToneChannels`] (Red is 1 in
    /// RGB). The panel keeps it between passes.
    pub channel: usize,
    /// The point picker the user armed (`Some(Some(p))`) or disarmed (`Some(None)`) this pass.
    pub picker: Option<Option<TonePicker>>,
    /// Which input end an Alt drag moves now ([`LevelsEditorOutput::clipping`](super::LevelsEditorOutput)).
    pub clipping: Option<LevelsClip>,
    /// The user pressed Options… ([`LevelsPanel::auto_options`]) this pass: the host opens its Auto options. The
    /// panel opens nothing and edits nothing for it; the host writes its result with [`LevelsPanel::auto_set`].
    pub auto_options: bool,
}

impl Outcome for LevelsPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Levels adjustment: Image › Adjustments › Levels and a Levels layer's Properties panel
/// (the same call with [`AdjustContext::properties`]).
///
/// Top to bottom (PhotoCraft's order):
/// 1. With [`pickers`](Self::pickers) in a dialog, the [`TonePickerRow`]: Set Black, Neutral Gray, White Point.
/// 2. The Channel select ([`ToneChannels`]; an isolated channel is the only entry, named as given)
///    and Auto, then Options… with [`auto_options`](Self::auto_options). Picking a channel shows that channel's levels
///    and histogram; the choice is the panel's own state, reported as [`LevelsPanelOutput::channel`].
/// 3. The [`LevelsEditor`] for the shown channel, over its histogram drawn in the channel's colour;
///    a [`stale`](Self::stale) histogram shows the stale mark. In a Properties panel
///    ([`AdjustContext::properties`]) the pickers stand here instead, as a column of the three buttons at the
///    editor's left with no caption, and the editor takes the rest of the width; in a panel too narrow for the two
///    the column goes above the editor instead. The note of a mode without pickers shows under the two.
///
/// - **Auto** sets the shown channel to [`Levels::auto`] of its histogram as one `Set`; without a
///   histogram, or with one that holds no sample ([`Levels::has_samples`]), it is disabled and does nothing,
///   so the levels stay as they were.
/// - **Options…** (off unless [`auto_options`](Self::auto_options); in a dialog, Alt+T through [`ToneAutoCommands`],
///   with the letter of its binding as the access key) only reports its press (not while the panel is disabled) as
///   [`LevelsPanelOutput::auto_options`]: the options and how Auto runs with them are the host's.
/// - **Edits**: the editor's events pass through for the shown channel, mapped onto the per-channel
///   values.
/// - **In a dialog with a button column** the host shows Auto among its buttons ([`auto_button`](Self::auto_button),
///   its press back through [`footer_auto`](Self::footer_auto)) and the pickers under them (a
///   [`TonePickerRow::uncaptioned`] row, the panel given no [`pickers`](Self::pickers)); with
///   [`framed`](Self::framed) the editor stands in a group box under the Channel select. Options… then stands after
///   Auto in the column ([`auto_options_button`](Self::auto_options_button)), its press the host's own, and the panel
///   shows none whatever [`auto_options`](Self::auto_options) says.
/// - **Keyboard**: Tab visits the pickers, the Channel select, Auto, Options… when shown, then the editor; in a
///   Properties panel the Channel select, Auto, Options… when shown, the pickers, then the editor. In a dialog with a
///   button column the panel has the Channel select and the editor; Auto, Options… and the pickers are stops of the
///   column.
#[must_use = "show the panel with `show`"]
#[derive(Pattern, Props)]
pub struct LevelsPanel<'a> {
    label: craft_ui::runtime::env::Label,
    levels: Bind<'a, Vec<Levels>>,
    channels: ToneChannels,
    /// The host's histograms, one per channel (same index), 256 bins each. Without them the editor draws no
    /// histogram and Auto is disabled.
    #[prop]
    histograms: &'a [[u32; 256]],
    /// The histograms are being recounted.
    #[prop]
    stale: bool,
    /// The armed point picker; when it is given, the pickers show: in a dialog as the row above the Channel select, in a
    /// Properties panel as a column at the editor's left.
    #[prop]
    pickers: Option<Bind<'a, Option<TonePicker>>>,
    /// The document canvas the armed picker samples.
    #[prop]
    canvas: Option<Id>,
    /// The shown channel, kept by the host dialog; without it the panel keeps its own.
    #[prop]
    channel: Option<Bind<'a, usize>>,
    picker_enabled: [bool; 3],
    /// The document's mode has no point pickers: all disabled, with the note.
    #[prop(flag)]
    pickers_unavailable: bool,
    /// Shows the Options… button directly after the Channel row's Auto. With [`footer_auto`](Self::footer_auto) the
    /// host shows it in its button column instead ([`LevelsPanel::auto_options_button`]).
    #[prop]
    auto_options: bool,
    /// Dialog or Properties panel.
    #[prop]
    context: AdjustContext,
    /// Whether the whole panel takes input.
    #[prop]
    enabled: bool,
    /// Auto is the host dialog's button ([`LevelsPanel::auto_button`]), in the dialog's button column: the Channel row
    /// shows no Auto, and `pressed` is the button's press from the last pass.
    #[prop]
    footer_auto: Option<bool>,
    /// Frames the editor (the input and the output levels) in a group box under the Channel row, as the Levels dialog
    /// has it. The Properties panel shows it unframed.
    #[prop(flag)]
    framed: bool,
}

impl<'a> LevelsPanel<'a> {
    /// The panel named `label` over `levels`, one value per channel of `channels` (same index).
    pub fn new(label: impl Into<craft_ui::runtime::env::Label>, levels: Bind<'a, Vec<Levels>>, channels: ToneChannels) -> Self {
        Self {
            label: label.into(),
            levels,
            channels,
            histograms: &[],
            stale: false,
            pickers: None,
            canvas: None,
            channel: None,
            picker_enabled: [true; 3],
            pickers_unavailable: false,
            auto_options: false,
            context: AdjustContext::dialog(true),
            enabled: true,
            footer_auto: None,
            framed: false,
        }
    }

    /// The Auto button for a host dialog's buttons, over the host's `histograms` with `channel` shown: enabled while
    /// that channel's histogram holds a sample ([`Levels::has_samples`]). Its press goes back to the panel with
    /// [`footer_auto`](LevelsPanel::footer_auto).
    pub fn auto_button(ui: &Ui, histograms: &[[u32; 256]], channel: usize) -> FooterButton {
        let words = Env::of(ui).words::<AdjustWords>();
        let measurable = histograms.get(channel).is_some_and(Levels::has_samples);
        FooterButton::new(words.auto.clone(), DialogRole::Other).key("auto").stays_open(true).enabled(measurable)
    }

    /// The Options… button for a host dialog's button column, after [`auto_button`](LevelsPanel::auto_button), with
    /// access key T. Its press is the host's (it opens its Auto options); the panel shows no Options… of its own while
    /// Auto is in the column.
    pub fn auto_options_button(ui: &Ui) -> FooterButton {
        let words = Env::of(ui).words::<AdjustWords>();
        FooterButton::new(words.auto_options.clone(), DialogRole::Other).key("autoOptions").stays_open(true).letter('t')
    }

    /// Enables or disables one picker ([`TonePicker::supported`] for the document's mode).
    pub fn picker_enabled(mut self, picker: TonePicker, enabled: bool) -> Self {
        self.picker_enabled[picker as usize] = enabled;
        self
    }

    /// Auto's edit from `before` to `after` (one value per channel): the one `Set` the panel's own Auto makes. A host
    /// that runs Auto itself (after Options…) writes this through its levels binding, so both read the same in its
    /// history.
    pub fn auto_set(before: Vec<Levels>, after: Vec<Levels>) -> EditEvent<Vec<Levels>> {
        EditEvent::set(Mixed::Same(before), after, Arc::from("Auto"), None)
    }

    /// Draws the panel and reports the shown channel's edit.
    pub fn show(self, ui: &mut Ui) -> LevelsPanelOutput {
        // pc: crates/ui-egui/src/dialogs/adjust_editors/levels.rs:63-85 (Channel select, Auto at the
        // row's end, Auto from the shown channel's histogram), crates/ui-egui/src/dialogs/adjust_dialog.rs:186-216
        // (the picker row in the dialog).
        let Self {
            label,
            mut levels,
            channels,
            histograms,
            stale,
            mut pickers,
            canvas,
            channel: mut channel_bind,
            picker_enabled,
            pickers_unavailable,
            auto_options,
            context,
            enabled,
            footer_auto,
            framed,
        } = self;
        let words = Env::of(ui).words::<AdjustWords>();
        let (os, key_words) = (Env::of(ui).view().os(), Env::of(ui).words::<DisplayWords>());
        let (mut edit, mut picker, mut clipping, mut options) = (EditEvents::new(), None, None, false);
        let mut shown = 0;
        let stack = Stack::new().label(label).enabled(enabled);
        // Alt+2…Alt+6 pick the Channel select's entry in a dialog; Properties has no such keys.
        let stack = if context.is_dialog() { stack.command_scope(ToneChannelCommands::SCOPE) } else { stack };
        // Options… in the Channel row makes the panel the one instance of its command's scope in a dialog, so Alt+T
        // reaches it wherever the focus is in the panel, and no panel without it. The inner stack is there either way,
        // so the panel's parts keep their ids when Options… comes and goes.
        let in_row = auto_options && footer_auto.is_none();
        let group = stack.show(ui, |ui, cx| {
            let scope = Stack::new();
            let scope = if in_row && context.is_dialog() { scope.command_scope(ToneAutoCommands::SCOPE) } else { scope };
            scope.show(ui, |ui, auto_cx| {
                // A press on a disabled panel (its own `enabled` or a disabled part around it) does nothing, as a click on
                // the disabled button does. The button reports the letter its binding presses: a rebound command shows
                // its new letter, and a binding that is not Alt with a letter shows none.
                let mut letter = None;
                if in_row && context.is_dialog() {
                    let pressable = enabled && Env::of(ui).enabled;
                    while let Some((ToneAutoCommands::Options, _)) = auto_cx.take_command::<ToneAutoCommands>() {
                        options |= pressable;
                    }
                    letter = auto_cx.resolve_command(ToneAutoCommands::Options).and_then(|resolved| resolved.chord).and_then(access_letter);
                }
                // A grey document has no Neutral Gray point.
                let usable = TonePicker::ALL
                    .map(|each| picker_enabled[each as usize] && !(each == TonePicker::Gray && (channels.is_gray() || context.is_gray())));
                let setup = PickerSetup { unavailable: pickers_unavailable, canvas, usable };
                // A dialog has the pickers in a row above the Channel select; Properties has them beside the editor.
                let beside = !context.is_dialog();
                if let Some(armed) = pickers.as_mut().filter(|_| !beside) {
                    picker = setup.row(armed).show(ui).change;
                }

                let all: Vec<Levels> = match levels.reborrow().read(cx) {
                    Some(Mixed::Same(all)) => all,
                    _ => Vec::new(),
                };
                let stored = read_shown(&mut channel_bind, cx).unwrap_or_else(|| *cx.keep::<usize>());
                let mut commanded = stored;
                if context.is_dialog() {
                    while let Some((command, _)) = cx.take_command::<ToneChannelCommands>() {
                        commanded = channels.entry_of(command).unwrap_or(commanded);
                    }
                }
                let channel = commanded.min(channels.len().saturating_sub(1));
                let value = all.get(channel).copied().unwrap_or_else(|| Levels::identity(0.0..=255.0));
                let counts = histograms.get(channel);
                // Nothing to measure in an all-zero histogram: Auto would only move the inputs to 253 and 255.
                let measurable = counts.filter(|counts| Levels::has_samples(counts));
                let color = channels.as_slice().get(channel).map_or(ChannelColor::Channel(DataChannel::Luma), |c| c.color());
                let data = counts.map(|counts| HistogramData::tone(counts, color).scale(HistogramScale::ClipSpikes));
                let name = channels.as_slice().get(channel).map(|c| c.label(&words)).unwrap_or(craft_ui::runtime::env::Label::Empty);

                // In a dialog an entry shows the key that picks it: its command's binding in the platform's key names, so
                // a rebound key shows its new binding and an unbound one shows none. A screen reader hears the spoken
                // names, not macOS's modifier glyphs.
                let keys = |at: usize| {
                    let command = channels.command_of(at).filter(|_| context.is_dialog())?;
                    let chord = cx.resolve_command(command)?.chord?;
                    Some((Kbd::text(&Trigger::from(chord), os, &key_words, ChordWrite::default()), chord.spoken(os)))
                };
                let entries: Vec<Entry<usize>> = (channels.as_slice().iter().enumerate())
                    .map(|(at, channel)| {
                        let entry = Entry::new(at, channel.label(&words));
                        match keys(at) {
                            Some((shown, spoken)) => entry.shortcut(shown).spoken_shortcut(spoken),
                            None => entry,
                        }
                    })
                    .collect();

                let mut picked = channel;
                // The host's Auto acts as the row's would: only on a panel that takes input, over a histogram with samples.
                let mut auto = footer_auto == Some(true) && enabled && ui.is_enabled() && measurable.is_some();
                // No channels (an action whose target is unresolved): no Channel select, and with the host's Auto no row.
                if !entries.is_empty() || footer_auto.is_none() {
                    Row::new().show(ui, |ui, _| {
                        if !entries.is_empty() {
                            Text::new(words.channel.clone()).shade(Shade::Muted).role(TypeRole::Label).show(ui);
                            let select = Select::new(words.channel.clone(), Bind::given(channel), &entries).sizing(Sizing::Content).show(ui);
                            if let Some(&at) = select.value() {
                                picked = at;
                            }
                        }
                        if footer_auto.is_none() {
                            auto = clicked(&Button::new(words.auto.clone()).enabled(measurable.is_some()).show(ui));
                        }
                        if in_row {
                            let button = Button::new(words.auto_options.clone());
                            let button = match letter {
                                Some(letter) => button.access_key(letter),
                                None => button,
                            };
                            options |= clicked(&button.show(ui));
                        }
                    });
                }

                // A frame may run its body more than once in a pass: each run shows the editor anew.
                let editor = || {
                    let mut editor = LevelsEditor::new(name.clone(), Bind::given(value)).channel(color).stale(stale);
                    // Properties' fields step from the value as it is; the dialog's keep stepping to the next multiple.
                    if !context.is_dialog() {
                        editor = editor.steps_as_is();
                    }
                    match &data {
                        Some(data) => editor.histogram(data),
                        None => editor,
                    }
                };
                let shown_edit = match pickers.as_mut().filter(|_| beside) {
                    None if framed => Stack::new().surface(SurfaceKind::Frame).pad(Pad::Regular).show(ui, |ui, _| editor().show(ui)).inner,
                    None => Some(editor().show(ui)),
                    Some(armed) => {
                        // The pickers stand in a column at the editor's top left, and the editor takes the rest of the
                        // width: its thumbs and fields lie under its own plot. In a room too narrow for the two the
                        // column goes above the editor, which keeps the room's width.
                        let shown = Grid::new(PICKERS_BESIDE).cells(CellAlign::Top).show(ui, |ui, _| {
                            picker = setup.row(armed).column().show(ui).change;
                            editor().show(ui)
                        });
                        // The column has no room for the note: it goes under the controls.
                        if pickers_unavailable {
                            Text::new(words.unavailable_mode.clone()).shade(Shade::Faint).role(TypeRole::Caption).show(ui);
                        }
                        shown.inner
                    }
                };
                let mapped = |one: Levels| {
                    let mut next = all.clone();
                    if let Some(slot) = next.get_mut(channel) {
                        *slot = one;
                    }
                    next
                };
                // A body that did not run showed no editor: there is no edit to map, and the channel is kept as ever.
                let mut events = EditEvents::new();
                if let Some(shown_edit) = shown_edit {
                    clipping = shown_edit.clipping;
                    events = shown_edit.edit.events.map(mapped);
                }
                if let (true, Some(counts)) = (auto, measurable) {
                    events = Self::auto_set(all.clone(), mapped(value.auto(counts))).into();
                }
                for event in &events {
                    levels.reborrow().write(cx, event);
                }
                edit = events;

                // An edit belongs to the channel it was drawn for; a switch shows from the next pass.
                shown = if picked == channel || !edit.is_empty() { channel } else { picked };
                write_shown(&mut channel_bind, cx, stored, shown);
                if channel_bind.is_none() {
                    *cx.keep::<usize>() = shown;
                }
            });
        });
        LevelsPanelOutput { response: group.output, edit, channel: shown, picker, clipping, auto_options: options }
    }
}

/// The access key `chord` stands for: the letter of an Alt+letter chord.
fn access_letter(chord: Chord) -> Option<char> {
    let letter = chord.key.code_name().strip_prefix("Key")?.chars().next()?;
    (chord.mods == Mods::ALT).then_some(letter.to_ascii_lowercase())
}
