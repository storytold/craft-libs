//! Stories of the theme panels, over the first built-in theme.

use super::{AppLayerEditor, Basics, EditLayer, Pick, Problems, ReadOnly, SessionEdit, ThemeSubject, TokenBrowser, TokenDetail, TokenEditor};
use craft_theme::edit::apply;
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

/// The explanation of `craft.artcraft` with WordCraft's pins applied; the built-in theme and its app id always resolve.
static WORDCRAFT_EXPLAINED: LazyLock<Explained> = LazyLock::new(|| {
    let theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.artcraft").expect("craft.artcraft is built in");
    let app = AppId::parse("wordcraft").expect("wordcraft is an app id");
    explain_sized(theme, appearance(), Some(&app), &AppSizes::default())
});

/// The first built-in theme in the stories' appearance: the Problems view keys its contrast sweep on it.
fn subject() -> ThemeSubject<'static> {
    ThemeSubject::new(&FIRST, appearance(), &SIZES)
}

#[story(TokenBrowser<'static>, covers = [])]
fn token_browser(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    TokenBrowser::new(&EXPLAINED, data.bind("pick", None::<Pick>)).show(ui);
    StoryOutput::default()
}

// The browser over the app layer: WordCraft's accent and chrome pins show as the roles' values.
#[story(TokenBrowser<'static>, covers = [])]
fn token_browser_with_wordcraft_pins(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    TokenBrowser::new(&WORDCRAFT_EXPLAINED, data.bind("pins_pick", None::<Pick>)).show(ui);
    StoryOutput::default()
}

// A read-only view of the pick: nothing in it takes input.
#[story(TokenDetail<'static>, covers = [], drive = Drive::Never)]
fn token_detail(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    TokenDetail::new(&EXPLAINED).show(ui);
    StoryOutput::default()
}

// The editor of one token: its edits are the story's output, the host applies them.
#[story(TokenEditor<'static>, covers = [])]
fn token_editor(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let theme = &builtins()[0];
    let layer = EditLayer::of(theme, appearance(), None);
    let origin = EXPLAINED.color(ColorToken::SurfacePanel).expect("every colour token is explained");
    let _ = TokenEditor::new(ColorToken::SurfacePanel, origin, theme, &layer).show(ui);
    StoryOutput::default()
}

// The same editor over a built-in theme: every control is off and the notice says why.
#[story(TokenEditor<'static>, covers = [], drive = Drive::Never)]
fn token_editor_read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let theme = &builtins()[0];
    let layer = EditLayer::of(theme, appearance(), None);
    let origin = EXPLAINED.color(ColorToken::SurfacePanel).expect("every colour token is explained");
    let _ = TokenEditor::new(ColorToken::SurfacePanel, origin, theme, &layer).read_only(Some(ReadOnly::Builtin)).show(ui);
    StoryOutput::default()
}

// A click on a pair reports its token; the story keeps the pick, as the host does.
#[story(Problems<'static>, covers = [], drive = Drive::Activate)]
fn problems(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    if let Some(pick) = Problems::new(&EXPLAINED, &subject()).show(ui).picked {
        *data.value("pick", None::<Pick>) = Some(pick);
    }
    StoryOutput::default()
}

/// The size the host has picked in the browser: its override editor shows only for a picked size.
fn picked_size() -> &'static Pick {
    static PICK: LazyLock<Pick> = LazyLock::new(|| {
        let first = EXPLAINED.sizes.first().expect("a built-in theme has sizes");
        Pick::Size(first.path.clone())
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
    let layer = EditLayer::of(&theme, appearance(), None);
    let edits = Basics::new(&theme, &EXPLAINED, &layer, appearance().size).show(ui);
    let kept = data.value("theme", builtins()[0].clone());
    for edit in edits {
        if let SessionEdit::Set { edit, .. } | SessionEdit::Update { edit, .. } = edit
            && let Ok(next) = apply(kept, &edit)
        {
            *kept = next;
        }
    }
    StoryOutput::default()
}

// A built-in theme: the fields show read-only under the notice and send nothing.
#[story(Basics<'static>, covers = [], drive = Drive::Activate)]
fn basics_read_only(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let layer = EditLayer::of(&FIRST, appearance(), None);
    let edits = Basics::new(&FIRST, &EXPLAINED, &layer, appearance().size).read_only(ReadOnly::Builtin).show(ui);
    debug_assert!(edits.is_empty(), "a read-only Basics sends no edit");
    StoryOutput::default()
}
