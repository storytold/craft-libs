//! `Common`, `Props`, `Resolved` and `Tooltip` (chapter 3).

use super::{IdSource, Internal, Meta, Sizing};
use crate::runtime::commands::{CommandRef, CommandScope};
use crate::runtime::env::Label;
use crate::style::GlyphRole;
use craft_behavior::DocKey;
use craft_theme::{ControlSize, Variant};
use egui::{AsIdSalt, Id, IdSalt};

/// What every component carries: the props the pipeline reads at step 1.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Common {
    pub(crate) id: IdSource,
    #[doc(hidden)]
    pub label: Label,
    pub(crate) enabled: Option<bool>,
    pub(crate) read_only: Option<bool>,
    pub(crate) size: Option<ControlSize>,
    pub(crate) glyphs: Option<GlyphRole>,
    pub(crate) variant: Option<Variant>,
    #[doc(hidden)]
    pub tooltip: Option<Tooltip>,
    #[doc(hidden)]
    pub description: Option<String>,
    #[doc(hidden)]
    pub selected: Option<bool>,
    pub(crate) command: Option<CommandRef>,
    /// Step 16 reads it into `Access` for the label-scope patch (`described_by` instead of `labelled_by`).
    pub(crate) keeps_name: bool,
    pub(crate) access_key: Option<char>,
    /// The character of the label the access key sits on (`Props::access_key_at`).
    pub(crate) access_at: Option<usize>,
    pub(crate) default_stop: bool,
    pub(crate) focus_request: Option<crate::runtime::focus::FocusRequest>,
    pub(crate) doc_key: Option<DocKey>,
    /// The scope a leaf is an instance of while it holds key focus.
    pub(crate) command_scope: Option<CommandScope>,
    /// The component's horizontal axis keeps its left-to-right order under a right-to-left interface.
    pub(crate) ltr_axis: bool,
    /// A leaf's `Props::sizing`; a container or collection keeps it in its `ContainerProps`.
    pub(crate) sizing: Option<Sizing>,
    /// The stable script name of the component's node (`Props::automation_key`).
    pub(crate) automation_key: Option<std::sync::Arc<str>>,
    /// `Props::live`.
    pub(crate) live: Live,
    /// `Props::fill_weight`; read through `layout::weight_of`, which applies the default.
    pub(crate) fill_weight: Option<f32>,
    /// `CanvasControl::canvas_layer`: where a canvas control paints among the canvas's controls.
    pub(crate) canvas_layer: super::CanvasLayer,
}

/// Whether a control's value is being written live, as it plays: a mixer's automation mode while its lane records.
/// A field-like control's frame draws `Recording` as the failure-colour edge, and its node says so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Live {
    /// Nothing writes the value as it plays.
    #[default]
    Idle,
    /// The value is being written as it plays.
    Recording,
}

impl Common {
    /// A `Common` with every prop unset, which the derive's constructors start from.
    pub const fn new() -> Common {
        Common {
            id: IdSource::Auto,
            label: Label::Empty,
            enabled: None,
            read_only: None,
            size: None,
            glyphs: None,
            variant: None,
            tooltip: None,
            description: None,
            selected: None,
            command: None,
            keeps_name: false,
            access_key: None,
            access_at: None,
            default_stop: false,
            focus_request: None,
            doc_key: None,
            command_scope: None,
            ltr_axis: false,
            sizing: None,
            automation_key: None,
            live: Live::Idle,
            fill_weight: None,
            canvas_layer: super::CanvasLayer::Shown,
        }
    }
}

/// The setters every component gets from `Meta`.
pub trait Props: Meta + Sized {
    /// Salts the id with `salt`.
    fn id_salt(mut self, salt: impl AsIdSalt) -> Self {
        self.common_mut(Internal::new()).id = IdSource::Salt(IdSalt::new(salt));
        self
    }

    /// Uses `id` as the component's id.
    fn id(mut self, id: Id) -> Self {
        self.common_mut(Internal::new()).id = IdSource::Id(id);
        self
    }

    /// Takes its id from `source`: a pattern passes the id its caller gave it on to the component it shows.
    fn id_source(mut self, source: IdSource) -> Self {
        self.common_mut(Internal::new()).id = source;
        self
    }

    /// The visible label.
    fn label(mut self, label: impl Into<Label>) -> Self {
        self.common_mut(Internal::new()).label = label.into();
        self
    }

    /// Enables or disables the component; only `false` has an effect below an enabled scope.
    fn enabled(mut self, on: bool) -> Self {
        self.common_mut(Internal::new()).enabled = Some(on);
        self
    }

    /// Refuses every edit under this component; focus, selection and copy keep working.
    fn read_only(mut self, on: bool) -> Self {
        self.common_mut(Internal::new()).read_only = Some(on);
        self
    }

    /// The control size, over the scope's.
    fn size(mut self, size: ControlSize) -> Self {
        self.common_mut(Internal::new()).size = Some(size);
        self
    }

    /// How the component's icon-only buttons show their glyph, over the scope's role. A composite passes it on to the
    /// buttons it shows as faces.
    fn glyphs(mut self, role: GlyphRole) -> Self {
        self.common_mut(Internal::new()).glyphs = Some(role);
        self
    }

    /// How the component takes its size. A container or collection takes it over its own default (`ContainerProps`).
    /// A leaf with `Sizing::Content` is as wide as its content, without the ideal width its style asks for where the
    /// room allows (a field's `size.length.field`); a leaf otherwise keeps that width, and with `Sizing::FillWidth` it
    /// takes the room its row leaves after the other members, or the width its column offers (`Component::fills`).
    /// A leaf with `Sizing::Fill` fills both axes: along an axis its body shares, its share of the room; across one,
    /// the room offered there (a plot that takes the height its panel leaves).
    fn sizing(mut self, sizing: Sizing) -> Self {
        self.set_sizing(sizing, Internal::new());
        self
    }

    /// A child filling the main axis of a `Stack` or `Row` takes `weight` shares of the room left; the default is 1, and
    /// a non-finite or non-positive weight counts as 1.
    fn fill_weight(mut self, weight: f32) -> Self {
        self.common_mut(Internal::new()).fill_weight = Some(weight);
        self
    }

    /// The variant; one the component does not accept gives its default.
    fn variant(mut self, variant: impl Into<Variant>) -> Self {
        self.common_mut(Internal::new()).variant = Some(variant.into());
        self
    }

    /// The tooltip.
    fn tooltip(mut self, tooltip: impl Into<Tooltip>) -> Self {
        self.common_mut(Internal::new()).tooltip = Some(tooltip.into());
        self
    }

    /// The accessible description.
    fn description(mut self, text: impl Into<String>) -> Self {
        self.common_mut(Internal::new()).description = Some(text.into());
        self
    }

    /// Marks the component selected, outside a collection.
    fn selected(mut self, on: bool) -> Self {
        self.common_mut(Internal::new()).selected = Some(on);
        self
    }

    /// Whether the component's value is being written live, as it plays (`Live`).
    fn live(mut self, live: Live) -> Self {
        self.common_mut(Internal::new()).live = live;
        self
    }

    /// Binds the component to a command: its label, state and activation follow the command.
    fn command(mut self, command: impl Into<CommandRef>) -> Self {
        self.common_mut(Internal::new()).command = Some(command.into());
        self
    }

    /// The component's own name stays when a label scope would name it; the scope's label describes it.
    fn keeps_name(mut self, on: bool) -> Self {
        self.common_mut(Internal::new()).keeps_name = on;
        self
    }

    /// The letter that activates the component from the keyboard, reported as its AccessKit `access_key`. The
    /// component that owns the key handling reads the letter; the node only reports it.
    fn access_key(mut self, key: char) -> Self {
        self.common_mut(Internal::new()).access_key = Some(key);
        self
    }

    /// [`access_key`](Props::access_key), on the character `at` of the label: a control that shows its own label
    /// after it (a check box) underlines that character while Alt is held, never on macOS. Where the character there
    /// does not type the letter (a translated label), the first that does takes the underline.
    fn access_key_at(mut self, key: char, at: usize) -> Self {
        let common = self.common_mut(Internal::new());
        common.access_key = Some(key);
        common.access_at = Some(at);
        self
    }

    /// A leaf is an instance of `scope` while it holds key focus: commands of `scope` reach it and the items it
    /// shows. Containers and collections take the scope as their own `command_scope` prop.
    fn command_scope(mut self, scope: CommandScope) -> Self
    where
        Self: Meta<Shape = super::shape::Leaf>,
    {
        self.common_mut(Internal::new()).command_scope = Some(scope);
        self
    }

    /// The component's horizontal axis keeps its left-to-right order under a right-to-left interface: a time axis, a
    /// ruler, a document view. The component sits where its parent's flow puts it (mirrored); its own content flow,
    /// keys and roving order, the components inside it, and its access node do not mirror. A container declares it on
    /// the one part of its content that is such an axis, and its other parts mirror. A layer opened from inside it (a
    /// popover, a bar, a menu) mirrors as the interface does.
    fn ltr_axis(mut self) -> Self {
        self.common_mut(Internal::new()).ltr_axis = true;
        self
    }

    /// Marks the component's stop as its focus scope's default: a layer opened with `Initial::Default` focuses it,
    /// so a popover names the field it opens on.
    fn default_stop(mut self) -> Self {
        self.common_mut(Internal::new()).default_stop = true;
        self
    }

    /// Asks for focus on the component's stop in this pass, once (`FocusRequest`): an inline editor a click opens
    /// sends `Take` in the pass it opens, a view's search field sends `WhenNone` in the pass the view opens. Sent
    /// in later passes too, it takes the focus back each time.
    fn request_focus(mut self, request: crate::runtime::focus::FocusRequest) -> Self {
        self.common_mut(Internal::new()).focus_request = Some(request);
        self
    }

    /// The semantic key of the component.
    fn doc_key(mut self, key: DocKey) -> Self {
        self.common_mut(Internal::new()).doc_key = Some(key);
        self
    }

    /// A stable script name for the component's node, reported as the AccessKit `author_id`; never shown or announced.
    fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.common_mut(Internal::new()).automation_key = Some(key.into());
        self
    }

    /// The key set with `automation_key`, for a composite that keys its parts.
    fn automation_key_ref(&self) -> Option<&str> {
        self.common(Internal::new()).automation_key.as_deref()
    }
}

impl<T: Meta> Props for T {}

/// `Common` after step 1; it borrows locals of the pipeline frame, never the component.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Resolved<'p> {
    /// The component's id.
    pub id: Id,
    /// The label text.
    pub label: &'p str,
    /// The label as given, for `WordSetCx::label`.
    pub(crate) label_value: &'p Label,
    /// Whether the bound command gave the label (its own label, or its state's title), the component having none.
    pub label_from_command: bool,
    /// The resolved enabled state.
    pub enabled: bool,
    /// True when the instance or any scope says so; nothing below can make it writable.
    pub read_only: bool,
    /// The control size.
    pub size: ControlSize,
    /// The variant, one the component accepts.
    pub variant: Variant,
    /// `Common.selected`.
    pub selected: Option<bool>,
    /// `Common.live`.
    pub live: Live,
    /// Read by the label-scope patch: the name stays and the field label describes.
    pub(crate) keeps_name: bool,
    /// `Common.access_key`.
    pub(crate) access_key: Option<char>,
    /// `Common.default_stop`: the stop is its scope's default (`Initial::Default`).
    pub(crate) default_stop: bool,
    /// `Common.focus_request`: the stop asks for focus in this pass.
    pub(crate) focus_request: Option<crate::runtime::focus::FocusRequest>,
    /// `Common.ltr_axis`.
    pub(crate) ltr_axis: bool,
    /// `Common.canvas_layer`.
    pub(crate) canvas_layer: super::CanvasLayer,
    /// `Common.sizing`: a leaf's own sizing.
    pub(crate) sizing: Option<Sizing>,
    /// The padding the shape's props add on every side, over the style's: a collection's `ContainerProps::pad`.
    pub(crate) pad: f32,
    /// `Common.description`.
    pub description: Option<&'p str>,
    /// `Common.tooltip`.
    #[doc(hidden)]
    pub tooltip: Option<&'p Tooltip>,
    /// The undo adapter's key for edits of this component.
    #[doc(hidden)]
    pub doc_key: Option<DocKey>,
    /// `Common.automation_key`: the node's stable script name.
    pub automation_key: Option<&'p str>,
    /// Step 1's resolved command: the bound command as the scopes above the component see it.
    pub(crate) command: Option<&'p crate::runtime::commands::ResolvedCommand>,
}

impl Resolved<'_> {
    /// Whether the bound command itself is enabled, independently of the component's other actions.
    /// An unbound component has no command restriction.
    pub fn command_enabled(&self) -> bool {
        self.command.is_none_or(|command| command.enabled)
    }

    /// The sizing the host set on this component, if any: a leaf with `Sizing::Content` sizes to its content.
    pub fn sizing(&self) -> Option<Sizing> {
        self.sizing
    }

    /// The letter that activates the component from the keyboard (`Props::access_key`), if any.
    pub const fn access_key(&self) -> Option<char> {
        self.access_key
    }

    /// The text of the component's own tooltip as the tooltip shows it: its disabled text while the component is
    /// disabled. `None` when the component has no tooltip.
    pub fn tooltip_text(&self, env: &crate::runtime::env::EnvView<'_>) -> Option<String> {
        self.tooltip.map(|tooltip| super::tooltip::resolve_spec(env, tooltip.spec(), self.enabled))
    }
}

/// A tooltip: one type for components and parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Tooltip(Box<TooltipSpec>);

/// What a tooltip shows and when.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TooltipSpec {
    /// The text.
    pub text: Label,
    /// The text shown while the control is disabled; the control then stays focusable.
    pub disabled_text: Option<Label>,
    /// Where it appears.
    pub at: TooltipAt,
    /// When it appears.
    pub when: TooltipWhen,
    /// Whether rich content can show when the window's plain tooltips are disabled.
    pub(super) independent_rich_content: bool,
}

/// Where a tooltip appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TooltipAt {
    /// Below the control.
    Control,
    /// At the pointer.
    Pointer,
    /// Above the control, its end edge on the control's: for a control at the end of a panel, whose tooltip then grows
    /// back over the panel. It stands off the control's icon, up to 2 points inside a taller press area, not off that
    /// area's edge. Without the room above it stands before the control, never below.
    AboveEnd,
    /// Before the control, centred on its line: for the end of a heading, where a tooltip above or below would cover a
    /// row.
    Before,
}

/// How a tooltip leaves once nothing wants it. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum TipExit {
    /// It fades out.
    #[default]
    Fade,
    /// It is gone in the pass that stops wanting it, as with motion off; it still fades in. A window that then draws no
    /// frame for a while leaves no tooltip on screen.
    AtOnce,
}

/// How a tooltip's card looks. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TipLook {
    /// A control's padding, corners and text size, and a popup's shadow.
    #[default]
    Control,
    /// A small card, a few points off its control: larger text, more air, rounder corners, a thin edge and a soft
    /// shadow of its own.
    Card,
}

/// When a tooltip appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TooltipWhen {
    /// After the hover delay.
    Hover,
    /// At once.
    Now,
}

impl TooltipSpec {
    /// A tooltip of `text` under the control, after the hover delay.
    pub fn new(text: impl Into<Label>) -> Self {
        TooltipSpec { text: text.into(), disabled_text: None, at: TooltipAt::Control, when: TooltipWhen::Hover, independent_rich_content: false }
    }

    /// The text shown while the control is disabled.
    pub fn disabled_text(mut self, text: impl Into<Label>) -> Self {
        self.disabled_text = Some(text.into());
        self
    }

    /// Where it appears.
    pub const fn at(mut self, at: TooltipAt) -> Self {
        self.at = at;
        self
    }

    /// When it appears.
    pub const fn when(mut self, when: TooltipWhen) -> Self {
        self.when = when;
        self
    }

    /// Allows content from `show_with_tip` to appear even when the window disables tooltips.
    /// Use this for rich content governed by a separate host preference. Text-only tooltips still follow the
    /// window setting.
    pub const fn independent_rich_content(mut self) -> Self {
        self.independent_rich_content = true;
        self
    }
}

impl From<TooltipSpec> for Tooltip {
    fn from(spec: TooltipSpec) -> Self {
        Tooltip(Box::new(spec))
    }
}

impl<T: Into<Label>> From<T> for Tooltip {
    fn from(text: T) -> Self {
        Tooltip(Box::new(TooltipSpec::new(text)))
    }
}

impl Tooltip {
    /// What the tooltip shows and when.
    pub fn spec(&self) -> &TooltipSpec {
        &self.0
    }
}
