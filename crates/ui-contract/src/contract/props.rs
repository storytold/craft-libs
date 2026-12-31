//! `Common`, `Props` and `Resolved` (chapter 3).

use super::{IdSource, Internal, Meta, Sizing};
use crate::runtime::commands::{CommandRef, CommandScope};
use crate::runtime::env::Label;
use crate::runtime::tip::Tooltip;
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
    /// `Props::adjust`.
    pub(crate) adjust: Option<crate::style::Adjustments>,
    /// The changes of the scopes around it that ran on the component (`Change`).
    pub(crate) taken: super::Taken,
    /// The app's hooks (`HookProps`); none costs nothing.
    pub(crate) hooks: Option<std::sync::Arc<super::Hooks>>,
}

/// `Common` crosses threads, and so does a component whose own fields do.
const _: () = {
    const fn crosses_threads<T: Send + Sync>() {}
    crosses_threads::<Common>();
};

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
            adjust: None,
            taken: super::Taken::NONE,
            hooks: None,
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

    /// Changes this instance's style with `adjust`, after the app-wide adjustments and those of the scopes around it.
    /// Several run in the order added.
    /// It reaches the component's own style; `Overrides::adjust` also reaches the components a composite is made of.
    fn adjust(mut self, adjust: &'static crate::style::Adjust<Self::Style>) -> Self
    where
        Self: super::Component,
    {
        self.common_mut(Internal::new()).adjust.get_or_insert_default().extend([adjust as &'static dyn crate::style::AnyAdjust]);
        self
    }

    /// The component with the changes the scopes around `ui` make to it (`Change`), for one that is measured where its
    /// size is needed before it shows: `Text::new(name).with_changes(ui).measure_in(ui, Proposal::Ideal)`. Each change
    /// runs once, so a component measured this way, once or several times, and then shown is changed once. Showing a
    /// component, and measuring one with `MeasureCx::built_child`, does this by itself.
    fn with_changes(self, ui: &egui::Ui) -> Self
    where
        Self: super::Component,
    {
        if crate::runtime::env::Env::changing(ui.ctx()) { self.with_changes_of(&crate::runtime::env::Env::of(ui)) } else { self }
    }

    /// [`with_changes`](Self::with_changes) for a component measured in `env`, with no `Ui`
    /// (`ShowContainer::measure_with_env`). The component is then shown in that scope or in one inside it.
    fn with_changes_of(self, env: &crate::runtime::env::Env) -> Self
    where
        Self: super::Component,
    {
        super::changed(self, env)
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
    /// component that owns the key handling reads the letter; the node only reports it. A control that shows its own
    /// label after it (a check box, a radio button, a switch) also underlines the first character of the label that
    /// types the letter while Alt is held, never on macOS; [`access_key_at`](Props::access_key_at) picks the character.
    /// A later call replaces the character an earlier `access_key_at` set.
    fn access_key(mut self, key: char) -> Self {
        let common = self.common_mut(Internal::new());
        common.access_key = Some(key);
        common.access_at = None;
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
    /// keys and roving order, its scrub drags and directional icons, the components and faces inside it, and its access
    /// node do not mirror. A face or a collection's member that declares it keeps that order too. A container that
    /// scrolls shows the left of its content at offset zero, and its header, end region and scroll bars keep that order
    /// too. A labeled one lines up with the rows around it: its label, the places of its header and end region and the side of
    /// its vertical bar mirror, and the order inside each region does not. When only part of a larger component is such
    /// an axis, the nested component that is the axis declares it, and the rest of the larger component mirrors. A layer
    /// opened from inside it (a popover, a bar, a menu) follows the interface unless the layer declares its own.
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
    /// `Common.hooks`.
    pub(crate) hooks: Option<&'p std::sync::Arc<super::Hooks>>,
    /// `Common.sizing`: a leaf's own sizing.
    pub(crate) sizing: Option<Sizing>,
    /// `Common.adjust`.
    pub(crate) adjust: Option<&'p crate::style::Adjustments>,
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
    /// How the app reads and writes the component's number (`set_value_text`).
    #[doc(hidden)]
    pub fn value_text(&self) -> Option<&'static craft_behavior::ValueText> {
        self.hooks.and_then(|hooks| hooks.text())
    }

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
