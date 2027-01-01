//! The on-screen keyboard pane (`Options::keyboard`): a US ANSI layout coloured by who holds each key with the
//! chosen modifiers, modifier toggles, the shortcuts of the clicked key and Assign to Selected.

use std::collections::HashMap;
use std::sync::Arc;

use craft_behavior::ColumnWidth;
use craft_behavior::nav::NavShape;
use craft_behavior::{Metrics, PartKey, Roving, Sense};
use craft_keymap::{Binding, Chord, CommandRef, Holder, Key, Keymap, KeymapBasis, Mods, Overrides, Platform, Scope, Trigger};
use craft_theme::Variant;
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{
    Access, Bind, BodyCx, Component, Cx, Input, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role, Show as _,
    ShowContainer as _, Sizing, clicked,
};
use craft_ui::display::{Badge, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::primitives::{PaintShape, StrokeWidth, TextRun, Wrap};
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceKind, SurfaceStyle, TextLook, TypeRole};
use egui::{Rect, Response, Ui, Vec2, vec2};

use super::state::{DialogState, Env, join_names};
use super::words::Say;
use super::{CapFill, CapNames, KeyboardPlace};

/// The keyboard's width and height in key units: 15 for the main block, a gap, 3 for the navigation cluster; six
/// rows and the gap under the function row.
const UNITS_W: f32 = 18.5;
const UNITS_H: f32 = 6.25;
/// The gap under the function row, in key units.
const ROW_GAP: f32 = 0.25;
/// Where the navigation cluster starts, in key units.
const NAV_AT: f32 = 15.5;
/// A full-size keyboard ([`KeyboardPlace::Across`]): the numeric keypad after the navigation cluster and a gap.
const FULL_UNITS_W: f32 = 23.0;
const KEYPAD_AT: f32 = 19.0;
/// How much wider than tall a one-unit key may be drawn, so a wide pane keeps the keys' shape and centres them.
const MOST_KEY_ASPECT: f32 = 1.25;

/// The share of the pane's width the keys take beside the clicked key's shortcuts, and the share those take.
const CAPS_SHARE: f32 = 0.7;
const LIST_SHARE: f32 = 0.3;
const COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(CAPS_SHARE), ColumnWidth::fill(LIST_SHARE)];
/// The clicked key's table: the shortcut, then the command it runs.
const KEY_LIST_COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(0.35), ColumnWidth::fill(0.65)];

const KEY: PartKey = PartKey::new("key");
const MODIFIER: PartKey = PartKey::new("modifier");

/// A modifier the pane toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mod {
    Cmd,
    Ctrl,
    Alt,
    Shift,
}

impl Mod {
    fn get(self, m: Mods) -> bool {
        match self {
            Mod::Cmd => m.cmd,
            Mod::Ctrl => m.ctrl,
            Mod::Alt => m.alt,
            Mod::Shift => m.shift,
        }
    }

    fn flip(self, m: &mut Mods) {
        match self {
            Mod::Cmd => m.cmd = !m.cmd,
            Mod::Ctrl => m.ctrl = !m.ctrl,
            Mod::Alt => m.alt = !m.alt,
            Mod::Shift => m.shift = !m.shift,
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Mod::Cmd => "⌘",
            Mod::Ctrl => "⌃",
            Mod::Alt => "⌥",
            Mod::Shift => "⇧",
        }
    }

    /// The modifier's word in automation keys, the same on every platform.
    fn key_word(self) -> &'static str {
        match self {
            Mod::Cmd => "Cmd",
            Mod::Ctrl => "Ctrl",
            Mod::Alt => "Alt",
            Mod::Shift => "Shift",
        }
    }
}

/// A keycap: a key, a modifier, a key the dialog does not bind (Caps Lock, Win), or a gap.
#[derive(Clone, Copy)]
enum Cap {
    Key(Key),
    Mod(Mod),
    CapsLock,
    /// The keypad's Num Lock and its `*`, which no shortcut can use.
    NumLock,
    Star,
    /// Win on Windows, Super on Linux; a Mac has none.
    System,
    Gap,
}

type CapRow = &'static [(Cap, f32)];

const fn k(key: Key) -> (Cap, f32) {
    (Cap::Key(key), 1.0)
}

const MAIN_ROWS: [CapRow; 4] = [
    &[
        k(Key::Backtick),
        k(Key::Num1),
        k(Key::Num2),
        k(Key::Num3),
        k(Key::Num4),
        k(Key::Num5),
        k(Key::Num6),
        k(Key::Num7),
        k(Key::Num8),
        k(Key::Num9),
        k(Key::Num0),
        k(Key::Minus),
        k(Key::Equals),
        (Cap::Key(Key::Backspace), 2.0),
    ],
    &[
        (Cap::Key(Key::Tab), 1.5),
        k(Key::Q),
        k(Key::W),
        k(Key::E),
        k(Key::R),
        k(Key::T),
        k(Key::Y),
        k(Key::U),
        k(Key::I),
        k(Key::O),
        k(Key::P),
        k(Key::OpenBracket),
        k(Key::CloseBracket),
        (Cap::Key(Key::Backslash), 1.5),
    ],
    &[
        (Cap::CapsLock, 1.75),
        k(Key::A),
        k(Key::S),
        k(Key::D),
        k(Key::F),
        k(Key::G),
        k(Key::H),
        k(Key::J),
        k(Key::K),
        k(Key::L),
        k(Key::Semicolon),
        k(Key::Quote),
        (Cap::Key(Key::Enter), 2.25),
    ],
    &[
        (Cap::Mod(Mod::Shift), 2.25),
        k(Key::Z),
        k(Key::X),
        k(Key::C),
        k(Key::V),
        k(Key::B),
        k(Key::N),
        k(Key::M),
        k(Key::Comma),
        k(Key::Period),
        k(Key::Slash),
        (Cap::Mod(Mod::Shift), 2.75),
    ],
];

const FUNCTION_ROW: CapRow = &[
    k(Key::Escape),
    (Cap::Gap, 1.0),
    k(Key::F1),
    k(Key::F2),
    k(Key::F3),
    k(Key::F4),
    (Cap::Gap, 0.5),
    k(Key::F5),
    k(Key::F6),
    k(Key::F7),
    k(Key::F8),
    (Cap::Gap, 0.5),
    k(Key::F9),
    k(Key::F10),
    k(Key::F11),
    k(Key::F12),
];

const MAC_BOTTOM: CapRow = &[
    (Cap::Mod(Mod::Ctrl), 1.5),
    (Cap::Mod(Mod::Alt), 1.25),
    (Cap::Mod(Mod::Cmd), 1.5),
    (Cap::Key(Key::Space), 6.5),
    (Cap::Mod(Mod::Cmd), 1.5),
    (Cap::Mod(Mod::Alt), 1.25),
    (Cap::Mod(Mod::Ctrl), 1.5),
];

/// Off macOS the Ctrl keys are the command modifier.
const PC_BOTTOM: CapRow = &[
    (Cap::Mod(Mod::Cmd), 1.5),
    (Cap::System, 1.25),
    (Cap::Mod(Mod::Alt), 1.5),
    (Cap::Key(Key::Space), 6.5),
    (Cap::Mod(Mod::Alt), 1.5),
    (Cap::System, 1.25),
    (Cap::Mod(Mod::Cmd), 1.5),
];

/// The navigation cluster: (row, column in units, key). Row 0 is the function row.
const NAV: &[(usize, f32, Key)] = &[
    (1, 0.0, Key::Insert),
    (1, 1.0, Key::Home),
    (1, 2.0, Key::PageUp),
    (2, 0.0, Key::Delete),
    (2, 1.0, Key::End),
    (2, 2.0, Key::PageDown),
    (4, 1.0, Key::Up),
    (5, 0.0, Key::Left),
    (5, 1.0, Key::Down),
    (5, 2.0, Key::Right),
];

/// The numeric keypad: (row, column in units, cap, width, height). Its digits, `/`, `-`, `+`, `.` and Enter are the same
/// keys as the main block's, so they show the same commands.
const KEYPAD: &[(usize, f32, Cap, f32, f32)] = &[
    (1, 0.0, Cap::NumLock, 1.0, 1.0),
    (1, 1.0, Cap::Key(Key::Slash), 1.0, 1.0),
    (1, 2.0, Cap::Star, 1.0, 1.0),
    (1, 3.0, Cap::Key(Key::Minus), 1.0, 1.0),
    (2, 0.0, Cap::Key(Key::Num7), 1.0, 1.0),
    (2, 1.0, Cap::Key(Key::Num8), 1.0, 1.0),
    (2, 2.0, Cap::Key(Key::Num9), 1.0, 1.0),
    (2, 3.0, Cap::Key(Key::Plus), 1.0, 2.0),
    (3, 0.0, Cap::Key(Key::Num4), 1.0, 1.0),
    (3, 1.0, Cap::Key(Key::Num5), 1.0, 1.0),
    (3, 2.0, Cap::Key(Key::Num6), 1.0, 1.0),
    (4, 0.0, Cap::Key(Key::Num1), 1.0, 1.0),
    (4, 1.0, Cap::Key(Key::Num2), 1.0, 1.0),
    (4, 2.0, Cap::Key(Key::Num3), 1.0, 1.0),
    (4, 3.0, Cap::Key(Key::Enter), 1.0, 2.0),
    (5, 0.0, Cap::Key(Key::Num0), 2.0, 1.0),
    (5, 2.0, Cap::Key(Key::Period), 1.0, 1.0),
];

/// A binding on a key and the scope it works in.
#[derive(Clone, Debug)]
pub(crate) struct KeyHolder {
    pub holder: Holder,
    pub scope: Scope,
}

/// Who holds a key with given modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Free,
    App,
    Scoped,
    Both,
}

impl Class {
    fn of(holders: &[KeyHolder]) -> Class {
        match (holders.iter().any(|h| h.scope.is_app()), holders.iter().any(|h| !h.scope.is_app())) {
            (false, false) => Class::Free,
            (true, false) => Class::App,
            (false, true) => Class::Scoped,
            (true, true) => Class::Both,
        }
    }

    /// The theme tone a class is drawn in.
    const fn tone(self) -> Tone {
        match self {
            Class::Free => Tone::Neutral,
            Class::App => Tone::Accent,
            Class::Scoped => Tone::Warn,
            Class::Both => Tone::Bad,
        }
    }
}

type Index = HashMap<Chord, Vec<KeyHolder>>;

/// The pane's state between passes.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeyboardState {
    /// Hidden with the header's Keyboard toggle.
    pub hidden: bool,
    /// The modifiers toggled on.
    pub mods: Mods,
    /// The key whose shortcuts are listed.
    pub key: Option<Key>,
    /// Every binding by effective chord, rebuilt when the overrides change or the app shows another keymap.
    index: Option<Arc<(IndexKey, Index)>>,
}

/// What the index was built from.
#[derive(Clone, Debug)]
struct IndexKey {
    basis: KeymapBasis,
    overrides: Overrides,
}

impl KeyboardState {
    fn index(&mut self, keymap: &Keymap) -> Arc<(IndexKey, Index)> {
        if let Some(i) = self.index.as_ref().filter(|i| i.0.overrides == *keymap.overrides() && keymap.has_basis(&i.0.basis)) {
            return i.clone();
        }
        let platform = keymap.platform();
        let mut map: Index = HashMap::new();
        for b in keymap.catalog() {
            // The pane shows what a press of a key does; a hold does not change that, so the switch needs no new key.
            // A click is no key of the pane.
            for binding in keymap.bindings(&b.command) {
                let Some(chord) = binding.trigger.chord().filter(|_| !binding.trigger.is_hold()) else { continue };
                let scope = binding.scope_or(&b.scope).clone();
                let holder = Holder { command: b.command.clone(), binding };
                map.entry(chord.effective(platform)).or_default().push(KeyHolder { holder, scope });
            }
        }
        let index = Arc::new((IndexKey { basis: keymap.basis(), overrides: keymap.overrides().clone() }, map));
        self.index = Some(index.clone());
        index
    }
}

/// One cap as the pane shows it this pass.
struct CapView {
    cap: Cap,
    at: Vec2,
    width: f32,
    /// In rows: 2 for the keypad's tall `+` and Enter.
    height: f32,
    /// A key of the numeric keypad, named apart from the main block's key of the same meaning.
    keypad: bool,
    class: Class,
    /// A modifier cap that is on, or the selected key.
    marked: bool,
    legend: String,
    title: Option<String>,
    name: String,
    description: String,
}

/// What the pane reports.
#[non_exhaustive]
pub(crate) struct PaneOutput {
    pub response: Response,
    /// The key clicked this pass.
    pub key: Option<Key>,
    /// The modifier cap clicked this pass.
    pub toggled: Option<Mod>,
}

impl Outcome for PaneOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of the shortcuts dialog's keyboard pane: its keycaps and the text on them.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct KeyboardPaneStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A cap's legend and command name; their ink comes from `inks`, and from `on_ink` on a modifier that is on.
    #[style(text)]
    pub text: TextLook,
    /// The width of a key one unit wide at the pane's least size: a control's height. A wider pane draws bigger keys.
    pub step: f32,
    /// Cap fills by class, and the ink that reads on each: free, application, panel or context, both.
    pub fills: [StyleColor; 4],
    /// The ink of the text and the outline on each of `fills`, in the same order.
    pub inks: [StyleColor; 4],
    /// The fills of [`CapFill::TwoTone`], in the same order. A key held both ways takes the application fill, with
    /// the lower right half in the panel fill.
    pub two_tone_fills: [StyleColor; 4],
    /// The ink of the text and the outline on each of `two_tone_fills`.
    pub two_tone_inks: [StyleColor; 4],
    /// The raised plate of every cap, with its edge, so a cap whose fill is the dialog's own still reads as a key.
    /// Its fill comes from `fills`, and its corners are also those of the outline on a hovered or picked cap.
    pub plate: SurfaceStyle,
    /// The fill of a modifier cap that is on.
    pub on_fill: StyleColor,
    /// The ink of the text and the outline on a modifier cap that is on.
    pub on_ink: StyleColor,
}

/// The keycaps, one part each, over the layout table.
#[derive(craft_ui::contract::Component)]
#[component(sample = KeyCaps::sample)]
struct KeyCaps {
    #[common]
    common: craft_ui::contract::Common,
    caps: Vec<CapView>,
    /// The dialog's automation key, which the caps' keys sit under.
    keys: Option<std::sync::Arc<str>>,
    /// How the caps write their commands' names ([`Options::cap_names`](super::Options::cap_names)).
    names: CapNames,
    /// [`KeyboardPlace::Across`]: the keys take any width the pane is given and grow wider without growing taller
    /// than the largest keys the other placements draw, so the commands keep the room under them.
    wide: bool,
    /// [`Options::cap_fill`](super::Options::cap_fill).
    fill: CapFill,
    key: Option<Key>,
    toggled: Option<Mod>,
}

impl KeyCaps {
    /// The keycaps of an empty layout, for the registry's style measurements.
    fn sample() -> Self {
        KeyCaps {
            common: craft_ui::contract::Common::new(),
            caps: Vec::new(),
            keys: None,
            names: CapNames::Elided,
            wide: false,
            fill: CapFill::Solid,
            key: None,
            toggled: None,
        }
    }

    fn units_w(&self) -> f32 {
        if self.wide { FULL_UNITS_W } else { UNITS_W }
    }

    /// Where the keys start and the size of a key one unit wide: square, or in a [`wide`](Self::wide) pane up to a
    /// little wider than tall, the keyboard centred in the pane.
    fn frame(&self, rect: Rect) -> (Rect, Vec2) {
        let (across, down) = (rect.width() / self.units_w(), rect.height() / UNITS_H);
        let unit = if self.wide {
            let y = down.min(across);
            vec2(across.min(y * MOST_KEY_ASPECT), y)
        } else {
            Vec2::splat(across.min(down))
        };
        let spare = (rect.width() - unit.x * self.units_w()).max(0.0);
        (rect.with_min_x(rect.min.x + spare * 0.5), unit)
    }

    /// The cap's rect; a full-size keyboard's caps keep a gap on every side so neighbouring caps stand apart.
    fn cell(&self, rect: Rect, unit: Vec2, view: &CapView) -> Rect {
        let full = Rect::from_min_size(rect.min + view.at * unit, vec2(view.width * unit.x, view.height * unit.y));
        if self.wide { full.shrink((unit.y * 0.04).clamp(1.0, 3.0)) } else { full }
    }

    fn part(index: usize, view: &CapView) -> craft_behavior::PartRef {
        match view.cap {
            Cap::Key(_) => KEY.at(index as u64),
            _ => MODIFIER.at(index as u64),
        }
    }

    fn interactive(view: &CapView) -> bool {
        matches!(view.cap, Cap::Key(_) | Cap::Mod(_))
    }
}

impl Component for KeyCaps {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: craft_ui::runtime::focus::KeyUse = craft_ui::runtime::focus::KeyUse::of(Input::Pointer).with_moves();
    type Style = KeyboardPaneStyle;
    type Output = PaneOutput;

    fn style(cx: &StyleCx<'_>, _: Self::StyleKey) -> KeyboardPaneStyle {
        let classes = [Class::Free, Class::App, Class::Scoped, Class::Both];
        // The solid look of a tone: its fill and the ink that reads on it.
        let look_of = |emphasis: Emphasis, tone: Tone| {
            let look = cx.with_variant(Variant::look(emphasis, tone)).variant_look();
            (look.fill.off.rest, look.text.off.rest)
        };
        let solid = |tone: Tone| look_of(Emphasis::Solid, tone);
        let free_fill = StyleColor(cx.surface(SurfaceKind::Raised).fill);
        let free_ink = cx.ink(craft_ui::style::Ink::OnPanel);
        // Two tones: the accent for application keys, and for panel or context keys a second that reads apart from
        // it; a key held both ways shows both.
        // The second is the good tone's soft look: deep in a dark theme, pale in a light one.
        let panel = look_of(Emphasis::Soft, Tone::Good);
        let app = solid(Tone::Accent);
        // A split key's name crosses both halves, so it takes black or white, whichever reads better on both.
        let split_ink = {
            let rgba = |c: StyleColor| craft_theme::Rgba(c.0.to_srgba_unmultiplied());
            let [r, g, b, a] = craft_theme::extreme_ink([rgba(app.0), rgba(panel.0)]).0;
            StyleColor(egui::Color32::from_rgba_unmultiplied(r, g, b, a))
        };
        let two_tone = |c: Class| match c {
            Class::Free => (free_fill, free_ink),
            Class::App => app,
            Class::Both => (app.0, split_ink),
            Class::Scoped => panel,
        };
        KeyboardPaneStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            text: TextLook::new(TypeRole::Caption, craft_theme::Stateful::new(cx.ink(craft_ui::style::Ink::OnPanel))),
            step: cx.control().height,
            // A free key is a raised cap (the neutral tone's soft fill is the sunken surface, which a dialog may share); a
            // held key is the solid fill of its tone, so the classes read at a glance.
            fills: classes.map(|c| if c == Class::Free { free_fill } else { solid(c.tone()).0 }),
            inks: classes.map(|c| if c == Class::Free { free_ink } else { solid(c.tone()).1 }),
            two_tone_fills: classes.map(|c| two_tone(c).0),
            two_tone_inks: classes.map(|c| two_tone(c).1),
            plate: cx.surface(SurfaceKind::Raised),
            on_fill: solid(Tone::Info).0,
            on_ink: solid(Tone::Info).1,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // The caps keep their proportions: 18.5 units go across the pane and 6.25 down it, so the pane is as tall as
        // the width it is given makes the keys, and a wider pane draws bigger keys rather than the same keys one
        // control high. Measured at its least, the pane is 18.5 controls wide, so a key is one control; a pane given
        // less room than that takes the room it is given (down to the plot's least height), so its keys can come out
        // smaller than a control. A pane measured in a column that offers it no room still learns the height it shows
        // at, as `picture_size` has the column sweep again with the width the pane settles on.
        let step = cx.style.step;
        // The largest keys are two controls a unit; a wide pane takes any width, its keys no taller than that.
        let most = 2.0 * step;
        if self.wide {
            // A full-size keyboard's keys stand taller, so a command's name wraps over two lines above the legend.
            let most = 2.6 * step;
            return cx.picture_size(FULL_UNITS_W * step, f32::INFINITY, |width| (width / FULL_UNITS_W).min(most) * UNITS_H);
        }
        cx.picture_size(UNITS_W * step, UNITS_W * most, |width| width / UNITS_W * UNITS_H)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let (rect, unit) = self.frame(rect);
        for (at, view) in self.caps.iter().enumerate().filter(|(_, view)| Self::interactive(view)) {
            let part = cx.part(Self::part(at, view), self.cell(rect, unit, view)).sense(Sense::CLICK | Sense::FOCUS).focusable();
            if view.marked {
                part.selected();
            }
        }
        cx.roving(Roving::new(NavShape::Spatial));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for (at, view) in self.caps.iter().enumerate().filter(|(_, view)| Self::interactive(view)) {
            if cx.part_activated(Self::part(at, view)).is_some() {
                match view.cap {
                    Cap::Key(key) => self.key = Some(key),
                    Cap::Mod(m) => self.toggled = Some(m),
                    _ => {}
                }
            }
        }
    }

    fn access(&self, access: &mut Access, _cx: &Cx<'_, Self>) {
        let mut mods_seen: Vec<Mod> = Vec::new();
        for (at, view) in self.caps.iter().enumerate().filter(|(_, view)| Self::interactive(view)) {
            // `<dialog>.key.<Key>` and `<dialog>.mod.<Mod>`; a modifier's second cap, on the right, adds `.right`.
            let tail = match view.cap {
                Cap::Key(key) if view.keypad => Some(format!("keypad.{}", key.name())),
                Cap::Key(key) => Some(format!("key.{}", key.name())),
                Cap::Mod(m) => {
                    let right = mods_seen.contains(&m);
                    mods_seen.push(m);
                    Some(format!("mod.{}{}", m.key_word(), if right { ".right" } else { "" }))
                }
                _ => None,
            };
            let node = access.node(Self::part(at, view), Role::BUTTON);
            node.name = Name::Text(view.name.clone());
            node.description = Some(view.description.clone());
            if let (Some(dialog), Some(tail)) = (&self.keys, tail) {
                node.full_key(craft_ui::runtime::access::part_key(dialog, &tail));
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (rect, unit) = self.frame(cx.content_rect);
        let style = cx.style;
        let draw = ui.draw();
        for (at, view) in self.caps.iter().enumerate() {
            if matches!(view.cap, Cap::Gap) {
                continue;
            }
            let cell = self.cell(rect, unit, view);
            let (fill, ink) = if view.marked && matches!(view.cap, Cap::Mod(_)) {
                (style.on_fill, style.on_ink)
            } else if self.fill == CapFill::TwoTone {
                (style.two_tone_fills[view.class as usize], style.two_tone_inks[view.class as usize])
            } else {
                (style.fills[view.class as usize], style.inks[view.class as usize])
            };
            let shape = PaintShape::Rect(cell, style.plate.radius);
            draw.surface_styled(cell, &SurfaceStyle { fill: fill.egui(), ..style.plate });
            if self.fill == CapFill::TwoTone && view.class == Class::Both {
                // The panel half, corner to corner under the name, inside the cap's rounding.
                let r = cell.shrink(f32::from(style.plate.radius.ne).min(cell.height() * 0.25) * 0.5);
                draw.fill(&PaintShape::Polygon(vec![r.right_top(), r.right_bottom(), r.left_bottom()]), style.two_tone_fills[Class::Scoped as usize]);
            }
            if Self::interactive(view) && cx.part(Self::part(at, view)).hovered {
                draw.stroke(&shape, StrokeWidth::Medium, ink);
            }
            if view.marked && matches!(view.cap, Cap::Key(_)) {
                draw.stroke(&shape, StrokeWidth::Thick, ink);
            }
            // The names stand off the cap's edges, so a long one is cut before it touches the next key.
            let pad = (unit.y * 0.1).clamp(2.0, 4.0);
            let inner = cell.shrink2(vec2(pad, pad * 0.5));
            match self.names {
                CapNames::Elided => {
                    let (top, bottom) = inner.split_top_bottom_at_fraction(0.5);
                    if let Some(title) = &view.title {
                        draw.text(top, &TextRun::new(title.as_str()).look(&style.text).color(ink).wrap(Wrap::Elide));
                    }
                    draw.text(bottom, &TextRun::new(view.legend.as_str()).look(&style.text).color(ink).wrap(Wrap::Elide));
                }
                // The legend keeps the cap's last line; the command's name wraps over the lines above it, up to three,
                // and only a name longer than that ends in an ellipsis. A cap with no line to spare above its legend
                // shows the legend alone; its name stays in the key's accessible name.
                CapNames::Wrapped => {
                    let line = style.text.line_height(cx.env.type_sizes());
                    let (top, bottom) = inner.split_top_bottom_at_y((inner.bottom() - line).max(inner.top()));
                    if let Some(title) = view.title.as_ref().filter(|_| top.height() >= line) {
                        let lines = (2..=3_u8).rev().find(|&n| top.height() >= f32::from(n) * line).unwrap_or(1);
                        draw.text(top, &TextRun::new(title.as_str()).look(&style.text).color(ink).wrap(Wrap::Clamp(lines)));
                    }
                    draw.text(bottom, &TextRun::new(view.legend.as_str()).look(&style.text).color(ink).wrap(Wrap::Elide));
                }
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PaneOutput {
        PaneOutput { response: cx.response.clone(), key: self.key, toggled: self.toggled }
    }
}

fn mods_shown(platform: Platform) -> &'static [Mod] {
    if platform.is_mac() { &[Mod::Cmd, Mod::Ctrl, Mod::Alt, Mod::Shift] } else { &[Mod::Cmd, Mod::Alt, Mod::Shift] }
}

/// A modifier cap's word, without the glyph (which goes above it on macOS).
fn mod_word(say: &Say, m: Mod, mac: bool) -> String {
    let w = say.words();
    match (m, mac) {
        (Mod::Cmd, true) => w.command.as_str(),
        (Mod::Ctrl, true) => w.control.as_str(),
        (Mod::Alt, true) => w.option.as_str(),
        (Mod::Cmd | Mod::Ctrl, false) => w.ctrl.as_str(),
        (Mod::Alt, false) => w.alt.as_str(),
        (Mod::Shift, _) => w.shift.as_str(),
    }
    .to_owned()
}

/// A modifier's name, with its glyph on macOS.
fn mod_name(say: &Say, m: Mod, mac: bool) -> String {
    let word = mod_word(say, m, mac);
    if mac { format!("{} {word}", m.glyph()) } else { word }
}

/// The English legend printed on a key: Apple's words on macOS, PC words elsewhere. A key with a word in the
/// scope's language shows that word.
fn cap_legend(say: &Say, key: Key, platform: Platform) -> String {
    let mac = platform.is_mac();
    let printed = match (key, mac) {
        (Key::Escape, true) => "esc",
        (Key::Escape, false) => "Esc",
        (Key::Backspace, true) => "delete",
        (Key::Delete, true) => "fwd del",
        (Key::Insert, true) => "ins",
        (Key::Enter, true) => "return",
        (Key::Tab, true) => "tab",
        (Key::PageUp, true) => "page up",
        (Key::PageDown, true) => "page down",
        (Key::Home, true) => "home",
        (Key::End, true) => "end",
        (Key::Insert, false) => "Ins",
        (Key::PageUp, false) => "PgUp",
        (Key::PageDown, false) => "PgDn",
        (Key::Delete, false) => "Del",
        (Key::Space, true) => "",
        (k, _) => {
            return say.trigger(
                &Trigger::single(Chord::plain(k)),
                if matches!(k, Key::Up | Key::Down | Key::Left | Key::Right) { Platform::Mac } else { platform },
            );
        }
    };
    printed.to_owned()
}

/// The holders' names, each with its scope when that is not Application.
fn holder_texts(env: &Env<'_>, holders: &[&KeyHolder]) -> Vec<String> {
    let commands: Vec<&CommandRef> = holders.iter().map(|h| &h.holder.command).collect();
    let texts = holders.iter().zip(env.command_names(&commands)).map(|(h, label)| {
        if h.scope.is_app() {
            return label;
        }
        let scope = env.text.scope_name(env.keymap.scopes(), &h.scope);
        env.text.words().label_scope.fill(&[("label", label.as_str()), ("scope", scope.as_str())])
    });
    texts.collect()
}

/// Every cap of the layout with its colour, legend and name for `mods`.
fn cap_views(env: &Env<'_>, state: &KeyboardState, index: &Index, mods: Mods, keypad: bool) -> Vec<CapView> {
    let say = env.text;
    let platform = env.keymap.platform();
    let mac = platform.is_mac();
    let words = say.words();
    let bottom = if mac { MAC_BOTTOM } else { PC_BOTTOM };
    // (cap, place, width, height, on the keypad)
    let mut placed: Vec<(Cap, Vec2, f32, f32, bool)> = Vec::new();
    let rows = std::iter::once(FUNCTION_ROW).chain(MAIN_ROWS.iter().copied()).chain(std::iter::once(bottom));
    for (r, row) in rows.enumerate() {
        let y = r as f32 + if r > 0 { ROW_GAP } else { 0.0 };
        let mut x = 0.0;
        for &(cap, w) in row {
            placed.push((cap, vec2(x, y), w, 1.0, false));
            x += w;
        }
    }
    for &(r, col, key) in NAV {
        placed.push((Cap::Key(key), vec2(NAV_AT + col, r as f32 + ROW_GAP), 1.0, 1.0, false));
    }
    if keypad {
        for &(r, col, cap, width, height) in KEYPAD {
            placed.push((cap, vec2(KEYPAD_AT + col, r as f32 + ROW_GAP), width, height, true));
        }
    }
    placed
        .into_iter()
        .map(|(cap, at, width, height, keypad)| {
            let mut view = CapView {
                cap,
                at,
                width,
                height,
                keypad,
                class: Class::Free,
                marked: false,
                legend: String::new(),
                title: None,
                name: String::new(),
                description: String::new(),
            };
            match cap {
                Cap::Key(key) => {
                    let holders = index.get(&Chord { mods, key }.effective(platform)).map_or(&[][..], Vec::as_slice);
                    view.class = Class::of(holders);
                    let first = holders.iter().find(|h| h.scope.is_app()).or(holders.first());
                    view.title = first.map(|h| say.label_of(env.keymap, &h.holder.command));
                    view.legend = cap_legend(say, key, platform);
                    let mut spoken =
                        if mods.is_none() { say.key_word(key, platform) } else { say.trigger(&Trigger::single(Chord { mods, key }), platform) };
                    if keypad {
                        spoken = words.keypad_key.fill(&[("key", spoken.as_str())]);
                    }
                    let texts = holder_texts(env, &holders.iter().collect::<Vec<_>>());
                    let names = join_names(holders.iter().map(|h| &h.holder.command).zip(texts));
                    view.name =
                        if names.is_empty() { spoken } else { words.chord_label.fill(&[("chord", spoken.as_str()), ("label", names.as_str())]) };
                    view.description = match view.class {
                        Class::Free => words.not_assigned.as_str(),
                        Class::App => words.application.as_str(),
                        Class::Scoped => words.panel_or_context.as_str(),
                        Class::Both => words.both.as_str(),
                    }
                    .to_owned();
                    view.marked = state.key == Some(key);
                }
                Cap::Mod(m) => {
                    view.legend = mod_word(say, m, mac);
                    view.title = mac.then(|| m.glyph().to_owned());
                    view.marked = m.get(mods);
                    view.name = mod_name(say, m, mac);
                }
                Cap::CapsLock => view.legend = words.caps_lock.as_str().to_owned(),
                Cap::NumLock => view.legend = words.num_lock.as_str().to_owned(),
                Cap::Star => view.legend = "*".to_owned(),
                Cap::System => {
                    view.legend = if platform == Platform::Windows { words.win.as_str().to_owned() } else { words.super_key.as_str().to_owned() }
                }
                Cap::Gap => {}
            }
            view
        })
        .collect()
}

/// Shows the pane: the modifier toggles, the keys, the clicked key's shortcuts and Assign to Selected.
pub(crate) fn show(ui: &mut Ui, _cx: &mut BodyCx<'_>, env: &mut Env<'_>, state: &mut DialogState) {
    let say = env.text;
    let platform = env.keymap.platform();
    let mac = platform.is_mac();
    let words = say.words();
    let mut toggled = None;
    let mut picked_key = None;
    let mut go = None;
    let mut assign = false;
    let mods = state.keyboard.mods;
    let index = state.keyboard.index(env.keymap);
    // Over the commands, the legend reads under the keys it explains; under them, it heads the pane.
    let legend_below = env.options.keyboard_place != KeyboardPlace::Below;
    // Across the dialog the keys take the whole width, and the key list stands beside the table instead.
    let across = env.options.keyboard_place == KeyboardPlace::Across;
    // The legend: each word on the fill its keys take.
    let two_tone = env.options.cap_fill == CapFill::TwoTone;
    let legend = |ui: &mut Ui| {
        // Two tones name the two fills; a key held both ways shows both, so it needs no word of its own.
        let words_shown = if two_tone {
            vec![(Tone::Accent, &words.application), (Tone::Good, &words.panel_or_context), (Tone::Info, &words.modifier_on)]
        } else {
            vec![
                (Tone::Accent, &words.application),
                (Tone::Warn, &words.panel_or_context),
                (Tone::Bad, &words.both),
                (Tone::Info, &words.modifier_on),
            ]
        };
        for (tone, word) in words_shown {
            // In two tones the panel word takes the soft look its keys take.
            let emphasis = if two_tone && tone == Tone::Good { Emphasis::Soft } else { Emphasis::Solid };
            Badge::new(word.clone()).variant(Variant::look(emphasis, tone)).id_salt(("shortcuts.legend", word.as_str())).show(ui);
        }
    };
    Stack::new().fill_width().show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let layout = if mac { &words.keyboard_us_macos } else { &words.keyboard_us };
            Text::new(layout.clone()).show(ui);
            for &m in mods_shown(platform) {
                let mut on = m.get(mods);
                ToggleButton::new(mod_name(say, m, mac), Bind::bound(&mut on)).id_salt(("shortcuts.mod", m.glyph())).show(ui);
                if on != m.get(mods) {
                    toggled = Some(m);
                }
            }
            if !legend_below {
                legend(ui);
            }
        });
        let mut keys = |ui: &mut Ui| {
            let caps = KeyCaps {
                common: craft_ui::contract::Common::new(),
                caps: cap_views(env, &state.keyboard, &index.1, mods, across),
                keys: env.key.clone(),
                names: env.options.cap_names,
                wide: across,
                fill: env.options.cap_fill,
                key: None,
                toggled: None,
            };
            let pane = caps.id_salt("shortcuts.keyboardCaps").sizing(Sizing::FillWidth).show(ui);
            picked_key = pane.key;
            toggled = toggled.or(pane.toggled);
        };
        if across {
            Stack::new().fill_width().show(ui, |ui, _| keys(ui));
        } else {
            // The keys take most of the width; the clicked key's shortcuts the rest, under the keys' own height.
            Grid::new(&COLUMNS).fill_width().show(ui, |ui, _| {
                Stack::new().fill_width().show(ui, |ui, _| keys(ui));
                Stack::new().fill_width().show(ui, |ui, _| key_list(ui, env, state, &index.1, mods, &mut go, &mut assign));
            });
        }
        if legend_below {
            Row::new().show(ui, |ui, _| legend(ui));
        }
    });
    if let Some(m) = toggled {
        m.flip(&mut state.keyboard.mods);
    }
    if let Some(key) = picked_key {
        state.keyboard.key = Some(key);
    }
    act(env, state, mods, go, assign);
}

/// The clicked key's shortcuts and Assign to Selected on their own, for [`KeyboardPlace::Across`], where they head the
/// detail pane's column.
pub(crate) fn key_section(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState) {
    let mods = state.keyboard.mods;
    let index = state.keyboard.index(env.keymap);
    let mut go = None;
    let mut assign = false;
    // A key held by many commands scrolls within its share of the column, so the detail pane under it keeps its controls.
    craft_ui::layout_components::Row::new().sizing(Sizing::FillWidth).most_height(craft_ui::contract::MostHeight::Share(KEY_SECTION_SHARE)).show(
        ui,
        |ui, _| {
            Stack::new()
                .fill()
                .scroll(craft_ui::contract::Scroll::vertical())
                .show(ui, |ui, _| key_list(ui, env, state, &index.1, mods, &mut go, &mut assign));
        },
    );
    let go_chosen = go.is_some();
    act(env, state, mods, go, assign);
    // The table drew before this column: a command chosen here reveals its row the next time the table draws.
    if go_chosen {
        state.reveal_next = true;
        ui.ctx().request_repaint();
    }
}

/// The most of its column the key list beside the commands takes (`KeyboardPlace::Across`); it scrolls past that.
const KEY_SECTION_SHARE: f32 = 0.4;

/// Goes to the command a key's link named, or gives the selected command the clicked key with `mods`.
fn act(env: &mut Env<'_>, state: &mut DialogState, mods: Mods, go: Option<CommandRef>, assign: bool) {
    if let Some(c) = go {
        state.go_to(env, &c);
    }
    if assign && let (Some(command), Some(key)) = (state.selected.clone(), state.keyboard.key) {
        let trigger = Trigger::single(Chord { mods, key });
        let binding = match &state.context {
            Some(scope) => Binding::in_scope(trigger, scope.clone()),
            None => Binding::new(trigger),
        };
        state.stop_recording();
        state.commit(env, &command, None, binding);
    }
}

/// The clicked key's shortcuts with any modifiers, and Assign to Selected.
fn key_list(ui: &mut Ui, env: &Env<'_>, state: &DialogState, index: &Index, mods: Mods, go: &mut Option<CommandRef>, assign: &mut bool) {
    let say = env.text;
    let words = say.words();
    let platform = env.keymap.platform();
    let Some(key) = state.keyboard.key else {
        Text::new(words.click_a_key_to_see_its.clone()).shade(craft_ui::display::Shade::Muted).sizing(Sizing::FillWidth).show(ui);
        return;
    };
    Text::new(words.key_key.fill(&[("key", say.key_word(key, platform).as_str())])).show(ui);
    if env.options.editable {
        let chord = say.trigger(&Trigger::single(Chord { mods, key }), platform);
        let selected = state.selected.clone().filter(|c| env.keymap.bindable(c).is_some());
        let tip = match &selected {
            Some(c) => super::words::around_chord(
                say.rtl(),
                &words.assign_chord_to_label.fill(&[("chord", chord.as_str()), ("label", say.label_of(env.keymap, c).as_str())]),
                &chord,
            ),
            None => words.select_a_command_first.as_str().to_owned(),
        };
        let button = Button::new(words.assign_to_selected.clone()).id_salt("shortcuts.assignKey").enabled(selected.is_some()).tooltip(tip).show(ui);
        if clicked(&button) {
            *assign = true;
        }
    }
    let mut entries: Vec<(Chord, &KeyHolder)> =
        index.iter().filter(|(c, _)| c.key == key).flat_map(|(c, hs)| hs.iter().map(move |h| (*c, h))).collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.holder.command.id.cmp(&b.1.holder.command.id)));
    if entries.is_empty() {
        Text::new(words.nothing_uses_this_key.clone()).shade(craft_ui::display::Shade::Muted).show(ui);
        return;
    }
    let current = Chord { mods, key }.effective(platform);
    let names = holder_texts(env, &entries.iter().map(|(_, holder)| *holder).collect::<Vec<_>>());
    // A table under headings: each shortcut on the key, and the command it runs, the held modifiers' row in full ink.
    Grid::new(&KEY_LIST_COLUMNS).fill_width().show(ui, |ui, _| {
        Text::new(words.shortcut.clone()).shade(craft_ui::display::Shade::Muted).id_salt("shortcuts.keyListShortcut").show(ui);
        Text::new(words.command.clone()).shade(craft_ui::display::Shade::Muted).id_salt("shortcuts.keyListCommand").show(ui);
        for (at, ((chord, holder), name)) in entries.iter().zip(&names).enumerate() {
            let text = say.trigger(&holder.holder.binding.trigger, platform);
            let shade = if *chord == current { craft_ui::display::Shade::Normal } else { craft_ui::display::Shade::Muted };
            Text::new(text).shade(shade).id_salt(("shortcuts.keyChord", at)).show(ui);
            if clicked(&craft_ui::buttons::Link::new(name.clone()).wrap(Wrap::Wrap).id_salt(("shortcuts.keyHolder", at)).show(ui)) {
                *go = Some(holder.holder.command.clone());
            }
        }
    });
}
