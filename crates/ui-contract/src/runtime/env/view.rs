//! EnvView, the part of Env that component code sees.

use super::app_values::EnvValue;
use super::label::Label;
use super::units::Units;
use super::values::{MotionPolicy, Scale};
use super::{Held, ItemFacts, Scoped};
use crate::runtime::commands::CommandChain;
use crate::style::AppIconArt;
use craft_host::Host;
use craft_host::target::{Os, Runtime, ShellInfo};
use craft_i18n::{AgeStyle, Counted, Direction, WordSet};
use craft_i18n::{CalendarDate, DateFormat, Format};
use craft_theme::Mode;
use egui::Id;
use std::sync::Arc;

/// What component code sees: everything in `Env` except tokens, size, enabled, read-only, arena and `ids_stable`. Of
/// the tokens it sees only the type sizes (`type_sizes`), and of the transforms around it only their scale
/// (`view_scale`), so it measures for the zoom it shows at.
#[derive(Clone, Copy)]
pub struct EnvView<'a> {
    pub(super) scoped: &'a Scoped,
}

impl<'a> EnvView<'a> {
    /// The product of the `ContainerProps::transform` scales around the scope, 1.0 outside them and in a layer opened
    /// inside them.
    pub fn view_scale(&self) -> f32 {
        self.scoped.view_scale
    }

    /// The roving group of the innermost body with `ContainerProps.roving` around the scope.
    pub(crate) fn roving(&self) -> Option<egui::Id> {
        self.scoped.roving
    }

    /// The footer a `FooterSlot` under this scope places, if a container offers one.
    pub(crate) fn footer_slot(&self) -> Option<super::FooterSlotOf> {
        self.scoped.footer_slot
    }

    /// The height, icon side, padding, gap and field widths of a control of `size`.
    pub(crate) fn control(&self, size: craft_theme::ControlSize) -> craft_behavior::ControlMetrics {
        self.scoped.control(size)
    }

    /// The sizes of the type roles, which `TextLook::size` and `TextLook::line_height` read: a height that follows a
    /// text's look is worked out from the style as an app left it, not in the style function.
    pub fn type_sizes(&self) -> &'a craft_theme::TypeTokens {
        &self.scoped.tokens.typography
    }

    /// Whether an enclosing body is measuring the smallest width its children can use.
    #[doc(hidden)]
    pub fn measuring_least_width(&self) -> bool {
        self.scoped.least
    }

    /// Whether `id` is the collection item the scope shows, whose node the collection acts on.
    pub(crate) fn is_item(&self, id: Id) -> bool {
        self.scoped.item == Some(id)
    }

    /// The facts the collection recorded for the item `id`.
    #[doc(hidden)]
    pub fn facts_of(&self, id: Id) -> Option<&ItemFacts> {
        self.scoped.facts_of(id)
    }

    /// How wheel takers in this scope take the wheel.
    pub fn wheel(&self) -> super::WheelScope {
        self.scoped.wheel
    }

    /// The innermost scrolling body around the component.
    pub(crate) fn scroll_owner(&self) -> Option<Id> {
        self.scoped.scroll_owner.map(|owner| owner.id)
    }

    /// Whether the innermost scroll owner shows the component through a view of its own (`Scoped::in_view_body`).
    pub(crate) fn in_view_body(&self) -> bool {
        self.scoped.in_view_body()
    }

    /// The height at the top of the scroll owner's view that covers the component (`ScrollOwner::covered`).
    pub(crate) fn scroll_covered(&self) -> f32 {
        self.scoped.scroll_owner.map_or(0.0, |owner| owner.covered)
    }

    /// The scrolling body that takes the component's untaken page and end moves.
    pub(crate) fn page_keys(&self) -> Option<Id> {
        self.scroll_owner().or(self.scoped.page_keys)
    }

    /// The enclosing strip row, for focus and accessibility reveals within its scroll owner.
    pub(crate) fn scroll_reveal_row(&self) -> Option<crate::runtime::lazy::StripRow> {
        self.scoped.scroll_reveal_row.filter(|row| Some(row.owner) == self.scroll_owner())
    }

    pub(crate) fn fallback_collection(&self) -> Option<Id> {
        self.scoped.fallback_collection
    }

    /// The view of the innermost scroll area around the scope.
    pub(crate) fn lazy_view(&self) -> Option<crate::runtime::lazy::View> {
        self.scoped.lazy
    }

    /// The line length paragraphs wrap at in this scope, if a container around it sets one.
    pub(crate) fn measure(&self) -> Option<f32> {
        self.scoped.measure
    }

    /// The content-sized `Stack` column whose first sweep runs now, if the scope is a direct child of it in flow.
    pub(crate) fn column_first_sweep(&self) -> Option<Id> {
        match self.scoped.column {
            Some(super::ColumnSweep::Count(column)) => Some(column),
            _ => None,
        }
    }

    /// The inside label the scope carries ([`inside_label`](EnvView::inside_label) reads it back).
    pub(crate) fn inside_held(&self) -> Option<&'a Held> {
        self.scoped.inside_label.as_ref()
    }

    /// The surface the component sits on: the innermost container or collection surface that paints a fill, else the
    /// window's background.
    pub fn surface(&self) -> crate::style::SurfaceKind {
        self.scoped.surface
    }

    /// The flow direction of the place the component is in: layout order, arrow keys and roving. A component that keeps
    /// its own axis left to right (`Props::ltr_axis`) reads its own order from its `flow`.
    pub fn direction(&self) -> Direction {
        self.scoped.direction
    }

    /// The paragraph direction of text, which only a scope that sets the interface's direction changes.
    pub fn text_direction(&self) -> Direction {
        self.scoped.text_direction
    }

    /// The light or dark mode the scope's tokens are resolved in: the app's, or the one a scope with its own tokens
    /// set.
    pub fn mode(&self) -> Mode {
        self.scoped.token_inputs.mode
    }

    /// The contrast mode the scope's tokens were resolved in, including a system preference or a local override.
    pub fn contrast(&self) -> craft_theme::Contrast {
        self.scoped.token_inputs.contrast
    }

    /// The motion mode in effect.
    pub fn motion(&self) -> MotionPolicy {
        self.scoped.motion
    }

    /// Whether the canvas surround shows the theme's pattern (`RootEnv::canvas_pattern`).
    pub fn canvas_pattern(&self) -> bool {
        self.scoped.canvas_pattern
    }

    /// The pixels per point.
    pub fn scale(&self) -> Scale {
        self.scoped.scale
    }

    #[doc(hidden)]
    pub fn command_chain(&self) -> &CommandChain {
        &self.scoped.commands
    }

    /// The operating system of the scope (`EnvKey` covers it without subscribing to `Input::Shell`).
    pub fn os(&self) -> Os {
        self.scoped.os
    }

    /// The target runtime (`Native` or `Web`), fixed for the session without subscribing to `Input::Shell`.
    pub fn runtime(&self) -> Runtime {
        self.scoped.shell.runtime
    }

    /// The platform and the running viewport's window facts: the OS, the capabilities and the window's kind,
    /// chrome, state, insets and focus. A full shell read also follows changes to the viewport's safe rect.
    pub fn shell(&self) -> &'a ShellInfo {
        crate::runtime::replay::note_env_input(&self.scoped.owner, crate::runtime::inputs::Input::Shell);
        crate::runtime::replay::note_env_input(&self.scoped.owner, crate::runtime::inputs::Input::SafeRect);
        &self.scoped.shell
    }

    /// The keyboard layout: which character each key position types, for text that names a key.
    pub fn keyboard_layout(&self) -> &'a craft_keymap::Layout {
        crate::runtime::replay::note_env_input(&self.scoped.owner, crate::runtime::inputs::Input::Keyboard);
        &self.scoped.keyboard
    }

    /// The app's `Host`, from `FrameInput.host`.
    pub fn host(&self) -> Option<&'a Arc<Host>> {
        self.scoped.host.as_ref()
    }

    /// The running app's icon: the entry for the host's app ([`AppInfo::id`](craft_host::AppInfo::id)) in the
    /// app-icon set the scope's theme names, else the icon the app ships ([`Host::app_icon`]); `None` when it has
    /// neither. What `AppIcon::app` draws and the window icon shows.
    pub fn app_icon(&self) -> Option<Arc<AppIconArt>> {
        let app = self.scoped.host.as_ref().map(|host| host.app().id);
        app.and_then(|app| self.app_icon_of(app)).or_else(|| self.scoped.shipped_app_icon.clone())
    }

    /// The entry for the app `app` (its `AppInfo::id`) in the app-icon set the scope's theme names; `None` when the
    /// theme names no loaded set or the set has no entry for `app`, and that app shows its shipped icon.
    pub fn app_icon_of(&self, app: &str) -> Option<Arc<AppIconArt>> {
        self.scoped.tokens.app_icons()?.get(app).cloned()
    }

    /// A clone of the innermost app value, else `T::root()`.
    pub fn get<T: EnvValue>(&self) -> T {
        if T::KEYED_WHEN_READ {
            crate::runtime::replay::note_env_value(&self.scoped.owner, std::any::TypeId::of::<T>());
        }
        self.scoped.values.get::<T>()
    }

    /// The word set `L` in the scope's language, built once per `Words`.
    pub fn words<L: WordSet + Send + Sync + 'static>(&self) -> Arc<L> {
        self.scoped.words.set::<L>()
    }

    /// How the scope writes numbers: locale digits, separators and grouping.
    pub fn format(&self) -> &'a Format {
        &self.scoped.format
    }

    /// How the scope writes dates: the host's catalog format, else the system region's.
    pub fn dates(&self) -> Arc<DateFormat> {
        Arc::clone(&self.scoped.dates)
    }

    /// Today's date as the host supplied it with `RootEnv::today`; `None` when it gave none.
    pub fn today(&self) -> Option<CalendarDate> {
        self.scoped.today
    }

    /// The scope's number format and unit words, to read and write numbers with their unit.
    pub fn units(&self) -> Units {
        self.scoped.shared_units()
    }

    /// How long ago `seconds` was, in the scope's language and digits: "Just now", "3 minutes ago", "Yesterday".
    pub fn relative_age(&self, seconds: u64, style: AgeStyle) -> String {
        craft_i18n::relative_age(&self.scoped.words, &self.scoped.format, seconds, style)
    }

    /// `n` things by the count word `count`, in the scope's language and digits: "1 page", "3 pages".
    pub fn counted(&self, count: Counted, n: u64) -> String {
        self.scoped.words.counted(count, n, &self.scoped.format.integer(n))
    }

    /// `label` with a `Word` replaced by its text in the scope's language: what domain code that draws a `Label`
    /// itself shows.
    pub fn resolve(&self, label: &Label) -> Label {
        label.resolved(&self.scoped.words)
    }

    /// The env this view shows, owned: what the drag preview, which paints after the region it started in, paints with.
    pub(crate) fn to_env(self) -> super::Env {
        super::Env { scoped: Arc::new(self.scoped.clone()) }
    }

    /// The scope's resolved tokens, shared: what a drop target's mark paints with.
    pub(crate) fn shared_tokens(&self) -> Arc<crate::style::UiTokens> {
        self.scoped.tokens.clone()
    }
}
