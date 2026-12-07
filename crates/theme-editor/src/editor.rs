//! The editor of the picked colour token in the shown layer: pin it to a colour, make it follow another token, or
//! reset it to its derived value.

use crate::editing::{HeldColor, LayerHeader, ReadOnly, Refusal, color_edits, refusal_help, session_edits};
use crate::scope::{ModeLink, Modes, RoleWrite, Scope, role_edit};
use crate::session::SessionEdit;
use craft_behavior::{EditEvent, EditEvents, Mixed};
use craft_color_ui::ui::ColorPopover;
use craft_theme::edit::{self, Key, Value};
use craft_theme::{ColorOrigin, ColorToken, Mode, Rgba, ThemeDef};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Pattern, Props, Show as _, ShowContainer as _, clicked};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::pickers::Select;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use egui::Ui;

/// The pin and the reference the shown layer holds for a token, and the controls that change them.
#[derive(Pattern, Props)]
pub struct TokenEditor<'a> {
    token: ColorToken,
    origin: &'a ColorOrigin,
    /// The theme as the pass shows it: the live gesture's value while one runs, else the draft.
    theme: &'a ThemeDef,
    scope: &'a Scope,
    /// The mode shown: its pin and reference show, and an unlinked edit writes it.
    mode: Mode,
    link: ModeLink,
    /// Set for a theme that cannot be edited.
    #[prop]
    read_only: Option<ReadOnly>,
    /// The refusal of the last edit, when it is this theme's.
    #[prop]
    refused: Option<&'a Refusal>,
}

impl<'a> TokenEditor<'a> {
    /// An editor of `token` (explained by `origin`) in `scope` of `theme`, shown in `mode`; its edits write the modes
    /// `link` says.
    pub fn new(token: ColorToken, origin: &'a ColorOrigin, theme: &'a ThemeDef, scope: &'a Scope, mode: Mode, link: ModeLink) -> Self {
        TokenEditor { token, origin, theme, scope, mode, link, read_only: None, refused: None }
    }

    /// Shows the editor; the edits its controls made in this pass.
    pub fn show(self, ui: &mut Ui) -> Vec<SessionEdit> {
        let TokenEditor { token, origin, theme, scope, mode, link, read_only, refused } = self;
        let mode = theme.variants.mode_for(mode);
        let modes = Modes::of(link, mode);
        let key = Key::Pin(scope.slot(), mode, token);
        let held = match edit::read(theme, &key) {
            Some(Value::Pin(entry)) => Some(entry),
            _ => None,
        };
        let editable = read_only.is_none();
        let mut edits = Vec::new();
        Section::fixed("Edit").show(ui, |ui, _| {
            LayerHeader::new(scope, modes, read_only).show(ui);

            // The well follows a gesture: a pin held by the shown layer wins over the explained value.
            let shown = held.and_then(|entry| entry.color).unwrap_or(origin.value);
            Field::new("Pin to a colour").show(ui, |ui, cx| {
                let well = ColorPopover::new("Pin colour", Bind::bound(cx.memory::<HeldColor>().of(shown))).wide().show(ui);
                if editable {
                    edits.extend(color_edits(&well.events, "Pin colour", |color: Rgba| {
                        role_edit(theme, scope, modes, token, RoleWrite::Color(color))
                    }));
                }
            });

            let others: Vec<Entry<ColorToken>> =
                ColorToken::ALL.iter().filter(|other| **other != token).map(|other| Entry::new(*other, other.path())).collect();
            let following = held.and_then(|entry| entry.reference).unwrap_or(token);
            let mut field = Field::new("Follow another token");
            if let Some(help) = refusal_help(refused, |refused| matches!(refused, Key::Pin(_, _, at) if *at == token)) {
                field = field.help(help);
            }
            field.show(ui, |ui, _| {
                let select = Select::new("Follow another token", Bind::given(following), &others).enabled(editable).show(ui);
                edits.extend(session_edits(&select.events, "Follow token", |target: &ColorToken| {
                    Some(role_edit(theme, scope, modes, token, RoleWrite::Reference(*target)))
                }));
            });

            let pinned = held.is_some();
            if clicked(&Button::new("Reset to derived").enabled(editable && pinned).show(ui)) {
                let mut reset = EditEvents::new();
                reset.push(EditEvent::set(Mixed::Same(()), (), "Reset token".into(), None));
                edits.extend(session_edits(&reset, "Reset token", |()| Some(role_edit(theme, scope, modes, token, RoleWrite::Follow))));
            }
            if !pinned && editable {
                Text::new("Derived from the seeds.").shade(craft_ui::display::Shade::Muted).show(ui);
            }
        });
        edits
    }
}
