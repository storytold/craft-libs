# craft-theme-editor

The model behind ThemeCraft, the theme editor window (storytold/themecraft). It holds the editing session of a theme document and the commands that open and save documents. It draws nothing and owns no window or suite connection: the host passes in the `SuiteClient` and the `Files` service, shows the questions the commands ask, and draws its own controls.

The document model, file formats and the library are described in [docs/suite-themes.md](../../docs/suite-themes.md#editing-themes-in-themecraft).

## Main types

| Type | Role |
| --- | --- |
| `Sessions`, `ThemeSession` | The open documents; one document: saved theme, draft, running gesture, companion drafts (icon pack, app-icon set), one undo history |
| `SessionKey`, `ThemeSource`, `SessionEdit`, `Compound` | A document is a built-in or library theme (by id) or a theme file (by path); the source says which, with the file's stamp. The host sends edits as `SessionEdit`s (`Compound` for one undo step); a refused edit is an `EditRefused` |
| `ThemeLibrary`, `ThemeList`, `ListedTheme` | The suite library: listing, opening a session, following its file |
| `ThemeDocuments`, `ThemeCommands` | The document commands and the state machine that runs them; the questions it asks are data (`DocumentDialog`: name, conflict, new theme, theme info, stroke width, unsaved changes) |
| `Drafts` (`drafts` feature) | Draft records written on a timer and restored at the next start |

## Commands

`ThemeCommands` are the File menu: New Theme, Open, Close, Save, Save As, Save a Copy, Revert to Saved, Add to Library, Export (Theme File, Icon Set, App-Icon Set), Theme Info and Stroke Width. `ThemeDocuments::is_enabled` says which apply.

## Features

| Feature | Adds |
| --- | --- |
| `drafts` | Unsaved drafts across runs: the recovery folder, or browser storage on the web, one item per draft (`Drafts::open_browser`, `Drafts::in_items`) |
| `testing` | `drafts::testing`: a record store that reports each write, removal and wait and can hold a write or a removal, for trials of the order of draft writes |

## Tests

All trials are in one integration binary, `tests/it`, one file per area (`documents`, `drafts`, `drafts_items`, `listing`, `session`, with shared `fixtures`). They run against a temporary suite folder:

```text
tools/cl test craft-theme-editor -- <filter>
```
