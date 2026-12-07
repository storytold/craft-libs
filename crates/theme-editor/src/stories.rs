//! Stories of the theme panels, over the first built-in theme.

use super::{
    AppLayerEditor, Apps, Basics, Changes, Editing, Inspector, ModeLink, Modes, Problems, ReadOnly, RolesPanel, Scope, Selected, Selection,
    SessionEdit, ThemeSubject, mode_views,
};
use crate::editing::LayerHeader;
use craft_theme::edit::{Change, Edit, PinSlot, Seed, apply, apply_all, diff};
use craft_theme::{AppId, AppSizes, Appearance, ColorToken, Contrast, Explained, Mode, Size, TextSize, ThemeDef, builtins, explain_sized};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;
use std::sync::{Arc, LazyLock};

fn appearance() -> Appearance {
    Appearance { mode: Mode::Light, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

/// The first built-in theme, as a session's draft holds it.
static FIRST: LazyLock<Tracked<Arc<ThemeDef>>> = LazyLock::new(|| Tracked::new(Arc::new(builtins()[0].clone())));

/// No app size overrides.
static SIZES: LazyLock<Tracked<AppSizes>> = LazyLock::new(Tracked::default);

/// The explanation of the first built-in theme; a built-in theme always explains.
static EXPLAINED: LazyLock<Explained> = LazyLock::new(|| explain_sized(&builtins()[0], appearance(), None, &AppSizes::default()));

/// The app whose pins the app-layer stories show.
static WORDCRAFT: LazyLock<AppId> = LazyLock::new(|| AppId::parse("wordcraft").expect("wordcraft is an app id"));

/// The first built-in theme in the stories' appearance: the Problems view keys its contrast sweep on it.
fn subject() -> ThemeSubject<'static> {
    ThemeSubject::new(&FIRST, appearance(), &SIZES)
}

#[story(RolesPanel<'static>, covers = [])]
fn roles_panel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (theme, scope) = (subject().theme(), Scope::new(None, Contrast::Standard));
    let _ = RolesPanel::new(
        &mode_views(ui.ctx(), &subject()),
        theme,
        theme,
        &scope,
        appearance().mode,
        ModeLink::Linked,
        data.bind("pick", Selection::None),
    )
    .show(ui);
    StoryOutput::default()
}

// The panel over the app layer: WordCraft's accent and chrome pins show as the roles' values.
#[story(RolesPanel<'static>, covers = [])]
fn roles_panel_with_wordcraft_pins(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let subject = subject().app(&WORDCRAFT);
    let (theme, scope) = (subject.theme(), Scope::new(Some(WORDCRAFT.clone()), Contrast::Standard));
    let modes = mode_views(ui.ctx(), &subject);
    let panel = RolesPanel::new(&modes, theme, theme, &scope, appearance().mode, ModeLink::Linked, data.bind("pins_pick", Selection::None));
    let _ = panel.show(ui);
    StoryOutput::default()
}

/// The selection the Inspector stories show: a role with a source chain and contrast pairs.
fn selected_role() -> Selected {
    let mut selected = Selected::default();
    selected.select(Selection::Role(ColorToken::SurfacePanel));
    selected
}

// A read-only view of the selected role: nothing in it takes input.
#[story(Inspector<'static>, covers = [], drive = Drive::Never)]
fn inspector(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let modes = mode_views(ui.ctx(), &subject());
    let selected = selected_role();
    Inspector::new(&selected, &modes).show(ui);
    StoryOutput::default()
}

// The role view over a built-in theme: every control is off.
#[story(Inspector<'static>, covers = [], drive = Drive::Never)]
fn inspector_read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let modes = mode_views(ui.ctx(), &subject());
    let selected = selected_role();
    let theme = &builtins()[0];
    let scope = Scope::new(None, appearance().contrast);
    let editing = Editing::new(theme, theme, &scope, ModeLink::Linked).read_only(Some(ReadOnly::Builtin));
    Inspector::new(&selected, &modes).editing(editing).show(ui);
    StoryOutput::default()
}

// The role view with its controls: the edits are the story's output, the host applies them.
#[story(Inspector<'static>, covers = [])]
fn inspector_editing(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let modes = mode_views(ui.ctx(), &subject());
    let selected = selected_role();
    let theme = &builtins()[0];
    let scope = Scope::new(None, appearance().contrast);
    let _ = Inspector::new(&selected, &modes).editing(Editing::new(theme, theme, &scope, ModeLink::Linked)).show(ui);
    StoryOutput::default()
}

// A click on a pair reports its token; the story keeps the pick, as the host does.
#[story(Problems<'static>, covers = [], drive = Drive::Activate)]
fn problems(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    if let Some(pick) = Problems::new(&EXPLAINED, &subject()).show(ui).picked {
        *data.value("pick", Selection::None) = pick;
    }
    StoryOutput::default()
}

/// The size the host has selected in the browser: its override editor shows only for a selected size.
fn picked_size() -> &'static Selection {
    static PICK: LazyLock<Selection> = LazyLock::new(|| {
        let first = EXPLAINED.sizes.first().expect("a built-in theme has sizes");
        Selection::Size(first.path.clone())
    });
    &PICK
}

// The first size is picked, so the override editor and its controls show.
#[story(AppLayerEditor<'static>, covers = [], drive = Drive::Activate)]
fn app_layer_editor(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AppLayerEditor::new(data.bind("sizes", AppSizes::default()), &EXPLAINED).pick(picked_size()).show(ui);
    StoryOutput::default()
}

// Every control edits a theme the story keeps: a set or a gesture's proposal replaces it when the result is valid.
#[story(Basics<'static>, covers = [], drive = Drive::Activate)]
fn basics(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let theme = data.value("theme", builtins()[0].clone()).clone();
    let scope = Scope::new(None, appearance().contrast);
    let edits = Basics::new(&theme, &EXPLAINED, &scope, appearance().mode, appearance().size).show(ui).edits;
    let kept = data.value("theme", builtins()[0].clone());
    for edit in edits {
        if let SessionEdit::Set { edit, .. } | SessionEdit::Update { edit, .. } = edit
            && let Ok(next) = apply_all(kept, edit.edits())
        {
            *kept = next;
        }
    }
    StoryOutput::default()
}

// A built-in theme: the fields show read-only under the notice and send nothing.
#[story(Basics<'static>, covers = [], drive = Drive::Activate)]
fn basics_read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let scope = Scope::new(None, appearance().contrast);
    let edits = Basics::new(&FIRST, &EXPLAINED, &scope, appearance().mode, appearance().size).read_only(ReadOnly::Builtin).show(ui).edits;
    debug_assert!(edits.is_empty(), "a read-only Basics sends no edit");
    StoryOutput::default()
}

/// The first built-in theme with a section for WordCraft.
fn with_section() -> ThemeDef {
    let app = AppId::parse("wordcraft").expect("wordcraft is an app id");
    apply(&builtins()[0], &Edit::AddApp(app)).expect("an empty app section is valid")
}

// Every control edits a theme the story keeps, as the Basics story does.
#[story(Apps<'static>, covers = [], drive = Drive::Activate)]
fn apps(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let theme = data.value("theme", with_section()).clone();
    let edits = Apps::new(&theme, &EXPLAINED, appearance().mode, appearance().size).show(ui);
    let kept = data.value("theme", with_section());
    for edit in edits {
        if let SessionEdit::Set { edit, .. } | SessionEdit::Update { edit, .. } = edit
            && let Ok(next) = apply_all(kept, edit.edits())
        {
            *kept = next;
        }
    }
    StoryOutput::default()
}

// A built-in theme: the fields show read-only under the notice and send nothing.
#[story(Apps<'static>, covers = [], drive = Drive::Activate)]
fn apps_read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let theme = with_section();
    let edits = Apps::new(&theme, &EXPLAINED, appearance().mode, appearance().size).read_only(ReadOnly::Builtin).show(ui);
    debug_assert!(edits.is_empty(), "a read-only Apps sends no edit");
    StoryOutput::default()
}

/// The first built-in theme with its accent seed and a text pin changed: what a draft differs from the saved theme by.
static EDITED: LazyLock<Vec<Change>> = LazyLock::new(|| {
    let saved = &builtins()[0];
    let seeded = apply(saved, &Edit::SetSeed { seed: Seed::Accent, color: craft_theme::Rgba::rgb(200, 60, 90) }).expect("an accent seed is valid");
    let pinned = apply(
        &seeded,
        &Edit::SetPin {
            slot: PinSlot::theme(),
            mode: Mode::Light,
            token: craft_theme::ColorToken::TextNormal,
            color: craft_theme::Rgba::rgb(20, 20, 30),
        },
    )
    .expect("a text pin is valid");
    diff(saved, &pinned)
});

// A Revert on a row or Revert all sends its edit out; the story has no session to take it.
#[story(Changes<'static>, covers = [], drive = Drive::Activate)]
fn changes(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let _ = Changes::new(&EDITED).show(ui);
    StoryOutput::default()
}

// A built-in theme takes no edits: the buttons are off and the notice says why.
#[story(Changes<'static>, covers = [])]
fn changes_read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let _ = Changes::new(&EDITED).read_only(ReadOnly::Builtin).show(ui);
    StoryOutput::default()
}

// No differences: the line says so and Revert all is off.
#[story(Changes<'static>, covers = [])]
fn changes_none(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let _ = Changes::new(&[]).show(ui);
    StoryOutput::default()
}

// Where an editing panel's edits go, here both modes of WordCraft in High contrast: a read-only line of codes.
#[story(LayerHeader<'static>, covers = [], drive = Drive::Never)]
fn layer_header(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    static SCOPE: LazyLock<Scope> = LazyLock::new(|| Scope::new(AppId::parse("wordcraft").ok(), Contrast::High));
    LayerHeader::new(&SCOPE, Modes::Linked, None).show(ui);
    StoryOutput::default()
}

// A built-in theme: the layer line, then the notice that its edits are refused.
#[story(LayerHeader<'static>, covers = [], drive = Drive::Never)]
fn layer_header_read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    LayerHeader::new(&Scope::new(None, Contrast::Standard), Modes::One(Mode::Light), Some(ReadOnly::Builtin)).show(ui);
    StoryOutput::default()
}
