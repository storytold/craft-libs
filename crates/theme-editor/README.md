# craft-theme-editor

The editing library behind ThemeCraft, the gallery's Theme workspace. It holds the editing session of a theme document, the commands that open and save documents, and the panels that show and edit a theme. It owns no window and no suite connection: the host passes in the `SuiteClient`, the `Files` service and the dialog host.

The document model, file formats and the library are described in [docs/suite-themes.md](../../docs/suite-themes.md#editing-themes-in-themecraft).

## Main types

| Type | Role |
| --- | --- |
| `ThemeWorkspace` | What a host keeps: one `Sessions` map, the picked row, and the app layer |
| `ThemeSession` | One document: saved theme, draft, running gesture, companion drafts (icon pack, app-icon set), one undo history, `session.saved` |
| `SessionKey`, `ThemeSource` | A document is a built-in or library theme (by id) or a theme file (by path); the source says which, with the file's stamp |
| `ThemeLibrary`, `ThemeList`, `ListedTheme` | The suite library behind the Theme select: listing, opening a session, following its file |
| `ThemeDocuments`, `ThemeCommands` | The document commands and the state machine that runs them, with its dialogs (`NameDialog`, `ConflictDialog`, New Theme over the suite's New Document dialog, Theme Info over its properties dialog, the unsaved-changes question of Close) |
| `Specimen`, `Specimens` | A theme's thumbnail, a small window in each of its modes, resolved once per theme definition |
| `Drafts` | Draft records written on a timer and restored at the next start |
| `ThemePanels`, `ThemePanel` | The panels, shown by the host; they read the session and send edits out (`PanelsOutput`) |
| `Basics`, `TokenBrowser`, `TokenDetail`, `Problems`, `Changes`, `Apps` | Panel views: name, variants, seeds and shape; the token list; the picked token; contrast issues grouped by pair with Show and Fix, and the Fix Contrast dialog; the draft against the saved theme or its base; per-app overrides |
| `LibraryHost`, `LibraryState` | The Library panel's actions (open, use in apps, delete) and the state it shows |
| `IconsHost`, `AppIconsHost` | File work of the Icons and App icons panels (replace by picker or drop) |

## Commands

| Command set | Commands |
| --- | --- |
| `ThemeCommands` | The File menu: New Theme, Open, Close, Save, Save As, Save a Copy, Revert to Saved, Add to Library, Export (Theme File, Icon Set, App-Icon Set), Theme Info; `ThemeDocuments::is_enabled` says which apply |
| `WorkspaceCommands` | The Edit and Theme menus' own: Copy Code, Scope (All Apps or one app), Remove App Values, Variants, Use in All Apps; `ThemeWorkspace::command_states` and `ThemeWorkspace::run` |
| `EditCommands` (framework) | Undo and Redo of the shown session, stepped through `ThemeSession`'s history; Copy of a selected value without a text part (`ThemeWorkspace::copy`) |

Panel edits are `SessionEdit`s the host applies with `ThemeWorkspace::apply`; a refused edit is an `EditRefused`.

## How the gallery hosts it

`craft-ui-gallery` holds a `ThemeWorkspace`, a `ThemeDocuments`, a `LibraryHost` and `Drafts` in its shell and viewer state. Each frame it syncs the library, polls the documents, runs the dialogs on the window's dialog host and takes the panels' output. The bar's File menu and Theme select route to `ThemeDocuments::run`. The shown document sets the root theme (`RootEnv::set_library_theme`) and the draft's companions reach the previews through a `ThemeScope`. The gallery's `theme-editor` feature turns the crate on.

## Features

| Feature | Adds |
| --- | --- |
| `suite` | The stories and the suite-backed trials; implies `screen-testing` |
| `screen-testing` | The panels' stories (`craft_theme_editor::testing`) |

## Tests

All trials are in one integration binary, `tests/it`, one file per area (`session`, `documents`, `drafts`, `listing`, `basics`, `changes`, `icons`, `app_icons`, `panels`, `editor`). They drive real input against a temporary suite folder. Run them with:

```text
tools/cl test craft-theme-editor -- <filter>
```

The gallery's trials of the hosted workspace are in `crates/ui-gallery/tests/it/theme.rs` and `library.rs`.
