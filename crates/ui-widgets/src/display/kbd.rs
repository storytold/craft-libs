//! `Kbd`: a key chord as text, plain or one keycap per key.

use super::words::DisplayWords;
use crate::contract::{Access, Common, Component, Cx, MeasureCx, Meta as _, Name, PaintUi, Props, Role, Styled as _, WordSetCx as _};
use crate::primitives::{ChordText, TextRun};
use crate::runtime::commands::{CommandRef, ResolvedCommand};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, LetterCase, StyleColor, StyleCx, SurfaceKind, SurfaceLook, TextLook, TypeRole, grown};
use craft_behavior::{Flow, Insets, Metrics, Sense};
use craft_host::target::Os;
use craft_keymap::{Chord, Layout, ReturnGlyph, Trigger};
use craft_theme::Stateful;
use egui::{Rect, Response, Vec2, pos2};
use std::borrow::Cow;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a chord.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct KbdStyle {
    /// The raised box of one keycap; the chord as text and the row of keycaps have none.
    #[style(surface)]
    pub keycap: Option<SurfaceLook>,
    /// Padding around the chord and the least size. The room around the text of one keycap is `key_pad`, the gap between
    /// keycaps `key_gap`. In the keycap form an adjustment of the scope pads each key by as much as the chord.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The keys. In the keycap form each key is a `Kbd` of its own, which an adjustment of the scope reaches and one of the
    /// instance does not.
    #[style(text)]
    pub text: TextLook,
    /// Around the text of one keycap.
    pub key_pad: Insets,
    /// Between keycaps.
    pub key_gap: f32,
    /// What each keycap's own style adds around its `key_pad`, and its least size.
    #[style(closed = "it is the `metrics` of the keys, which an adjustment of the scope changes with the chord's")]
    keys: Metrics,
}

impl KbdStyle {
    /// The height of a chord shown as text in `cx`, in `role` (`None` for the chord's own), where an app's adjustment makes it
    /// higher than the tokens do, else 0 ([`grown`]): a component that shows a chord beside its label grows with it.
    pub(crate) fn grown_height(cx: &StyleCx<'_>, role: Option<TypeRole>) -> f32 {
        if !cx.adjusts::<KbdStyle>() {
            return 0.0;
        }
        let height = |style: &KbdStyle| {
            let metrics = &style.metrics;
            let line = style.text.line_height(&cx.tokens.typography);
            (line + metrics.padding.top + metrics.padding.bottom).max(metrics.min_size.y)
        };
        let own = Kbd::style(cx, Kbd { text_role: role, ..Kbd::new(Label::Empty) }.style_key());
        let own_height = height(&own);
        grown(height(&cx.adjusted_style(own)), own_height)
    }

    /// The height of a chord in keycaps in `cx`: by the tokens, and as an app's adjustments make it. A component that shows
    /// keycaps grows by the second where it is more than the first ([`grown`]).
    pub fn keycaps_height(cx: &StyleCx<'_>) -> (f32, f32) {
        let height = |style: &KbdStyle, keys: &Metrics| {
            let metrics = &style.metrics;
            let line = style.text.line_height(&cx.tokens.typography);
            (style.key_box(Vec2::new(0.0, line), keys).y + metrics.padding.top + metrics.padding.bottom).max(metrics.min_size.y)
        };
        let own = Kbd::style(cx, Kbd::new(Label::Empty).keycap(true).style_key());
        let own_height = height(&own, &Metrics::new());
        let adjusted = cx.adjusted_style(own);
        (own_height, height(&adjusted, &adjusted.keys))
    }

    /// The box of a keycap around a text of size `text`, where the key's own style adds `keys`.
    fn key_box(&self, text: Vec2, keys: &Metrics) -> Vec2 {
        let around = |pad: &Insets| Vec2::new(pad.start + pad.end, pad.top + pad.bottom);
        (text + around(&self.key_pad) + around(&keys.padding)).max(keys.min_size)
    }
}

/// What a chord shows: one text per key, and whether they are written without a separator (macOS symbols).
struct Keys {
    parts: Vec<String>,
    glued: bool,
}

impl Keys {
    fn text(&self) -> String {
        self.parts.join(if self.glued { "" } else { "+" })
    }
}

/// The keys of a chord a caller wrote as text: `Shift+Click`, `Ctrl++`. A `+` with no key before it is the key.
fn written_keys(text: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if c == '+' && !current.is_empty() {
            keys.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        keys.push(current);
    }
    keys
}

/// How [`Kbd::text`] writes a trigger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChordWrite {
    /// The glyph a Mac shows for Return.
    pub return_glyph: ReturnGlyph,
}

impl ChordWrite {
    /// Return shown as `glyph` on a Mac.
    #[must_use]
    pub fn return_glyph(mut self, glyph: ReturnGlyph) -> Self {
        self.return_glyph = glyph;
        self
    }
}

/// A key chord. It shows the chord of the bound command in the platform's notation (`Ctrl+Shift+S`, `⇧⌘S`); with
/// no command it shows the text it was given, written by the caller. A chord keeps its left-to-right order under
/// right-to-left. The keycap form draws each key in its own small raised box. AccessKit reports a label with the
/// chord, spoken for a command's chord (`Ctrl+Option+Shift+Cmd+K`).
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Kbd {
    #[common]
    common: Common,
    chord: Label,
    /// The chord of `Kbd::chord`, shown in the platform's notation with this language's key names.
    shown: Option<Chord>,
    /// Draws each key in a raised box, for help pages and the command palette.
    #[style_key]
    #[prop]
    keycap: bool,
    /// The keys' type role in place of the caption's: a chord that sits on a line of other text and reads at its size,
    /// as a menu row's shortcut does at the row label's.
    #[style_key]
    #[prop]
    text_role: Option<TypeRole>,
    /// The keys are slanted, as a menu row's shortcut reads apart from its label in a menu that asks for it.
    #[prop]
    slanted: bool,
    /// One key of the keycap form: the box itself.
    #[style_key]
    single: bool,
    /// The room around the text of one key of the keycap form, as the chord it belongs to gives it.
    key_pad: Insets,
    /// The look of the text the chord is set with (`set_in`).
    host: Option<TextLook>,
}

impl Kbd {
    /// A chord written as `chord`, which is also its accessible name.
    pub fn new(chord: impl Into<Label>) -> Self {
        let chord = chord.into();
        Kbd {
            common: Common::new(),
            chord: chord.clone(),
            shown: None,
            keycap: false,
            text_role: None,
            slanted: false,
            single: false,
            key_pad: Insets::uniform(0.0),
            host: None,
        }
        .label(chord)
    }

    /// `text` as the run a chord's keys are set in: in `look`, slanted when the chord is.
    fn run<'t>(&self, text: &'t ChordText, look: &TextLook) -> TextRun<'t> {
        let mut run = text.run().look(look);
        if self.slanted {
            for span in &mut run.spans {
                span.italic = true;
            }
        }
        run
    }

    /// `chord` in the platform's notation, each key from `Chord::parts_for` with the key-cap words of
    /// `DisplayWords`; a screen reader hears `Chord::spoken`.
    pub fn chord(chord: Chord) -> Self {
        Kbd { shown: Some(chord), ..Kbd::new(Label::Empty) }
    }

    /// `trigger` as one text, the way `Kbd` shows a chord: the platform's modifier notation and the key named from
    /// `words`; a double press is written twice and a hold with the word of `DisplayWords::kbd_hold`. Menus and dialogs
    /// that need the chord as a string build on it.
    pub fn text(trigger: &Trigger, os: Os, words: &DisplayWords, write: ChordWrite) -> String {
        let (chord, press) = match *trigger {
            Trigger::Keys { chord, press } => (chord, press),
            Trigger::Click(click) => return click.display(os),
        };
        let key = chord.key;
        let one = chord.display_with_return(os, write.return_glyph);
        let one = match words.key_name(key, os) {
            Some(name) => {
                let base = Chord::plain(key).display_with_return(os, write.return_glyph);
                match one.strip_suffix(base.as_str()) {
                    Some(mods) => format!("{mods}{name}"),
                    None => one,
                }
            }
            None => one,
        };
        match press {
            craft_keymap::chord::PressKind::Single => one,
            craft_keymap::chord::PressKind::Double => format!("{one} {one}"),
            craft_keymap::chord::PressKind::Hold => words.kbd_hold.fill(&[("chord", one.as_str())]),
        }
    }

    /// The name of `key` alone for `os`, in the language of `words`: its word when it has one, else the key as the
    /// platform writes it.
    pub fn key_name(key: craft_keymap::Key, os: Os, words: &DisplayWords) -> String {
        match words.key_name(key, os) {
            Some(name) => name.to_owned(),
            None => Chord::plain(key).display(os),
        }
    }

    /// The chord of `command`, in the platform's notation; a command with no chord shows nothing.
    pub fn command(command: impl Into<CommandRef>) -> Self {
        <Kbd as Props>::command(Kbd::new(Label::Empty), command)
    }

    /// The chord in the type of the text it sits beside: the role, weight and size of `look`. Its keys keep the letter
    /// case the platform writes them in.
    // design: allow[style/instance-setter](the look of the host's text, which the host's own style holds)
    pub(crate) fn set_in(mut self, look: &TextLook) -> Self {
        // design: allow[style/text-role](the role is the style key, and `text_look` takes the rest)
        self.text_role = Some(look.role);
        self.host = Some(look.clone());
        self
    }

    /// The look the keys show in: the style's, with the weight and size of the text the chord is set with.
    fn text_look<'s>(&self, style: &'s KbdStyle) -> Cow<'s, TextLook> {
        let Some(host) = &self.host else { return Cow::Borrowed(&style.text) };
        let mut look = style.text.set_in(host);
        look.case = style.text.case.or(Some(LetterCase::AsWritten));
        Cow::Owned(look)
    }

    /// One keycap of a chord drawn by the keycap form, with `key_pad` around its text.
    fn key(text: &str, key_pad: Insets) -> Self {
        Kbd { single: true, keycap: true, key_pad, ..Kbd::new(text.to_owned()) }
    }

    /// The keys shown: the bound command's chord for `os`, else the given chord. Key names that are words
    /// come from the catalog.
    fn keys(&self, command: Option<&ResolvedCommand>, os: Os, layout: &Layout, words: &DisplayWords) -> Keys {
        if self.single {
            return Keys { parts: vec![self.chord.as_str().to_owned()], glued: false };
        }
        let (chord, glued) = match command {
            Some(command) => (command.chord.as_ref(), os.is_mac()),
            None => (self.shown.as_ref(), os.is_mac()),
        };
        match chord {
            Some(chord) => {
                let mut parts = chord.parts_for(os, layout);
                if let (Some(word), Some(last)) = (words.key_name(chord.key, os), parts.last_mut()) {
                    *last = word.to_owned();
                }
                Keys { parts, glued }
            }
            None if command.is_some() => Keys { parts: Vec::new(), glued: false },
            None => Keys { parts: written_keys(self.chord.as_str()), glued: false },
        }
    }

    /// The name for a screen reader: a command's chord spoken, else the text given.
    fn spoken(&self, command: Option<&ResolvedCommand>, os: Os) -> String {
        match (command, self.shown.as_ref()) {
            (Some(command), _) => command.chord.as_ref().map_or_else(String::new, |chord| chord.spoken(os)),
            (None, Some(chord)) => chord.spoken(os),
            (None, None) => self.chord.as_str().to_owned(),
        }
    }
}

impl Component for Kbd {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const OVERLAYS: bool = false;
    type Style = KbdStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: KbdStyleKey) -> KbdStyle {
        let tokens = cx.tokens;
        let (pad_x, pad_y) = (tokens.space.gap.inline, tokens.space.pad.chip);
        let key_pad = Insets::new(pad_x, pad_x, pad_y, pad_y);
        let muted = Stateful::new(cx.color(tokens.color.text.muted));
        let (keycap, ink) = if key.single {
            let raised = cx.surface(SurfaceKind::Raised);
            let look = SurfaceLook::new(Stateful::new(StyleColor(raised.fill))).kind(SurfaceKind::Raised).radius(raised.radius);
            (Some(look), Stateful::new(cx.color(tokens.color.text.normal)))
        } else {
            (None, cx.host_muted_ink(cx.host_ink(muted)))
        };
        let keys =
            if key.keycap && !key.single { cx.adjusted_style(Kbd::style(cx, Kbd::key("", key_pad).style_key())).metrics } else { Metrics::new() };
        KbdStyle {
            keycap,
            metrics: Metrics::new(),
            text: TextLook::new(key.text_role.unwrap_or(TypeRole::Caption), ink),
            key_pad,
            key_gap: tokens.space.gap.tight,
            keys,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let keys = self.keys(cx.command(), cx.env.os(), cx.env.keyboard_layout(), &cx.words::<DisplayWords>());
        let look = self.text_look(cx.style);
        let size = |text: &str| cx.layout(&self.run(&ChordText::new(text), &look)).size();
        if self.single {
            return size(&keys.text()) + Vec2::new(self.key_pad.start + self.key_pad.end, self.key_pad.top + self.key_pad.bottom);
        }
        if !self.keycap {
            return size(&keys.text());
        }
        let boxes: Vec<Vec2> = keys.parts.iter().map(|part| cx.style.key_box(size(part), &cx.style.keys)).collect();
        let gaps = cx.style.key_gap * boxes.len().saturating_sub(1) as f32;
        Vec2::new(boxes.iter().map(|size| size.x).sum::<f32>() + gaps, boxes.iter().map(|size| size.y).fold(0.0, f32::max))
    }

    fn sense(&self) -> Sense {
        super::display_sense(&self.common, false)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.single {
            access.role(Role::None);
        } else if cx.command.is_some() || self.shown.is_some() {
            access.name(Name::Text(self.spoken(cx.command.as_deref(), cx.env.os())));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let keys = self.keys(cx.command.as_deref(), cx.env.os(), cx.env.keyboard_layout(), &cx.words::<DisplayWords>());
        if keys.parts.is_empty() {
            return;
        }
        let look = self.text_look(cx.style);
        if self.keycap && !self.single {
            let pad = cx.style.key_pad;
            let sizes: Vec<Vec2> = {
                let draw = ui.draw();
                keys.parts
                    .iter()
                    .map(|part| {
                        let run = ChordText::new(part.as_str());
                        cx.style.key_box(draw.layout(&run.run().look(&look), f32::INFINITY).size(), &cx.style.keys)
                    })
                    .collect()
            };
            let mut x = cx.content_rect.min.x;
            for (at, (part, size)) in keys.parts.iter().zip(sizes).enumerate() {
                let top = cx.content_rect.center().y - size.y / 2.0;
                ui.child(at, Rect::from_min_size(pos2(x, top), size), Kbd::key(part, pad));
                x += size.x + cx.style.key_gap;
            }
            return;
        }
        let text = ChordText::new(keys.text());
        let run = self.run(&text, &look).color(cx.resolve(&look.color));
        let draw = ui.draw();
        // The chord sized a key's box by its own `key_pad`, which an adjustment of one chord changes for that chord alone.
        let content = if self.single { Flow::new(cx.content_rect, cx.flow.is_rtl()).inset(self.key_pad) } else { cx.content_rect };
        let layout = draw.layout(&run, content.width());
        draw.galley(content.center() - layout.size() / 2.0, &layout);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
