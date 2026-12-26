//! The on-screen keyboard pane (`Options::keyboard`): a US ANSI layout coloured by who holds each key with the
//! chosen modifiers, modifier toggles, the shortcuts of the clicked key and Assign to Selected. With
//! [`Options::keyboard_live`](super::Options::keyboard_live) it also answers the real keyboard.

use std::collections::HashMap;
use std::sync::Arc;

use craft_behavior::ColumnWidth;
use craft_behavior::edit_history::Step;
use craft_behavior::nav::NavShape;
use craft_behavior::{EditCommand, Metrics, PartKey, Roving, Sense};
use craft_keymap::{Binding, Chord, CommandRef, Holder, Key, Keymap, Mods, Overrides, Platform, Scope, Trigger};
use craft_theme::Variant;
use craft_theme::variant::{Emphasis, Tone};
use craft_ui::buttons::{Button, ToggleButton};
use craft_ui::contract::{
    Access, Bind, BodyCx, Component, Cx, Focus as _, Input, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role,
    Show as _, ShowContainer as _, Sizing, clicked,
};
use craft_ui::display::{Badge, Text};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::primitives::{PaintShape, StrokeWidth, TextRun, Wrap};
use craft_ui::runtime::commands::{self, EditCommands, FireSource};
use craft_ui::runtime::focus::{EditSet, KeyUse};
use craft_ui::runtime::motion::Animate as _;
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceKind, SurfaceStyle, TextLook, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Response, Ui, Vec2, vec2};

use super::state::{DialogState, Env, Target};
use super::words::Say;
use super::{CapNames, KeyboardPlace};

/// The keyboard's width and height in key units: 15 for the main block, a gap, 3 for the navigation cluster; six
/// rows and the gap under the function row.
const UNITS_W: f32 = 18.5;
const UNITS_H: f32 = 6.25;
/// The gap under the function row, in key units.
const ROW_GAP: f32 = 0.25;
/// Where the navigation cluster starts, in key units.
const NAV_AT: f32 = 15.5;

/// The share of the pane's width the keys take beside the clicked key's shortcuts, and the share those take.
const CAPS_SHARE: f32 = 0.7;
const LIST_SHARE: f32 = 0.3;
const COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(CAPS_SHARE), ColumnWidth::fill(LIST_SHARE)];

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
    /// A key of the live pane selected a command after the table was drawn: the next pass brings its row into view.
    pub reveal: bool,
    /// The Undo and Redo steps the dialog took this pass: the presses that asked for them are no keys of the live pane.
    pub stepped: Vec<Step>,
    /// Where the live pane's toggles' row and keys were drawn last.
    rects: Option<[Rect; 2]>,
    /// Every binding by effective chord, rebuilt when the overrides change.
    index: Option<Arc<(Overrides, Index)>>,
}

impl KeyboardState {
    /// Whether `at` is on the live pane's toggles or keys, where a press is part of recording a shortcut.
    pub(crate) fn holds(&self, at: Pos2) -> bool {
        !self.hidden && self.rects.is_some_and(|rects| rects.iter().any(|rect| rect.contains(at)))
    }

    fn index(&mut self, keymap: &Keymap) -> Arc<(Overrides, Index)> {
        if let Some(i) = self.index.as_ref().filter(|i| i.0 == *keymap.overrides()) {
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
        let index = Arc::new((keymap.overrides().clone(), map));
        self.index = Some(index.clone());
        index
    }
}

/// One cap as the pane shows it this pass.
struct CapView {
    cap: Cap,
    at: Vec2,
    width: f32,
    class: Class,
    /// A modifier cap that is on, or the selected key.
    marked: bool,
    legend: String,
    title: Option<String>,
    name: String,
    description: String,
}

/// A key clicked or pressed, and the modifiers of its own press when it came as a key press: the others take the ones
/// shown.
type Pick = (Key, Option<egui::Modifiers>);

/// What the pane reports.
#[non_exhaustive]
pub(crate) struct PaneOutput {
    pub response: Response,
    /// The keys clicked or pressed this pass, in order.
    pub picks: Vec<Pick>,
    /// The modifier cap clicked this pass.
    pub toggled: Option<Mod>,
}

impl Outcome for PaneOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of the pane.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub(crate) struct PaneStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    #[style(text)]
    text: TextLook,
    /// The height of one line of the caps' text.
    line: f32,
    /// The step one key unit is: a control's height.
    step: f32,
    radius: CornerRadius,
    /// Cap fills by class, and the ink that reads on each: free, application, panel or context, both.
    fills: [StyleColor; 4],
    inks: [StyleColor; 4],
    /// The raised plate of every cap, with its edge, so a cap whose fill is the dialog's own still reads as a key.
    plate: SurfaceStyle,
    /// A modifier cap that is on.
    on_fill: StyleColor,
    on_ink: StyleColor,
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
    /// [`Options::keyboard_live`](super::Options::keyboard_live): a press on a key focuses it, and a key pressed on the
    /// real keyboard while the caps have the focus counts as a click on its cap.
    live: bool,
    /// A shortcut is being recorded: a press on a key leaves the focus with the recorder.
    recording: bool,
    /// Control is held on a live pane on a Mac, where a Control-click arrives as a secondary click: the caps take that
    /// too. Only then, so that they offer no context menu otherwise.
    control_click: bool,
    picks: Vec<Pick>,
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
            live: false,
            recording: false,
            control_click: false,
            picks: Vec::new(),
            toggled: None,
        }
    }

    fn unit(rect: Rect) -> f32 {
        (rect.width() / UNITS_W).min(rect.height() / UNITS_H)
    }

    fn cell(rect: Rect, unit: f32, view: &CapView) -> Rect {
        Rect::from_min_size(rect.min + view.at * unit, vec2(view.width * unit, unit))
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

    /// The drawn keys pressed on the real keyboard this pass, in order: the key each press typed, else the one at its
    /// place. The keys that move the focus or work the dialog are taken before they reach here.
    fn pressed_keys(&self, ui: &egui::Context) -> Vec<Pick> {
        let drawn = |key: &Key| self.caps.iter().any(|view| matches!(view.cap, Cap::Key(cap) if cap == *key));
        ui.input(|i| {
            let pressed = i.events.iter().filter_map(|event| {
                // design: allow[contract/keys](the live keyboard looks up whichever key is pressed: no intent carries it and a claim would take it from its command)
                let egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers } = event else { return None };
                let key = Key::from_egui(*key).filter(drawn).or_else(|| physical_key.and_then(Key::from_egui).filter(drawn))?;
                Some((key, Some(*modifiers)))
            });
            pressed.collect()
        })
    }
}

impl Component for KeyCaps {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_moves();
    type Style = PaneStyle;
    type Output = PaneOutput;

    fn keys(&self) -> KeyUse {
        // Copy, Cut and Paste are no key presses to an app: the live caps ask for them as edit commands.
        let edits = EditSet::NONE.with(EditCommand::Cut).with(EditCommand::Copy).with(EditCommand::Paste);
        if self.live { Self::KEYS.with_edits(edits) } else { Self::KEYS }
    }

    fn style(cx: &StyleCx<'_>, _: Self::StyleKey) -> PaneStyle {
        let classes = [Class::Free, Class::App, Class::Scoped, Class::Both];
        // The solid look of a tone: its fill and the ink that reads on it.
        let solid = |tone: Tone| {
            let look = cx.with_variant(Variant::look(Emphasis::Solid, tone)).variant_look();
            (look.fill.off.rest, look.text.off.rest)
        };
        PaneStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            text: TextLook::new(TypeRole::Caption, craft_theme::Stateful::new(cx.ink(craft_ui::style::Ink::OnPanel))),
            line: cx.tokens.typography.get(TypeRole::Caption).line_height,
            step: cx.control().height,
            radius: cx.surface(craft_ui::style::SurfaceKind::Raised).radius,
            // A free key is a raised cap (the neutral tone's soft fill is the sunken surface, which a dialog may share); a
            // held key is the solid fill of its tone, so the classes read at a glance.
            fills: classes.map(|c| if c == Class::Free { StyleColor(cx.surface(SurfaceKind::Raised).fill) } else { solid(c.tone()).0 }),
            inks: classes.map(|c| if c == Class::Free { cx.ink(craft_ui::style::Ink::OnPanel) } else { solid(c.tone()).1 }),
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
        cx.picture_size(UNITS_W * step, 2.0 * UNITS_W * step, |width| width / UNITS_W * UNITS_H)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let unit = Self::unit(rect);
        for (at, view) in self.caps.iter().enumerate().filter(|(_, view)| Self::interactive(view)) {
            let focus = if self.live && !self.recording { Sense::FOCUS | Sense::TAKE_FOCUS } else { Sense::FOCUS };
            let context = if self.control_click { Sense::CONTEXT_CLICK } else { Sense::CLICK };
            let part = cx.part(Self::part(at, view), Self::cell(rect, unit, view)).sense(Sense::CLICK | context | focus).focusable();
            if view.marked {
                part.selected();
            }
        }
        cx.roving(Roving::new(NavShape::Spatial));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.live && cx.response.has_focus() {
            // With Shift alone held they are Shift+Delete and Shift+Insert, which Windows sends as Cut and Paste.
            let held = cx.response.ctx.input(|i| i.modifiers);
            let shift_only = held.shift && !held.command && !held.ctrl && !held.alt;
            // An edit command carries no modifiers and no place among the key presses: these come first, as shown.
            while let Some(edit) = cx.intents().take_edit() {
                let key = match edit {
                    EditCommand::Cut if shift_only => Key::Delete,
                    EditCommand::Cut => Key::X,
                    EditCommand::Copy => Key::C,
                    EditCommand::Paste if shift_only => Key::Insert,
                    EditCommand::Paste => Key::V,
                    _ => continue,
                };
                self.picks.push((key, None));
            }
            self.picks.extend(self.pressed_keys(&cx.response.ctx));
        }
        for (at, view) in self.caps.iter().enumerate().filter(|(_, view)| Self::interactive(view)) {
            if let Some(source) = cx.part_activated(Self::part(at, view)) {
                // Only a primary press moves the focus by itself: a Mac Control-click has to ask for it.
                if self.control_click && !self.recording && source == FireSource::Pointer {
                    cx.focus_part(Self::part(at, view));
                }
                match view.cap {
                    Cap::Key(key) => self.picks.push((key, None)),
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
        let unit = Self::unit(cx.rect);
        let style = cx.style;
        let draw = ui.draw();
        for (at, view) in self.caps.iter().enumerate() {
            if matches!(view.cap, Cap::Gap) {
                continue;
            }
            let cell = Self::cell(cx.rect, unit, view);
            let (fill, ink) = if view.marked && matches!(view.cap, Cap::Mod(_)) {
                (style.on_fill, style.on_ink)
            } else {
                (style.fills[view.class as usize], style.inks[view.class as usize])
            };
            let shape = PaintShape::Rect(cell, style.radius);
            draw.surface_styled(cell, &SurfaceStyle { fill: fill.egui(), ..style.plate });
            if Self::interactive(view) && cx.part(Self::part(at, view)).hovered {
                draw.stroke(&shape, StrokeWidth::Medium, ink);
            }
            if view.marked && matches!(view.cap, Cap::Key(_)) {
                draw.stroke(&shape, StrokeWidth::Thick, ink);
            }
            // The names stand off the cap's edges, so a long one is cut before it touches the next key.
            let pad = (unit * 0.1).clamp(2.0, 4.0);
            let inner = cell.shrink2(vec2(pad, pad * 0.5));
            match self.names {
                CapNames::Elided => {
                    let (top, bottom) = inner.split_top_bottom_at_fraction(0.5);
                    if let Some(title) = &view.title {
                        draw.text(top, &TextRun::new(title.as_str()).role(style.text.role).color(ink).wrap(Wrap::Elide));
                    }
                    draw.text(bottom, &TextRun::new(view.legend.as_str()).role(style.text.role).color(ink).wrap(Wrap::Elide));
                }
                // The legend keeps the cap's last line; the command's name wraps over the lines above it, up to three,
                // and only a name longer than that ends in an ellipsis. A cap with no line to spare above its legend
                // shows the legend alone; its name stays in the key's accessible name.
                CapNames::Wrapped => {
                    let (top, bottom) = inner.split_top_bottom_at_y((inner.bottom() - style.line).max(inner.top()));
                    if let Some(title) = view.title.as_ref().filter(|_| top.height() >= style.line) {
                        let lines = (2..=3_u8).rev().find(|&n| top.height() >= f32::from(n) * style.line).unwrap_or(1);
                        draw.text(top, &TextRun::new(title.as_str()).role(style.text.role).color(ink).wrap(Wrap::Clamp(lines)));
                    }
                    draw.text(bottom, &TextRun::new(view.legend.as_str()).role(style.text.role).color(ink).wrap(Wrap::Elide));
                }
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PaneOutput {
        PaneOutput { response: cx.response.clone(), picks: self.picks, toggled: self.toggled }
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

/// The holder's label, with its scope when that is not Application.
fn holder_text(say: &Say, keymap: &Keymap, h: &KeyHolder) -> String {
    let label = say.label_of(keymap, &h.holder.command);
    if h.scope.is_app() {
        label
    } else {
        say.words().label_scope.fill(&[("label", label.as_str()), ("scope", say.scope_name(keymap.scopes(), &h.scope).as_str())])
    }
}

/// Every cap of the layout with its colour, legend and name for `mods`.
fn cap_views(env: &Env<'_>, state: &KeyboardState, index: &Index, mods: Mods) -> Vec<CapView> {
    let say = env.text;
    let platform = env.keymap.platform();
    let mac = platform.is_mac();
    let words = say.words();
    let bottom = if mac { MAC_BOTTOM } else { PC_BOTTOM };
    let mut placed: Vec<(Cap, Vec2, f32)> = Vec::new();
    let rows = std::iter::once(FUNCTION_ROW).chain(MAIN_ROWS.iter().copied()).chain(std::iter::once(bottom));
    for (r, row) in rows.enumerate() {
        let y = r as f32 + if r > 0 { ROW_GAP } else { 0.0 };
        let mut x = 0.0;
        for &(cap, w) in row {
            placed.push((cap, vec2(x, y), w));
            x += w;
        }
    }
    for &(r, col, key) in NAV {
        placed.push((Cap::Key(key), vec2(NAV_AT + col, r as f32 + ROW_GAP), 1.0));
    }
    placed
        .into_iter()
        .map(|(cap, at, width)| {
            let mut view = CapView {
                cap,
                at,
                width,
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
                    let spoken =
                        if mods.is_none() { say.key_word(key, platform) } else { say.trigger(&Trigger::single(Chord { mods, key }), platform) };
                    let mut names: Vec<String> = Vec::new();
                    for h in holders {
                        let t = holder_text(say, env.keymap, h);
                        if !names.contains(&t) {
                            names.push(t);
                        }
                    }
                    view.name = if names.is_empty() {
                        spoken
                    } else {
                        words.chord_label.fill(&[("chord", spoken.as_str()), ("label", names.join(", ").as_str())])
                    };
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
pub(crate) fn show(ui: &mut Ui, cx: &mut BodyCx<'_>, env: &mut Env<'_>, state: &mut DialogState) {
    let say = env.text;
    let platform = env.keymap.platform();
    let mac = platform.is_mac();
    let words = say.words();
    let mut toggled = None;
    let mut picks = Vec::new();
    let mut go = None;
    let mut assign = false;
    let live = env.options.keyboard_live;
    // The toggles keep their own state; what is held counts with them until it is let go.
    let toggles = state.keyboard.mods;
    let mods = if live { with_held(toggles, ui.input(|i| Mods::from_egui(&i.modifiers, platform))) } else { toggles };
    let recording = state.is_recording();
    let mut drawn: Option<[Rect; 2]> = None;
    let index = state.keyboard.index(env.keymap);
    // Over the commands, the legend reads under the keys it explains; under them, it heads the pane.
    let legend_below = env.options.keyboard_place == KeyboardPlace::Above;
    // The legend: each word on the solid fill its keys take.
    let legend = |ui: &mut Ui| {
        for (tone, word) in
            [(Tone::Accent, &words.application), (Tone::Warn, &words.panel_or_context), (Tone::Bad, &words.both), (Tone::Info, &words.modifier_on)]
        {
            Badge::new(word.clone()).variant(Variant::look(Emphasis::Solid, tone)).id_salt(("shortcuts.legend", word.as_str())).show(ui);
        }
    };
    Stack::new().fill_width().show(ui, |ui, _| {
        let toggle_row = Row::new().show(ui, |ui, _| {
            let layout = if mac { &words.keyboard_us_macos } else { &words.keyboard_us };
            Text::new(layout.clone()).show(ui);
            for &m in mods_shown(platform) {
                let mut on = m.get(toggles);
                ToggleButton::new(mod_name(say, m, mac), Bind::bound(&mut on)).id_salt(("shortcuts.mod", m.glyph())).show(ui);
                if on != m.get(toggles) {
                    toggled = Some(m);
                }
            }
            if !legend_below {
                legend(ui);
            }
        });
        // The keys take most of the width; the clicked key's shortcuts the rest, under the keys' own height.
        Grid::new(&COLUMNS).fill_width().show(ui, |ui, _| {
            Stack::new().fill_width().show(ui, |ui, _| {
                let caps = KeyCaps {
                    common: craft_ui::contract::Common::new(),
                    caps: cap_views(env, &state.keyboard, &index.1, mods),
                    keys: env.key.clone(),
                    names: env.options.cap_names,
                    live,
                    recording,
                    control_click: live && mac && ui.input(|i| i.modifiers.ctrl),
                    picks: Vec::new(),
                    toggled: None,
                };
                let pane = caps.id_salt("shortcuts.keyboardCaps").sizing(Sizing::FillWidth).show(ui);
                picks = pane.picks;
                toggled = toggled.or(pane.toggled);
                // The toggles' row can be wider than the keys' column, so it has a rectangle of its own.
                let keys = Rect::from_x_y_ranges(ui.max_rect().x_range().union(pane.response.rect.x_range()), pane.response.rect.y_range());
                drawn = Some([toggle_row.response().rect, keys]);
            });
            Stack::new().fill_width().show(ui, |ui, _| key_list(ui, env, state, &index.1, mods, &mut go, &mut assign));
        });
        if legend_below {
            Row::new().show(ui, |ui, _| legend(ui));
        }
    });
    if !ui.is_sizing_pass() {
        state.keyboard.rects = drawn.filter(|_| live);
    }
    if let Some(m) = toggled {
        m.flip(&mut state.keyboard.mods);
    }
    let mut stepped = state.keyboard.stepped.clone();
    for (key, own) in picks {
        // A modifier let go, or pressed, before this pass was not part of the press.
        let chord = Chord { mods: own.map_or(mods, |own| with_held(toggles, Mods::from_egui(&own, platform))), key };
        if let Some(own) = own
            && took_step(ui.ctx(), platform, &mut stepped, Chord { mods: Mods::from_egui(&own, platform), key })
        {
            continue;
        }
        if live {
            pick(cx, env, state, &index.1, chord);
        } else {
            state.keyboard.key = Some(key);
        }
    }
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

/// The toggled modifiers together with the held ones.
fn with_held(toggled: Mods, held: Mods) -> Mods {
    Mods { cmd: toggled.cmd || held.cmd, ctrl: toggled.ctrl || held.ctrl, alt: toggled.alt || held.alt, shift: toggled.shift || held.shift }
}

/// Whether the dialog took an Undo or Redo step for a press of `chord`; each step taken answers for one press.
fn took_step(ctx: &egui::Context, platform: Platform, stepped: &mut Vec<Step>, chord: Chord) -> bool {
    let trigger = Trigger::single(chord).effective(platform);
    let asks = |step: &Step| {
        let command = match step {
            Step::Undo => EditCommands::Undo,
            Step::Redo => EditCommands::Redo,
            _ => return false,
        };
        commands::bindings(ctx, &command.into()).iter().any(|binding| binding.trigger.effective(platform) == trigger)
    };
    let at = stepped.iter().position(asks);
    if let Some(at) = at {
        stepped.remove(at);
    }
    at.is_some()
}

/// A key of the live pane, clicked or pressed: the shortcut being recorded takes it. Otherwise its shortcuts are listed,
/// and the command it runs with these modifiers, an application one first, is selected and brought into view.
fn pick(cx: &mut BodyCx<'_>, env: &mut Env<'_>, state: &mut DialogState, index: &Index, chord: Chord) {
    if let Some(recording) = &state.recording {
        // A Mouse cell records buttons; to it a Delete would mean removing the click it records over.
        if !matches!(recording.target, Target::ClickCell { .. }) {
            state.feed(env, &[chord], cx.now());
            if let Some(at) = state.wake() {
                cx.wake_at(at);
            }
        }
        return;
    }
    state.keyboard.key = Some(chord.key);
    let held = index.get(&chord.effective(env.keymap.platform())).map_or(&[][..], Vec::as_slice);
    let listed = |h: &&KeyHolder| env.keymap.bindable(&h.holder.command).is_some_and(|b| env.options.visible.is_none_or(|f| f(b)));
    let first = held.iter().filter(listed).find(|h| h.scope.is_app()).or_else(|| held.iter().find(listed));
    if let Some(command) = first.map(|h| h.holder.command.clone()) {
        state.go_to(env, &command);
        state.keyboard.reveal = true;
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
    if env.options.editable && env.options.keyboard_assign {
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
    for (at, (chord, holder)) in entries.iter().enumerate() {
        Row::new().show(ui, |ui, _| {
            let text = say.trigger(&holder.holder.binding.trigger, platform);
            let shade = if *chord == current { craft_ui::display::Shade::Normal } else { craft_ui::display::Shade::Muted };
            Text::new(text).shade(shade).id_salt(("shortcuts.keyChord", at)).show(ui);
            if clicked(&craft_ui::buttons::Link::new(holder_text(say, env.keymap, holder)).id_salt(("shortcuts.keyHolder", at)).show(ui)) {
                *go = Some(holder.holder.command.clone());
            }
        });
    }
}
