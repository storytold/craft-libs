# craft-theme-editor

The editing library behind ThemeCraft, the gallery's Theme workspace. It holds the editing session of a theme document, the commands that open and save documents, and the panels that show and edit a theme. It owns no window and no suite connection: the host passes in the `SuiteClient`, the `Files` service and the dialog host.

The document model, file formats and the library are described in [docs/suite-themes.md](../../docs/suite-themes.md#editing-themes-in-themecraft).

## Main types

| Type | Role |
| --- | --- |
| `ThemeWorkspace`, `ThemeSubject` | What a host keeps: one `Sessions` map, the `Selection`, the `Scope`, the app layer; the theme under inspection with the explanation the panels share |
| `ThemeSession` | One document: saved theme, draft, running gesture, companion drafts (icon pack, app-icon set), one undo history, `session.saved` |
| `SessionKey`, `ThemeSource`, `SessionEdit` | A document is a built-in or library theme (by id) or a theme file (by path); the source says which, with the file's stamp. Panels send edits as `SessionEdit`s (`Compound` for one undo step) |
| `Selection`, `Scope`, `ModeLink` | The one selection every panel shows (seed, role, part, shape, size, icon, app icon, issue) with its history; where edits write (all apps or one app, standard or high contrast; every mode or one) |
| `ThemeLibrary`, `ThemeList`, `ListedTheme` | The suite library behind the Theme select: listing, opening a session, following its file |
| `ThemeDocuments`, `ThemeCommands` | The document commands and the state machine that runs them, with its dialogs (`NameDialog`, `ConflictDialog`, `NewThemeDialog`, Theme Info over the suite's properties dialog, the unsaved-changes question of Close) |
| `Specimen`, `Specimens` | A theme's thumbnail, a small window in each of its modes, resolved once per theme definition |
| `Drafts` | Draft records written on a timer and restored at the next start |
| `ThemePanels`, `ThemePanel` | The panels, shown by the host; they read the session and send edits out (`PanelsOutput`) |
| `Basics`, `RolesPanel`, `Inspector`, `Problems`, `Changes`, `AppLayerEditor` | Panel views: seeds, shape and sizes; the role tree with source codes; the selection's view (role, seed, part, icon, app icon, size); contrast issues grouped by pair with Show and the Fix Contrast dialog; the draft against the saved theme or its base (`Since`); the app layer |
| `RoleUses`, `UsedBy`, `UseGroup`, `ShowUses` | Where each role shows in the preview, derived from the regions' traces and kept while they stay; the Used by counts and rows, the requests to outline places, and the highlighted roles of a selection (`highlighted_roles`, `traces_for`) |
| `ThemeStatus`, `StatusSummary` | The status bar's base, changes and issues |
| `code` | The short codes of a source (`neutral-6`, `surface.panel`, `#3A3A3A`) every panel formats through |
| `LibraryHost`, `LibraryState` | The Library panel's actions (open, use in apps, delete) and the state it shows |
| `IconsHost`, `AppIconsHost` | File work of the Icons and App icons panels (replace by picker or drop) |

## Commands

| Command set | Commands |
| --- | --- |
| `ThemeCommands` | The File menu: New Theme, Open, Close, Save, Save As, Save a Copy, Revert to Saved, Add to Library, Export (Theme File, Icon Set, App-Icon Set), Theme Info, Stroke Width; `ThemeDocuments::is_enabled` says which apply |
| `WorkspaceCommands` | Copy Code, Scope (All Apps or one app), Remove App Values, Variants (Light and Dark, Light Only, Dark Only), Use in All Apps, Delete, Fix Contrast, Copy Report, Changes Since Saved and Since Base, Revert All; `ThemeWorkspace::command_states` and `ThemeWorkspace::run` |
| `EditCommands` (framework) | Undo and Redo of the shown session, stepped through `ThemeSession`'s history; Copy of a selected value without a text part (`ThemeWorkspace::copy`) |

Panel edits are `SessionEdit`s the host applies with `ThemeWorkspace::apply`; a refused edit is an `EditRefused`.

## How the gallery hosts it

`craft-ui-gallery` holds a `ThemeWorkspace`, a `ThemeDocuments`, a `LibraryHost` and `Drafts` in its shell and viewer state. Each frame it syncs the library, polls the documents, runs the dialogs on the window's dialog host and takes the panels' output.

- **Menus.** One `MenuBar` built from the command sets (`chrome/menus.rs`): File, Edit, View, Theme, Window and Help. It is native on macOS and in the title bar elsewhere. Fired and clicked commands reach one dispatcher, `Gallery::run_command`, which sends `ThemeCommands` to `ThemeDocuments::run`, `WorkspaceCommands` to `ThemeWorkspace::run`, and the View, Panel and Help commands to the viewer. Help › ThemeCraft Help opens the help page in a new tab.
- **Preview host.** The Preview panel shows the context bar over the shown scene, once per side (each mode, or the compared theme), each side an inspected region under its own `ThemeScope`. Scenes: Components, States, the shell scenes, Icons and App Icons. The shown document sets the root theme (`RootEnv::set_library_theme`) and the draft's companions reach the previews through the scope.
- **Pick tool and Used by.** With the pick tool on, a click selects the traced part under the pointer (`Selection::Part`). The regions trace which role each style slot takes; `RoleUses` turns the traces into places, and the preview outlines the places of the selection (Show Uses, Highlight Changes, an Issues row's Show). A place is a component that paints the role in the state it is drawn in; the Used by section lists them by component, slot and state.
- **Status bar.** `chrome/status.rs` shows `ThemeStatus`; each item opens the panel it counts.

The gallery's `theme-editor` feature turns the crate on.

## Features

| Feature | Adds |
| --- | --- |
| `suite` | The stories and the suite-backed trials; implies `screen-testing` |
| `screen-testing` | The panels' stories (`craft_theme_editor::testing`) |

## Tests

All trials are in one integration binary, `tests/it`, one file per area (`app_icons`, `basics`, `changes`, `commands`, `core`, `documents`, `drafts`, `icons`, `inspector`, `library`, `listing`, `panels`, `roles`, `session`, `status`, `uses`, with shared `fixtures`). They drive real input against a temporary suite folder. Run them with:

```text
tools/cl test craft-theme-editor -- <filter>
```

The gallery's trials of the hosted workspace are in `crates/ui-gallery/tests/it/`: `theme`, `library`, `window`, `menus` (the menu bar and its shortcuts), `preview`, `preview_host`, `scenes`, `sampler`, `panels`, and one file per shell scene.
