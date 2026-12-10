//! A clip launcher: scene keys, a header per track and a slot per track and scene.

use std::hash::Hash;

use craft_behavior::{Metrics, Sense};
use craft_theme::Srgba;
use craft_ui::contract::{Common, Component, ContextMenuRequest, Cx, MeasureCx, NoValue, Outcome, PaintUi, Props, Role};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, StyleCx};
use egui::{Response, Vec2};

/// The style of a clip launcher.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ClipLauncherStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A composite of parts: a scene row of launch keys, a header per track (a stop button, a playing lamp, the name) and a
/// slot per track and scene, a clip or a hole. The slots are one Tab stop with spatial arrow navigation. Keys are
/// `<key>.scene<c>`, `<key>.<track>.stop` and `<key>.<track>.slot<c>`, `<track>` the track's `id`. A slot presses on the
/// press that began on it and releases when the pointer lets go.
#[must_use = "show the launcher"]
#[derive(Component, Props)]
#[component(probe(ClipLauncher<'static, u8>))]
pub struct ClipLauncher<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[allow(dead_code)] // P3(settings-performance-w4): sp.S12
    scenes: &'a [LauncherScene],
    #[allow(dead_code)] // P3(settings-performance-w4): sp.S12
    tracks: &'a [LauncherTrack<'a, K>],
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> ClipLauncher<'a, K> {
    /// A launcher named `label` of `scenes` and `tracks`.
    pub fn new(label: impl Into<Label>, scenes: &'a [LauncherScene], tracks: &'a [LauncherTrack<'a, K>]) -> Self {
        let _ = (label.into(), scenes, tracks);
        todo!("sp.S12")
    }
}

/// A scene: one launch key across every track.
#[derive(Clone, Debug, PartialEq)]
pub struct LauncherScene {
    /// The scene's caption.
    pub name: Label,
    /// The host's translated hint for the scene key.
    pub hint: Label,
}

/// A track: its header and its slots, one per scene.
#[derive(Clone, Debug, PartialEq)]
pub struct LauncherTrack<'a, K> {
    /// The caller's track number, used in keys.
    pub id: usize,
    /// The track's name.
    pub name: Label,
    /// Whether the track is playing: its lamp is lit.
    pub playing: bool,
    /// The host's translated hint for the stop button.
    pub stop_hint: Label,
    /// The slots by scene; a hole is `None` and builds no part.
    pub slots: &'a [Option<LauncherSlot<K>>],
}

/// A clip slot.
#[derive(Clone, Debug, PartialEq)]
pub struct LauncherSlot<K> {
    /// The key the slot reports its events under.
    pub key: K,
    /// The clip's name.
    pub name: Label,
    /// The launch mode's caption.
    pub mode: Label,
    /// The clip's colour.
    pub color: Srgba,
    /// Whether the clip is muted: its colour is dimmed.
    pub muted: bool,
    /// What the clip is doing.
    pub state: SlotState,
    /// The slot's access value.
    pub state_word: Label,
    /// The host's translated hint for the slot.
    pub hint: Label,
}

/// What a clip is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum SlotState {
    /// Not playing.
    Stopped,
    /// Waiting for the next line to start.
    Queued,
    /// Playing, `along` the clip, 0 to 1.
    Playing {
        /// How far along the clip is.
        along: f32,
    },
    /// Waiting for the next line to stop, `along` the clip.
    Stopping {
        /// How far along the clip is.
        along: f32,
    },
}

/// What a launcher reported this pass.
#[non_exhaustive]
pub struct LauncherOutput<K> {
    /// The launcher's response.
    pub response: Response,
    /// The events of this pass, in order.
    pub events: Vec<LauncherEvent<K>>,
    /// This pass's menu request from a slot (a secondary click or the menu key), or else the last request while a menu
    /// hung from `response` is open; scene keys, stop buttons and empty space ask for none.
    pub menu: Option<ContextMenuRequest<K>>,
}

/// An event of a launcher.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum LauncherEvent<K> {
    /// A slot was pressed.
    Press(K),
    /// A slot's press ended.
    Release(K),
    /// A scene key launched the scene at this index.
    Scene(usize),
    /// A stop button stopped the track at this position.
    StopTrack(usize),
}

impl<K> Outcome for LauncherOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> Component for ClipLauncher<'_, K> {
    const ROLE: Role = Role::GROUP;
    type Style = ClipLauncherStyle;
    type Output = LauncherOutput<K>;

    fn style(_cx: &StyleCx<'_>, _: ClipLauncherStyleKey<K>) -> ClipLauncherStyle {
        todo!("sp.S12")
    }

    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        todo!("sp.S12")
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {
        todo!("sp.S12")
    }

    fn finish(self, _cx: Cx<'_, Self>) -> LauncherOutput<K> {
        todo!("sp.S13")
    }
}
