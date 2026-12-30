//! A clip launcher: scene keys, a header per track and a slot per track and scene.

use std::hash::Hash;

use craft_behavior::nav::NavShape;
use craft_behavior::{Flow, IconId, Metrics, PartKey, PartRef, PressPhase, PressState, Roving, Sense};
use craft_theme::{Opacity, Srgba};
use craft_ui::contract::{
    Access, Animate as _, Common, Component, ContextMenuRequest, Cx, Focus as _, Input, MeasureCx, Meta as _, Name, NoValue, Outcome, PaintUi,
    PartsCx, Pointer as _, Props, Remember as _, Role,
};
use craft_ui::display::Lamp;
use craft_ui::primitives::{IconSpec, PaintShape, StrokeWidth, TextRun, Wrap};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, StyleColor, StyleCx, SurfaceKind, TypeRole, grown};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

use super::pads::momentary::{Momentary, MomentaryEvent};

/// A scene key: `SCENE.at(c)`, `c` the scene's column, so its automation key is `<key>.scene<c>`.
const SCENE: PartKey = PartKey::new("scene");
/// A clip slot: `SLOT.at(position × scenes + c)` ([`slot_part`]), so its automation key is `<key>.<track>.slot<c>`.
const SLOT: PartKey = PartKey::new("slot");
/// A track's stop button: `STOP.at(position)`, `position` the track's place in `tracks`, so its automation key is
/// `<key>.<track>.stop`.
const STOP: PartKey = PartKey::new("stop");

/// How long one on-and-off of a queued slot's edge takes, in seconds: three blinks a second, as production's.
const BLINK: f64 = 1.0 / 3.0;

/// How many straight pieces draw a full progress ring.
const RING_STEPS: usize = 24;

/// The part of the slot at `column` of the track at `position` in `tracks`, over `scenes` columns: the one index
/// scheme of the slots, which parts, access, hit tests and the lead read. Track 0 of two scenes holds 0 and 1, the
/// track after it 2 and 3, whatever the tracks' ids.
fn slot_part(position: usize, column: usize, scenes: usize) -> PartRef {
    SLOT.at((position * scenes + column) as u64)
}

/// The style of a clip launcher.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ClipLauncherStyle {
    /// The least size. The launcher lays its parts out from its whole rect: padding only makes it larger, and `gap` spaces them.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The gap between slots, rows and the header.
    pub gap: f32,
    /// The least width of a slot, and of its scene key: its inset, `name_width`, the ring and the inset at its end. A slot
    /// is never narrower than these parts, nor than a scene key whose glyph or gap an app enlarged, with `name_width` for
    /// its caption.
    pub pad_width: f32,
    /// The least height of a slot: the name's line and the mode's line between the insets, which it always holds. A stop
    /// button or a glyph an app enlarged makes the slots as high, and an enlarged ring as high as it with the insets.
    pub pad_height: f32,
    /// The least room for a slot's name: a number field's.
    pub name_width: f32,
    /// The header's width before the first column: a field's width. What an app adds to the stop button, the lamp and the
    /// gaps between them widens it, so the track's name keeps its room.
    pub head: f32,
    /// The scene row's height and the stop button's side: a control's height. Both hold a `glyph` an app enlarged.
    pub control: f32,
    /// The scene key's and stop button's glyph, and the lamp's place: a lamp an app enlarged or padded has as much as it
    /// measures.
    pub glyph: f32,
    /// The size of a lamp an app enlarged or padded, 0 on an axis where it did not.
    #[style(closed = "it is the size of the `Lamp` shown in the header; an `Adjust` of `LampStyle` changes both")]
    lamp: Vec2,
    /// The control's height, the glyph, the gap and the ring by the tokens.
    #[style(closed = "they are what `control`, `glyph`, `gap` and `ring` start from, which tells a part an adjustment enlarged")]
    own: [f32; 4],
    /// How far a slot's text and ring stand in from its edges.
    pub inset: f32,
    /// The progress ring's radius: half a control's icon. The slot's text keeps clear of it.
    pub ring: f32,
    /// The line of a slot's name: the body role's.
    #[style(closed = "it is the line of the role the name is set in; a `TokenAdjust` changes both")]
    name_line: f32,
    /// The line of a slot's mode caption: the caption role's.
    #[style(closed = "it is the line of the role the caption is set in; a `TokenAdjust` changes both")]
    caption_line: f32,
    /// The corners of the slots, the scene keys and the stop buttons.
    pub radius: CornerRadius,
    /// A hole's fill: the sunken surface.
    pub hole: StyleColor,
    /// A scene key's and a stop button's fill: the raised surface.
    pub key_fill: StyleColor,
    /// The edge of a slot, a scene key and a stop button: `line.control_edge`.
    pub edge: StyleColor,
    /// The panel's ink, for the scene keys and the track names.
    pub ink: StyleColor,
    /// A playing slot's edge and ring.
    pub playing: StyleColor,
    /// A queued slot's edge.
    pub queued: StyleColor,
}

impl ClipLauncherStyle {
    /// The size of the lamp's place.
    fn lamp(&self) -> Vec2 {
        Vec2::splat(self.glyph).max(self.lamp)
    }

    /// A slot's size: the least one, and at least its parts' and those of the scene key and the header beside it.
    fn pad(&self) -> Vec2 {
        let [control, glyph, gap, ring] = self.own;
        let across = self.inset + self.name_width + 2.0 * self.ring + self.inset;
        let key = if self.glyph + self.gap > glyph + gap { self.inset + self.glyph + self.gap + self.name_width + self.inset } else { 0.0 };
        let down = self.inset + self.name_line + self.caption_line + self.inset;
        let head = grown(self.control, control).max(grown(self.glyph, glyph)).max(self.lamp.y);
        let circle = if self.ring > ring { self.inset + 2.0 * self.ring + self.inset } else { 0.0 };
        vec2(self.pad_width.max(across).max(key), self.pad_height.max(down).max(head).max(circle))
    }

    /// The scene row's height and the stop button's side.
    fn button(&self) -> f32 {
        self.control.max(grown(self.glyph, self.own[1]))
    }

    /// The header's width: the name keeps its room beside parts an app enlarged.
    fn head_width(&self) -> f32 {
        let [control, glyph, gap, _] = self.own;
        let (parts, own) = (self.button() + self.gap + self.lamp().x + self.gap, control + gap + glyph + gap);
        if parts > own { (self.head + (parts - own)).max(parts) } else { self.head }
    }
}

/// A composite of parts: a scene row of launch keys, a header per track (a stop button, a playing lamp, the name) and a
/// slot per track and scene, a clip or a hole. The slots are one Tab stop with spatial arrow navigation. The scene keys
/// and stop buttons are parts too, each a focus stop with its own access node. Keys are
/// `<key>.scene<c>`, `<key>.<track>.stop` and `<key>.<track>.slot<c>`, `<track>` the track's `id`. A slot presses on the
/// press that began on it and releases when the pointer lets go.
#[must_use = "show the launcher"]
#[derive(Component, Props)]
#[component(probe(ClipLauncher<'static, u8>))]
pub struct ClipLauncher<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    scenes: &'a [LauncherScene],
    tracks: &'a [LauncherTrack<'a, K>],
    /// The events of this pass, in order.
    events: Vec<LauncherEvent<K>>,
    /// The menu request this pass reports.
    menu: Option<ContextMenuRequest<K>>,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> ClipLauncher<'a, K> {
    /// A launcher named `label` of `scenes` and `tracks`.
    pub fn new(label: impl Into<Label>, scenes: &'a [LauncherScene], tracks: &'a [LauncherTrack<'a, K>]) -> Self {
        ClipLauncher { common: Common::new(), scenes, tracks, events: Vec::new(), menu: None }.label(label)
    }

    /// The scenes, one column each.
    fn columns(&self) -> usize {
        self.scenes.len()
    }

    /// The launcher laid out in `rect`, its start edge at the right under right-to-left.
    fn laid(&self, rect: Rect, rtl: bool, style: &ClipLauncherStyle) -> Laid<'_, K> {
        let flow = Flow::new(rect, rtl);
        let (columns, pad, button, head) = (self.columns(), style.pad(), style.button(), style.head_width());
        let lamp_size = style.lamp();
        let column_start = |column: usize| head + style.gap + column as f32 * (pad.x + style.gap);
        let across = |start: f32, width: f32, top: f32, height: f32| {
            let span = flow.span(start, width);
            Rect::from_min_max(pos2(span.left(), top), pos2(span.right(), top + height))
        };
        let scene_top = rect.top();
        let scenes = (0..columns).map(|column| across(column_start(column), pad.x, scene_top, button)).collect();
        let mut heads = Vec::with_capacity(self.tracks.len());
        let mut slots = Vec::new();
        for (position, track) in self.tracks.iter().enumerate() {
            let top = scene_top + button + style.gap + position as f32 * (pad.y + style.gap);
            let middle = top + pad.y / 2.0;
            let stop = across(0.0, button, middle - button / 2.0, button);
            let lamp_start = button + style.gap;
            let lamp = across(lamp_start, lamp_size.x, middle - lamp_size.y / 2.0, lamp_size.y);
            let name_start = lamp_start + lamp_size.x + style.gap;
            let name = across(name_start, (head - name_start).max(0.0), top, pad.y);
            heads.push(Head { stop, lamp, name });
            for (column, slot) in track.slots.iter().take(columns).enumerate() {
                let face = across(column_start(column), pad.x, top, pad.y);
                slots.push(LaidSlot { part: slot_part(position, column, columns), position, column, rect: face, slot: slot.as_ref() });
            }
        }
        Laid { scenes, heads, slots }
    }
}

/// The launcher's places in one pass.
struct Laid<'s, K> {
    /// The scene keys by column.
    scenes: Vec<Rect>,
    /// The headers by track position.
    heads: Vec<Head>,
    /// Every slot, holes included, row by row.
    slots: Vec<LaidSlot<'s, K>>,
}

impl<K: Clone> Laid<'_, K> {
    /// The clip under `pos` and its slot's rect: a hole has none.
    fn clip_at(&self, pos: Pos2) -> Option<(K, Rect)> {
        self.slots.iter().find(|laid| laid.rect.contains(pos)).and_then(|laid| laid.slot.map(|slot| (slot.key.clone(), laid.rect)))
    }

    /// The clips, without the holes.
    fn clips(&self) -> impl Iterator<Item = (&LaidSlot<'_, K>, &LauncherSlot<K>)> {
        self.slots.iter().filter_map(|laid| laid.slot.map(|slot| (laid, slot)))
    }
}

/// A track's header.
struct Head {
    stop: Rect,
    lamp: Rect,
    name: Rect,
}

/// One slot as laid out in a pass.
struct LaidSlot<'s, K> {
    part: PartRef,
    position: usize,
    column: usize,
    rect: Rect,
    /// The clip; `None` for a hole, which builds no part.
    slot: Option<&'s LauncherSlot<K>>,
}

/// The menu request a launcher keeps while the menu hung from it is open.
#[derive(Clone)]
struct KeptMenu<K>(Option<ContextMenuRequest<K>>);

// A derived `Default` would ask `K: Default`, which no key needs.
impl<K> Default for KeptMenu<K> {
    fn default() -> Self {
        KeptMenu(None)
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
    /// A stop button stopped the track with this `LauncherTrack::id`.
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
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_moves();
    type Style = ClipLauncherStyle;
    type Output = LauncherOutput<K>;

    fn style(cx: &StyleCx<'_>, _: ClipLauncherStyleKey<K>) -> ClipLauncherStyle {
        let colors = &cx.tokens.color;
        let control = cx.control();
        let typography = &cx.tokens.typography;
        let inset = cx.tokens.space.pad.control;
        let name_line = typography.get(TypeRole::Body).line_height;
        let caption_line = typography.get(TypeRole::Caption).line_height;
        let ring = control.icon / 2.0;
        let lamp = cx.adjusted_style(Lamp::style(cx, Lamp::new(Label::default(), 0.0).style_key()));
        let (padding, least) = (lamp.metrics.padding, lamp.metrics.min_size);
        let lamp = vec2((lamp.side + (padding.start + padding.end)).max(least.x), (lamp.side + (padding.top + padding.bottom)).max(least.y));
        let own_lamp = cx.tokens.size.icon.sm;
        ClipLauncherStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            gap: cx.tokens.space.gap.tight,
            pad_width: inset + control.number + 2.0 * ring + inset,
            name_width: control.number,
            pad_height: inset + name_line + caption_line + inset,
            head: control.field,
            control: control.height,
            glyph: cx.tokens.size.icon.glyph_sm,
            own: [control.height, cx.tokens.size.icon.glyph_sm, cx.tokens.space.gap.tight, ring],
            lamp: vec2(grown(lamp.x, own_lamp), grown(lamp.y, own_lamp)),
            inset,
            ring,
            name_line,
            caption_line,
            radius: cx.surface(SurfaceKind::Raised).radius,
            hole: StyleColor(cx.surface(SurfaceKind::Sunken).fill),
            key_fill: StyleColor(cx.surface(SurfaceKind::Raised).fill),
            edge: cx.color(colors.line.control_edge),
            ink: cx.ink(craft_ui::style::Ink::OnPanel),
            playing: cx.tone(craft_theme::variant::Tone::Good),
            queued: cx.color(colors.accent.indicator),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let columns = self.columns() as f32;
        let rows = self.tracks.len() as f32;
        let pad = style.pad();
        vec2(style.head_width() + columns * (style.gap + pad.x), style.button() + rows * (style.gap + pad.y))
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let laid = self.laid(rect, cx.flow.is_rtl(), cx.style);
        for (column, (scene, key)) in self.scenes.iter().zip(&laid.scenes).enumerate() {
            cx.part(SCENE.at(column as u64), *key).sense(Sense::CLICK | Sense::FOCUS).focusable().tooltip(scene.hint.clone());
        }
        for (position, (track, head)) in self.tracks.iter().zip(&laid.heads).enumerate() {
            cx.part(STOP.at(position as u64), head.stop).sense(Sense::CLICK | Sense::FOCUS).focusable().tooltip(track.stop_hint.clone());
        }
        // A hole builds no part, so the spatial walk crosses it to the nearest clip beyond.
        for (laid, slot) in laid.clips() {
            cx.part(laid.part, laid.rect)
                .sense(Sense::CLICK | Sense::DRAG | Sense::FOCUS | Sense::CONTEXT_CLICK)
                .focusable()
                .tooltip(slot.hint.clone());
        }
        cx.roving(Roving::new(NavShape::Spatial));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let laid = self.laid(cx.rect, cx.flow.is_rtl(), cx.style);
        let mut events = Vec::new();
        for column in 0..laid.scenes.len() {
            if cx.part_activated(SCENE.at(column as u64)).is_some() {
                events.push(LauncherEvent::Scene(column));
            }
        }
        for (position, track) in self.tracks.iter().enumerate() {
            if cx.part_activated(STOP.at(position as u64)).is_some() {
                events.push(LauncherEvent::StopTrack(track.id));
            }
        }
        // The press is the one open on a slot: the slot it began on holds it however far the pointer goes.
        let press = laid
            .clips()
            .filter_map(|(laid, _)| cx.part_if_declared(laid.part).map(|result| result.press))
            .find(|press| press.phase.is_press())
            .unwrap_or(PressState::IDLE);
        // The pass's own movement: a pass that runs again within a frame reads no new Down or Release, so it presses
        // and releases nothing twice.
        let delta = match press.phase {
            PressPhase::Drag { delta, .. } => delta,
            _ => Vec2::ZERO,
        };
        let lead = cx
            .active_part()
            .filter(|part| part.key == SLOT)
            .and_then(|part| laid.clips().find(|(laid, _)| laid.part == part))
            .map(|(laid, slot)| (slot.key.clone(), laid.rect));
        // Enter and Space hold the focused slot until they come up. An AccessKit click on a slot, focused or not,
        // launches that slot: no key-up follows it, so it presses and releases at once.
        let clicked = laid
            .clips()
            .find(|(laid, _)| matches!(cx.part_activated(laid.part), Some(FireSource::Access)))
            .map(|(laid, slot)| (slot.key.clone(), laid.rect));
        let activated = clicked.is_some() || cx.activation().is_some_and(|activation| activation.by_key);
        let lead = clicked.or(lead);
        for event in Momentary::new().read(&cx.ctx, &press, delta, |pos| laid.clip_at(pos), lead, activated) {
            events.push(match event {
                MomentaryEvent::Strike { key, .. } => LauncherEvent::Press(key),
                MomentaryEvent::Release(key) => LauncherEvent::Release(key),
            });
        }
        // Each slot answers its own menu request; asked every pass the slot shows, as `part_context_menu` needs.
        let mut asked = None;
        let parts: Vec<(PartRef, K)> = laid.clips().map(|(laid, slot)| (laid.part, slot.key.clone())).collect();
        drop(laid);
        for (part, key) in parts {
            if let Some((at, by_pointer)) = cx.part_context_menu(part) {
                let mut request = ContextMenuRequest::new(key, at);
                request.pointer = by_pointer.then_some(at);
                asked = Some(request);
            }
        }
        let open = craft_ui::contract::overlay::opened_from(&cx.ctx, cx.response.id);
        let kept = cx.keep::<KeptMenu<K>>();
        match asked {
            Some(request) => kept.0 = Some(request),
            None if !open => kept.0 = None,
            None => {}
        }
        self.menu = kept.0.clone();
        self.events.extend(events);
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for (column, scene) in self.scenes.iter().enumerate() {
            let node = access.node(SCENE.at(column as u64), Role::BUTTON);
            node.name = Name::Text(scene.name.as_str().to_owned());
            node.description = Some(scene.hint.as_str().to_owned());
            node.automation_key(&format!("scene{column}"));
        }
        // An icon-only button: the host's hint is its name.
        for (position, track) in self.tracks.iter().enumerate() {
            let node = access.node(STOP.at(position as u64), Role::BUTTON);
            node.name = Name::Text(track.stop_hint.as_str().to_owned());
            node.automation_key(&format!("{}.stop", track.id));
        }
        let laid = self.laid(cx.rect, cx.flow.is_rtl(), cx.style);
        for (laid, slot) in laid.clips() {
            let Some(track) = self.tracks.get(laid.position) else { continue };
            let node = access.node(laid.part, Role::BUTTON);
            node.name = Name::Text(slot.name.as_str().to_owned());
            node.description = Some(slot.hint.as_str().to_owned());
            node.value(slot.state_word.as_str());

            node.automation_key(&format!("{}.slot{}", track.id, laid.column));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        // The lamp is a child status; the stop buttons are parts of the launcher (`parts`), drawn here.
        let laid = self.laid(cx.rect, cx.flow.is_rtl(), style);
        for (track, head) in self.tracks.iter().zip(&laid.heads) {
            ui.child(("lamp", track.id), head.lamp, Lamp::new(track.name.clone(), if track.playing { 1.0 } else { 0.0 }));
        }
        let draw = ui.draw();
        for (position, (track, head)) in self.tracks.iter().zip(&laid.heads).enumerate() {
            // A flat icon button: its face shows while the pointer is over it or presses it.
            let state = cx.part_if_declared(STOP.at(position as u64));
            if state.is_some_and(|result| result.hovered || result.press.phase.is_press()) {
                let shape = PaintShape::Rect(head.stop, style.radius);
                draw.fill(&shape, style.key_fill);
                draw.stroke(&shape, StrokeWidth::Thin, style.edge);
            }
            let glyph = Rect::from_center_size(head.stop.center(), Vec2::splat(style.glyph));
            draw.icon(glyph, &IconSpec::from(IconId::new("square")));
            let run = TextRun::new(track.name.as_str()).role(TypeRole::Body).color(style.ink).wrap(Wrap::Elide);
            draw.text_on_centre_line(head.name, &run);
        }
        for (scene, key) in self.scenes.iter().zip(&laid.scenes) {
            let shape = PaintShape::Rect(*key, style.radius);
            draw.fill(&shape, style.key_fill);
            draw.stroke(&shape, StrokeWidth::Thin, style.edge);
            let flow = Flow::new(key.shrink2(vec2(style.inset, 0.0)), cx.flow.is_rtl());
            let glyph = flow.span(0.0, style.glyph);
            let glyph = Rect::from_center_size(glyph.center(), Vec2::splat(style.glyph));
            draw.icon(glyph, &IconSpec::from(IconId::new("play")));
            let caption = flow.span(style.glyph + style.gap, (flow.rect().width() - style.glyph - style.gap).max(0.0));
            draw.text_on_centre_line(caption, &TextRun::new(scene.name.as_str()).role(TypeRole::Caption).color(style.ink).wrap(Wrap::Elide));
        }
        // A queued slot's edge blinks on the framework clock and stands steady where motion is reduced.
        let queued_lit = cx.phase(BLINK, Some(BLINK / 2.0)).is_none_or(|phase| phase < 0.5);
        for laid in &laid.slots {
            let shape = PaintShape::Rect(laid.rect, style.radius);
            let Some(slot) = laid.slot else {
                draw.fill(&shape, style.hole);
                continue;
            };
            let color = Color32::from(slot.color);
            let ink = ui.with_style(cx.resolved.variant, |scope| scope.ink_on(DataColor::new(color)));
            if slot.muted {
                draw.faded(Opacity::DISABLED, |draw| draw.data_fill(&shape, DataColor::new(color)));
            } else {
                draw.data_fill(&shape, DataColor::new(color));
            }
            let hovered = cx.part_if_declared(laid.part).is_some_and(|result| result.hovered);
            draw.stroke(&shape, if hovered { StrokeWidth::Medium } else { StrokeWidth::Thin }, if hovered { ink } else { style.edge });
            // The text stands between the start inset and the ring at the end.
            let ring_room = 2.0 * style.ring + style.inset;
            let flow = Flow::new(laid.rect.shrink2(vec2(style.inset, 0.0)), cx.flow.is_rtl());
            let text = flow.span(0.0, (flow.rect().width() - ring_room).max(0.0));
            let name = Rect::from_min_max(
                pos2(text.left(), laid.rect.top() + style.inset),
                pos2(text.right(), laid.rect.top() + style.inset + style.name_line),
            );
            let mode = Rect::from_min_max(
                pos2(text.left(), laid.rect.bottom() - style.inset - style.caption_line),
                pos2(text.right(), laid.rect.bottom() - style.inset),
            );
            draw.text(name, &TextRun::new(slot.name.as_str()).role(TypeRole::Body).color(ink).wrap(Wrap::Elide));
            draw.text(mode, &TextRun::new(slot.mode.as_str()).role(TypeRole::Caption).color(ink).wrap(Wrap::Elide));
            let ring_box = flow.span((flow.rect().width() - 2.0 * style.ring).max(0.0), 2.0 * style.ring);
            let centre = pos2(ring_box.center().x, laid.rect.center().y);
            let track_ring = PaintShape::Circle(centre, style.ring);
            match slot.state {
                SlotState::Playing { along } | SlotState::Stopping { along } => {
                    draw.stroke(&track_ring, StrokeWidth::Thin, ink);
                    draw.stroke(&PaintShape::Path(ring_path(centre, style.ring, along)), StrokeWidth::Thick, style.playing);
                    draw.stroke(&shape, StrokeWidth::Thick, style.playing);
                }
                SlotState::Queued | SlotState::Stopped => draw.stroke(&track_ring, StrokeWidth::Thin, ink),
            }
            // Stopping waits for the next line as a launch does, so it blinks too.
            let waiting = matches!(slot.state, SlotState::Queued | SlotState::Stopping { .. });
            if waiting && queued_lit {
                draw.stroke(&shape, StrokeWidth::Thick, style.queued);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> LauncherOutput<K> {
        LauncherOutput { response: cx.response.clone(), events: self.events, menu: self.menu }
    }
}

/// The ring round `centre` filled `along` of the way, clockwise from the top.
fn ring_path(centre: Pos2, radius: f32, along: f32) -> Vec<Pos2> {
    let along = along.clamp(0.0, 1.0);
    (0..=RING_STEPS)
        .map(|step| {
            let turn = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * along * step as f32 / RING_STEPS as f32;
            centre + vec2(turn.cos(), turn.sin()) * radius
        })
        .collect()
}

#[cfg(feature = "suite")]
pub(crate) mod stories;
