//! A piano key gutter: white keys with black keys over them, along either axis.

use std::ops::RangeInclusive;

use craft_behavior::{Metrics, Sense};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, NoValue, Outcome, PaintUi, Props, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Response, Vec2};

/// The style of a key gutter.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PianoKeysStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A key gutter with black keys over white rows. Inside a [`PianoRoll`](super::piano_roll::PianoRoll) it takes its rows
/// from the roll; alone it has its own. A press sounds a key and slides to the key the held pointer moves onto; `held`
/// lights every key the host holds. A key's name is its note letter, a sharp for a black key, and the octave `key / 12`
/// (60 is C5); `names` overrides a key's name. One part per key with automation key `<key>.key<n>`, `n` the MIDI number.
#[must_use = "show the keys"]
#[derive(Component, Props)]
pub struct PianoKeys<'a> {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(editors-w7): ed.E36
    keys: RangeInclusive<u8>,
    #[allow(dead_code)] // P3(editors-w7): ed.E36
    names: Option<&'a dyn Fn(u8) -> Option<String>>,
    /// The keys the host holds, lit.
    #[prop]
    #[allow(dead_code)] // P3(editors-w7): ed.E36
    held: &'a [u8],
    /// The axis the keys run along.
    #[prop]
    #[allow(dead_code)] // P3(editors-w7): sp.S15
    axis: PianoKeysAxis,
}

impl<'a> PianoKeys<'a> {
    /// A key gutter named `label` over the MIDI keys `keys`.
    pub fn new(label: impl Into<Label>, keys: RangeInclusive<u8>) -> Self {
        let _ = (label.into(), keys);
        todo!("ed.E36")
    }

    /// Names the keys: `names` gives a key's name, or `None` for its note name (pad names).
    pub fn names(mut self, names: &'a dyn Fn(u8) -> Option<String>) -> Self {
        self.names = Some(names);
        self
    }
}

/// The axis a key gutter runs along.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PianoKeysAxis {
    /// The keys stand one over another, each along x.
    #[default]
    Vertical,
    /// White keys side by side, black keys over them narrower and shorter and hit first.
    Horizontal,
}

/// What a key gutter reported this pass.
#[non_exhaustive]
pub struct PianoKeysOutput {
    /// The gutter's response.
    pub response: Response,
    /// `Some(Some(key))` on the pass of a press and on each pass the held pointer moves onto another key;
    /// `Some(None)` once on release or cancel.
    pub pressed: Option<Option<u8>>,
    /// Where along the pressed key's length the press is, 0 at its back edge (where the black keys sit) to 1 at its
    /// front.
    pub pressed_at: Option<f32>,
}

impl Outcome for PianoKeysOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The rows a piano roll publishes to the key gutter inside it, so the keys stand level with the roll's rows.
#[derive(Clone, Debug, PartialEq, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[allow(dead_code)] // P3(editors-w7): ed.E36
pub(crate) struct PitchRows {
    /// The top key's position, in rows.
    pub top_key: f32,
    /// A row's height; 0 means no roll publishes rows.
    pub key_height: f32,
    /// The keys the rows cover.
    pub keys: RangeInclusive<u8>,
}

// `RangeInclusive` has no `Default`: the root value is no rows over an empty range.
impl Default for PitchRows {
    fn default() -> Self {
        Self { top_key: 0.0, key_height: 0.0, keys: 1..=0 }
    }
}

impl Component for PianoKeys<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PianoKeysStyle;
    type Output = PianoKeysOutput;

    fn style(_cx: &StyleCx<'_>, _: PianoKeysStyleKey) -> PianoKeysStyle {
        todo!("ed.E36")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("ed.E36")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {
        todo!("ed.E36")
    }

    fn finish(self, _cx: Cx<'_, Self>) -> PianoKeysOutput {
        todo!("ed.E36")
    }
}
