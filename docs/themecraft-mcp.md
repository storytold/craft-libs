# ThemeCraft for agents: CLI and MCP

Agents make and edit themes through `themecraft-cli`. It runs the same commands as ThemeCraft's menus, so an agent's edit and a person's edit end in the same theme file.

## Set up

1. Install the CLI onto `PATH`: `cargo install --path crates/theme-cli --locked`.
2. Register it as a stdio MCP server. You don't run this in a terminal: the agent tool starts it.

```sh
claude mcp add themecraft -- themecraft-cli mcp --headless --library
```

Other tools take a JSON entry, with absolute folders:

```json
{"mcpServers":{"themecraft":{"command":"themecraft-cli","args":["mcp","--headless","--library","--automation-read-root","/work/themes","--automation-write-root","/work/themes"]}}}
```

3. Restart the agent tool.

`--library` grants the theme library: without it a headless session reads the built-in themes and nothing else. File paths are limited to the automation roots: the agent reads files (`theme_import`) only below a read root and writes (`theme_export`) only below the write root. A root you leave out denies that direction. A bad root makes `mcp` exit 2 before it answers.

## CLI

Exit codes: 0 ok, 1 failed, 2 usage. Text by default, `--json` for JSON on stdout, `error: <code>: <detail>` on stderr.

| Command | Does |
|---|---|
| `themecraft-cli commands [ID] [--filter TEXT] [--json]` | Lists command ids, effect and title; with an ID, its params |
| `themecraft-cli run --cmd ID [--params JSON] ... [--json]` | Runs commands in order on your theme library, stopping at the first error. One `--params` object per `--cmd`, default `{}` |
| `themecraft-cli check FILE... [--json]` | Validates theme files and lists contrast warnings per appearance; exit 1 on errors |
| `themecraft-cli schema` | Prints the theme-file JSON Schema |
| `themecraft-cli mcp ...` | The MCP server on stdio |

The library is the suite folder ThemeCraft uses (`CRAFT_SUITE_DIR` overrides it). Every library change is saved at once as the theme's next version, so open ThemeCraft windows and the other Craft apps pick it up.

```sh
themecraft-cli run \
  --cmd theme.new --params '{"base":"craft.studio-dark","name":"Agent Test"}' \
  --cmd theme.edit --params '{"theme":"agent-test","ops":[{"seed":"accent","color":"#3366cc"}]}' \
  --cmd theme.contrast --params '{"theme":"agent-test"}'
```

## Commands

`format.describe`, `format.schema`, `theme.show`, `theme.explain`, `theme.contrast`, `theme.changes`, `theme.check`, `theme.new`, `theme.edit`, `theme.fixContrast`, `theme.exportTheme`, `library.import`, `themeWorkspace.useInAllApps`, `themeWorkspace.deleteFromLibrary`. `themecraft-cli commands` lists them with their params.

Built-in themes are read-only: start with `theme.new` from one. `theme.edit` takes `ops` applied as one change and one save:

| Op | Meaning |
|---|---|
| `{seed, color, mode?}` | Set a seed colour |
| `{seed, clear: "overrides", mode?}` | Clear the colours set by hand under a seed (alone in its call) |
| `{role, source, mode?, app?, contrast?}` | Set a role from a step, another role, `#hex` or `follow` |
| `{shape, value, app?}` | Set a shape field |
| `{name \| author \| description \| variants \| contrastIntent \| iconPack \| appIcons}` | Set theme metadata |
| `{removeApp}` | Remove an app's section |
| `{revert: "base", keys?}` | Put values back to the base theme's (alone in its call) |

Codes are the theme file's own spellings: `accent-9`, `surface.panel`, `light`/`dark`.

## Error codes

`builtin-read-only`, `not-found`, `id-taken`, `bad-source`, `invalid`, `conflict`, `busy`, `outside-roots`, `exists`, `no-library`, `use-tool`, `window-only`. A refusal may carry `next`, the command or tool to use instead, and `detail`, the param or path concerned.

`conflict` means another app saved the theme after it was loaded: read it again and redo the edit.

## MCP tools and resources

Tools: `agent_folders`, `theme_list`, `theme_inspect`, `theme_import`, `theme_export`, `command_list`, `command_run`, `command_batch`; with the open window also `ui_inspect`, `ui_screenshot`, `control_call`. Tools and commands name the theme `theme`; `theme_inspect` takes `view` (`file`, `explain`, `contrast`, `changes`) and `contrast` (`standard` or `high`, for `explain` and `contrast`). `theme.edit` reports `seeds.<seed>.overrides` for each seed an op touched and, when it is above 0, a `next` that names the `{seed, clear: "overrides"}` op. Read tools carry `readOnlyHint`. Writes go through `command_run` and `command_batch`, never through theme files. Commands that take a path (`theme.exportTheme`, `library.import`) refuse in `command_run` with `use-tool`.

Resources: `themecraft://theme`, `themecraft://commands`, `themecraft://format`, `themecraft://schema/theme.json`.

## Confinement

Relative paths resolve against the roots in order; absolute paths must lie inside a root. `theme_export` never overwrites a file (`exists`). Theme files outside the library are not watched.
