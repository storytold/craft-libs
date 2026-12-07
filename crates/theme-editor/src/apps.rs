//! The Apps panel: the apps the theme has a section for, each with its control derivation and its own shape, and a row
//! that adds an app by its id. Every edit comes out as session edits, as in the Basics panel.

use crate::basics::{BasicsOutput, Form};
use crate::editing::{ReadOnly, Refusal, refusal_help, session_edits};
use crate::scope::ModeLink;
use crate::session::SessionEdit;
use craft_behavior::EditEvent;
use craft_theme::edit::{Edit, Key};
use craft_theme::variant::Tone;
use craft_theme::{AppId, ControlDerivation, Explained, Mode, Size, ThemeDef};
use craft_ui::buttons::Button;
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Gap, Pattern, Props, Scroll, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::form::{Field, Help};
use craft_ui::layout_components::Stack;
use craft_ui::notices::Notice;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::sections::Section;
use craft_ui::style::TypeRole;
use craft_ui::text::TextField;
use egui::Ui;

/// What a derivation does, as the help of its field.
const CONTROLS_HELP: &str =
    "Shared hover fill: filled controls share the hover fill. Distinct: controls rest on the panel and enforce their contrast pairs, including pins.";

/// The text last typed into the add row that is not an app id, with the reason.
#[derive(Clone, Default)]
struct NotAnId(Option<String>);

/// The theme's app sections as a form. The apps listed are the ones the theme has a section for; the add row takes an
/// app id.
#[derive(Pattern, Props)]
pub struct Apps<'a> {
    theme: &'a ThemeDef,
    explained: &'a Explained,
    mode: Mode,
    size: Size,
    /// Why the session takes no edits: the fields show disabled, under the reason.
    #[prop]
    read_only: Option<ReadOnly>,
    /// The last refused edit: its first error shows at the field of its value.
    #[prop]
    refused: Option<&'a Refusal>,
}

impl<'a> Apps<'a> {
    /// The app sections of `theme`.
    pub fn new(theme: &'a ThemeDef, explained: &'a Explained, mode: Mode, size: Size) -> Self {
        Apps { theme, explained, mode, size, read_only: None, refused: None }
    }

    /// Shows the form across the room offered, scrolling. Returns the edits made in this pass.
    pub fn show(self, ui: &mut Ui) -> Vec<SessionEdit> {
        let Apps { theme, explained, mode, size, read_only, refused } = self;
        let form =
            Form { theme, explained, mode, size, refused, saved: None, link: ModeLink::default(), selected: None, editable: read_only.is_none() };
        let mut out = Vec::new();
        Stack::new().fill().scroll(Scroll::vertical()).gap(Gap::Section).show(ui, |ui, _| {
            if let Some(read_only) = read_only {
                Notice::new(Tone::Info, read_only.notice()).show(ui);
            }
            Stack::new().fill_width().gap(Gap::Section).enabled(read_only.is_none()).show(ui, |ui, _| {
                if theme.apps.is_empty() {
                    Text::new("No app has its own section.").role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
                for id in theme.apps.keys() {
                    app_section(&form, ui, id, &mut out);
                }
                add_row(&form, ui, &mut out);
            });
        });
        out
    }
}

fn app_section(form: &Form<'_>, ui: &mut Ui, id: &AppId, out: &mut Vec<SessionEdit>) {
    let controls = form.theme.apps.get(id).map_or(ControlDerivation::default(), |a| a.controls);
    let entries = [Entry::new(ControlDerivation::Preserve, "Shared hover fill"), Entry::new(ControlDerivation::Distinct, "Distinct")];
    let mut removed = false;
    Section::fixed(id.as_str().to_owned())
        .controls(|ui, _| {
            let remove = Button::new(format!("Remove {id}")).painted("Remove").id_salt(id.as_str()).show(ui);
            removed |= clicked(&remove);
        })
        .show(ui, |ui, _| {
            form.field(
                ui,
                "Controls",
                Some(Help::Text(CONTROLS_HELP.into())),
                |key| *key == Key::AppControls(id.clone()),
                |ui| {
                    let shown = Segmented::new("Controls", Bind::given(controls), &entries).show(ui);
                    out.extend(session_edits(&shown.events, "Controls", |c| Some(Edit::SetAppControls { app: id.clone(), controls: *c })));
                },
            );
            let mut shape = BasicsOutput::default();
            form.shape_section(ui, &mut shape, Some(id), "Shape");
            out.append(&mut shape.edits);
        });
    if removed {
        out.push(SessionEdit::set(Edit::RemoveApp(id.clone()), format!("Remove {id}")));
    }
}

fn add_row(form: &Form<'_>, ui: &mut Ui, out: &mut Vec<SessionEdit>) {
    let refusal = refusal_help(form.refused, |key| matches!(key, Key::AppSection(_)));
    if let Some(id) = app_id_section(ui, "Add app", refusal) {
        out.push(SessionEdit::set(Edit::AddApp(id), "Add app"));
    }
}

/// A section called `title` with the "App id" field: the app id committed in this pass. Text that is not an id stays
/// under the field with the reason, and `refusal` shows when there is none. The Apps panel's add row and the App icons
/// panel's add-by-id row are this.
pub(crate) fn app_id_section(ui: &mut Ui, title: &'static str, refusal: Option<Help>) -> Option<AppId> {
    let mut added = None;
    Section::fixed(title).show(ui, |ui, cx| {
        let typed_wrong = cx.memory::<NotAnId>().0.clone();
        let mut field = Field::new("App id".to_owned());
        if let Some(help) = typed_wrong.map(|why| Help::Status(Tone::Bad, why.into())).or_else(|| refusal.clone()) {
            field = field.help(help);
        }
        let mut verdict = None;
        field.show(ui, |ui, _| {
            let shown = TextField::new("App id", Bind::given(String::new())).show(ui);
            // The add is one step, made when the text is committed.
            for event in shown.events.iter() {
                if let EditEvent::Commit { after: text, .. } | EditEvent::Set { after: text, .. } = event {
                    verdict = Some(match AppId::parse(text.trim()) {
                        Ok(id) => {
                            added = Some(id);
                            None
                        }
                        Err(error) => Some(error.to_string()),
                    });
                }
            }
        });
        if let Some(verdict) = verdict {
            cx.memory::<NotAnId>().0 = verdict;
        }
    });
    added
}
