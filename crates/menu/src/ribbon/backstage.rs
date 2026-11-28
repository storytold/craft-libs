//! A full-window File view with a side menu and a page body.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::fmt::Debug;
use std::hash::Hash;

use craft_behavior::{Metrics, NavShape, Roving};
use craft_ui::buttons::{Button, ControlPlace, IconButton};
use craft_ui::contract::{
    BodyCx, BodyLayout, Common, Component, Container, ContainerProps, Cx, Gap, LeastWidth, NoValue, Outcome, Pad, Props as _, Role, Scroll,
    Show as _, ShowContainer as _, Sizing,
};
use craft_ui::display::{Divider, Text};
use craft_ui::layout_components::Stack;
use craft_ui::primitives::{HAlign, IconSpec};
use craft_ui::runtime::commands::{self, CommandSet as _, Commands as _};
use craft_ui::runtime::env::{Env, Label, with_env};
use craft_ui::runtime::focus::FocusRequest;
use craft_ui::runtime::{focus, keys, measure};
use craft_ui::style::{ComponentStyle, StyleCx, SurfaceKind, TypeRole, Variant};
use egui::{Id, Response, Ui, UiBuilder};

craft_ui::words! {
    /// Words used by the File view's frame and navigation.
    struct BackstageWords {
        back: "backstage.back" = "Back";
        view: "backstage.view" = "File view";
        navigation: "backstage.navigation" = "File navigation";
    }
}

/// A full-window File page frame with a side menu, a Back command and one roving entry group.
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(BackstageView<'static, u32>))]
pub struct BackstageView<'a, K: Clone + Eq + Hash + Send + Sync + Debug + 'static> {
    shown: K,
    back: bool,
    groups: Vec<&'a [BackstageEntry<'a, K>]>,
    bottom: &'a [BackstageEntry<'a, K>],
    heading: Option<Label>,
    focus_shown: bool,
    back_look: BackLook,
}

/// How the side menu shows its Back control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BackLook {
    /// The back glyph and the word Back, a row as wide as the entries under it.
    #[default]
    Labelled,
    /// The back glyph alone, named and tooltipped Back: DeckCraft's File view.
    Glyph,
}

impl<'a, K: Clone + Eq + Hash + Send + Sync + Debug + 'static> BackstageView<'a, K> {
    /// A File view with the given page shown.
    pub fn new(shown: K) -> Self {
        Self { shown, back: true, groups: Vec::new(), bottom: &[], heading: None, focus_shown: false, back_look: BackLook::default() }
    }

    /// Whether the view offers the Back command.
    pub fn back(mut self, on: bool) -> Self {
        self.back = on;
        self
    }

    /// How the Back control shows (default `BackLook::Labelled`).
    pub fn back_look(mut self, look: BackLook) -> Self {
        self.back_look = look;
        self
    }

    /// Adds a group of entries to the side menu.
    pub fn group(mut self, entries: &'a [BackstageEntry<'a, K>]) -> Self {
        self.groups.push(entries);
        self
    }

    /// Places entries at the bottom of the side menu.
    pub fn bottom(mut self, entries: &'a [BackstageEntry<'a, K>]) -> Self {
        self.bottom = entries;
        self
    }

    /// Names the page frame's heading.
    pub fn heading(mut self, heading: impl Into<Label>) -> Self {
        self.heading = Some(heading.into());
        self
    }

    /// Requests focus on the shown entry for this pass.
    pub fn focus_shown(mut self, on: bool) -> Self {
        self.focus_shown = on;
        self
    }

    /// Shows the side menu and the supplied page, reporting at most one event this pass.
    /// Measuring leaves arrivals and commands for the real run; a rerun applies only its own pass's input.
    pub fn show(self, ui: &mut Ui, cx: &mut BodyCx<'_>, mut page: impl FnMut(&mut Ui, &mut BodyCx<'_>)) -> BackstageOutput<K> {
        let words = cx.env.words::<BackstageWords>();
        let ctx = ui.ctx().clone();
        let mut event = None;
        let shown = Stack::new().label(words.view.clone()).command_scope(BackstageCommands::SCOPE).fill().show(ui, |ui, frame| {
            let menu_id = frame.id.with("navigation");
            let arrival = self
                .groups
                .iter()
                .flat_map(|group| group.iter())
                .chain(self.bottom.iter())
                .find(|entry| !entry.action && entry.enabled && entry.key == self.shown)
                .map(|entry| entry_id(menu_id, &entry.key));
            // AppShell's note_page_root gives the unfocused page its command vantage; a layer
            // above it owns that vantage instead. runtime/keys/route.rs::nudge_of emits the input,
            // which measurement leaves for the real run.
            let mut enter = false;
            if !measure::active(&ctx) && focus::focused_rec(&ctx).is_none() && commands::focus_within(&ctx, cx.resolved.id) {
                keys::with_window_intents(&ctx, frame.env.direction().is_rtl(), |intents| {
                    enter = intents.take_nudge().is_some();
                    enter
                });
            }
            let (rail, page_room) = craft_behavior::Flow::new(frame.rect, frame.env.direction().is_rtl())
                .take_start(LeastWidth::SideMenu.points(&Env::of(ui).tokens).min(frame.rect.width()));
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(ControlPlace::SideMenu);
                },
                |ui| {
                    Stack::new()
                        .label(words.navigation.clone())
                        .surface(SurfaceKind::Chrome)
                        .least_width(LeastWidth::SideMenu)
                        .fill()
                        .gap(Gap::None)
                        .show_at(ui, rail, |ui, _| {
                            if self.back {
                                let glyph = craft_behavior::IconId::new("chevron_left");
                                let back = match self.back_look {
                                    BackLook::Labelled => {
                                        Button::new(words.back.clone())
                                            .icon(glyph)
                                            .variant(Variant::GHOST)
                                            .sizing(Sizing::FillWidth)
                                            .align(HAlign::Start)
                                            .show(ui)
                                            .response
                                    }
                                    BackLook::Glyph => IconButton::new(glyph).label(words.back.clone()).tooltip(words.back.clone()).show(ui).response,
                                };
                                if craft_ui::contract::clicked(&back) {
                                    event = Some(BackstageEvent::Back);
                                }
                            }
                            Navigation::new(arrival).show(ui, |ui, _| {
                                Stack::new().fill_width().gap(Gap::None).show(ui, |ui, _| {
                                    for (at, group) in self.groups.iter().filter(|group| !group.is_empty()).enumerate() {
                                        if at > 0 {
                                            Divider::horizontal().show(ui);
                                        }
                                        self.entries(ui, menu_id, group, self.focus_shown || enter, &mut event);
                                    }
                                });
                                // Filling room keeps the bottom entries at their edge in the same roving group.
                                Stack::new().fill().show(ui, |_, _| {});
                                Stack::new().fill_width().gap(Gap::None).show(ui, |ui, _| {
                                    if !self.bottom.is_empty() {
                                        Divider::horizontal().show(ui);
                                    }
                                    self.entries(ui, menu_id, self.bottom, self.focus_shown || enter, &mut event);
                                });
                            });
                        });
                },
            );
            Stack::new().surface(SurfaceKind::Panel).fill().pad(Pad::Page).scroll(Scroll::vertical()).show_at(ui, page_room.rect(), |ui, _| {
                let env = Env::of(ui);
                let room = ui.available_rect_before_wrap();
                let rect = egui::Rect::from_min_size(room.min, egui::vec2(room.width().min(env.tokens.size.page.column), room.height()));
                ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                    Stack::new().fill_width().gap(Gap::PageSection).show(ui, |ui, body| {
                        if let Some(heading) = &self.heading {
                            Text::new(heading.clone()).role(TypeRole::Title).show(ui);
                        }
                        page(ui, body);
                    });
                });
            });
            // Plain Escape is a routed Cancel, not a command chord. Page fields take it first;
            // a layer above the page keeps its keys, and measurement drains nothing.
            if self.back {
                let cancel = !measure::active(&ctx)
                    && commands::focus_within(&ctx, cx.resolved.id)
                    && keys::with_window_intents(&ctx, frame.env.direction().is_rtl(), |intents| intents.take(keys::Intent::Cancel));
                if cancel || frame.take_command::<BackstageCommands>().is_some() {
                    event = Some(BackstageEvent::Back);
                }
            }
        });
        BackstageOutput { response: shown.output, event }
    }

    fn entries(&self, ui: &mut Ui, menu_id: Id, entries: &[BackstageEntry<'a, K>], take_focus: bool, event: &mut Option<BackstageEvent<K>>) {
        for entry in entries {
            let selected = !entry.action && entry.key == self.shown;
            let mut button = Button::new(entry.label.clone())
                .icon(entry.icon.clone())
                .id(entry_id(menu_id, &entry.key))
                .variant(Variant::GHOST)
                .sizing(Sizing::FillWidth)
                .align(HAlign::Start)
                .selected(selected)
                .enabled(entry.enabled);
            if selected && take_focus && entry.enabled {
                button = button.request_focus(FocusRequest::Take);
            }
            let response = button.show(ui).response;
            // enter_stop in runtime/focus/nav.rs emits the arrival; held focus on a later pass emits none.
            let arrived = !entry.action && focus::take_own_arrival(ui.ctx(), response.id);
            if entry.enabled && (craft_ui::contract::clicked(&response) || arrived) {
                *event = Some(if entry.action { BackstageEvent::Act(entry.key.clone()) } else { BackstageEvent::Show(entry.key.clone()) });
            }
        }
    }
}

fn entry_id<K: Hash + Debug>(menu: Id, key: &K) -> Id {
    menu.with(("entry", key))
}

/// One child group owns the whole navigation sequence, independently of its visual sections.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(container, unregistered)]
struct Navigation {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    arrival: Option<Id>,
}

impl Navigation {
    fn new(arrival: Option<Id>) -> Self {
        Self {
            common: Common::new(),
            props: ContainerProps::new()
                .sizing(Sizing::Fill)
                .layout(BodyLayout::stack())
                .body_gap(Gap::None)
                .roving(Roving::new(NavShape::Flat).wrap(true)),
            arrival,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
struct NavigationStyle {
    #[style(metrics)]
    metrics: Metrics,
}

impl Component for Navigation {
    const ROLE: Role = Role::GROUP;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    type Style = NavigationStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: NavigationStyleKey) -> NavigationStyle {
        NavigationStyle::default()
    }

    fn access(&self, access: &mut craft_ui::contract::Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(arrival) = self.arrival {
            cx.roving_arrival(arrival);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Navigation {}

/// A side-menu page entry or an action that runs immediately, with its supplied icon.
#[derive(Clone)]
pub struct BackstageEntry<'a, K> {
    key: K,
    label: Label,
    icon: IconSpec<'a>,
    action: bool,
    enabled: bool,
}

impl<'a, K> BackstageEntry<'a, K> {
    /// An entry that shows the keyed page.
    pub fn page(key: K, label: impl Into<Label>, icon: impl Into<IconSpec<'a>>) -> Self {
        Self { key, label: label.into(), icon: icon.into(), action: false, enabled: true }
    }

    /// An entry that runs the keyed action immediately.
    pub fn action(key: K, label: impl Into<Label>, icon: impl Into<IconSpec<'a>>) -> Self {
        Self { action: true, ..Self::page(key, label, icon) }
    }

    /// Whether the entry can be activated.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
}

/// The one page, action or Back event of the pass.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum BackstageEvent<K> {
    /// Show the keyed page.
    Show(K),
    /// Run the keyed action.
    Act(K),
    /// Return from the File view.
    Back,
}

/// The response and the one event of the File view this pass.
#[non_exhaustive]
pub struct BackstageOutput<K> {
    /// The view's response.
    pub response: Response,
    /// The event reported in this pass.
    pub event: Option<BackstageEvent<K>>,
}

impl<K> Outcome for BackstageOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Commands in the File view's scope, after a focused field's own claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui::contract::CommandSet)]
#[command(prefix = "backstage", scope = "backstage")]
#[non_exhaustive]
pub enum BackstageCommands {
    /// Return from the File view with Escape.
    #[command(label = "Back", default = "Escape")]
    Back,
}
