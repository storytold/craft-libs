# Suite themes

A suite theme is a named set of seeds and pins from which every Craft app derives its colours,
shape and size tokens, so one choice in one app can restyle the whole suite. This page is the
reference for theme authors and for app developers adopting the suite theme.

| Crate | Contents |
|---|---|
| [`craft-theme`](../crates/theme/README.md) | Token model, derivation, contrast rules, theme file format, built-ins, selection and its resolution. No egui, no I/O; builds for wasm. |
| [`craft-theme-store`](../crates/theme-store/README.md) | The suite folder: user themes, `selection.json`, the lock/revision protocol and the change watcher. |
| [`craft_ui::style`](craft-framework.md#42-ownership) | The bridge to egui: `UiTokens`, `StyleCx` and the component styles that read them. |

## Tokens

Tokens come in two layers. A theme file only states seeds and exceptions; everything else is
derived.

1. **Primitives**: colour, 12-step ramps, fixed scales (space, radius, stroke, opacity,
   duration, easing, elevation).
2. **Semantic tokens**: `surface.*`, `text.*`, `line.*`, `state.*`, `accent.*`, status, overlay,
   data and caption colours, plus shape, size, space, motion and type tokens.

There are no component tokens: every component computes its look from the semantic tokens, in its
style in the UI library crates.

`resolve(theme, appearance, app)` builds the tokens for one appearance: mode (light, dark),
contrast (standard, high), size (compact, comfortable), text size (small, default, large and
larger) and reduced motion. Derivation order, later steps winning: seeds (the theme's, with the mode's overrides), then ramps, then the theme's pins, then
the app's pins (`apps.<id>`), then the theme's high-contrast pins, then the app's
(`apps.<id>.high_contrast`).

## Theme file (`craft-design-theme`, version 1)

```json
{
  "schema": "craft-design-theme", "schema_version": 1,
  "id": "user.navy", "name": "Navy", "version": 1,
  "variants": "both",
  "contrast_intent": "standard",
  "icon_pack": "craft.carbon",
  "seeds": { "neutral": "#535353", "accent": "#78ADF6",
             "status": { "good": "#85DC6A", "warn": "#E8B046", "bad": "#FF8080", "info": "#78ADF6" } },
  "shape": null,
  "light": { "surface.panel": "#F0F0F0" },
  "dark":  { "surface.panel": "#535353" },
  "high_contrast": { "light": {}, "dark": {} },
  "apps": { "photocraft": { "light": {}, "dark": { "surface.canvas": "#282828" }, "high_contrast": {} } }
}
```

| Key | Required | Value |
|---|---|---|
| `schema`, `schema_version` | yes | `"craft-design-theme"`, `1` |
| `id` | yes | `[a-z0-9][a-z0-9._-]{1,63}`; `craft.` is reserved for built-ins and refused in the library; Windows device names (`con`, `nul`, `com1` ...) are refused as the first dot-separated part |
| `name` | no | display name; default the id |
| `version` | no | the author's revision, default 1 |
| `based_on` | no | `{ "id": "craft.artcraft", "version": 3 }`: the theme this one was copied from (`id`, required, same form as `id`, built-ins allowed) and that theme's `version` at the time (default 1); absent or `null` for a theme made from scratch. A record only: nothing is inherited from the base, and a base that is not installed is not a file error |
| `author` | no | who made the theme, as free text; absent, `null` or empty for none. Older readers ignore the key |
| `description` | no | what the theme is for, as free text; absent, `null` or empty for none. Older readers ignore the key |
| `variants` | no | `"both"` (default), `"light"` or `"dark"` |
| `contrast_intent` | no | `"standard"` (default) or `"low"`: the theme is meant to be soft, and pickers label it "Low contrast" |
| `icon_pack` | no | the id of the icon pack the theme draws its icons from (same form as `id`); absent or `null` draws the suite's default set (Lucide). `craft.lucide`, `craft.phosphor`, `craft.carbon` and `craft.tabler` are the built-in sets, which fall back to Phosphor for icons they lack; other ids name packs in the suite library. A pack that is not installed draws the default icons; it is not a file error |
| `app_icons` | no | the id of the app-icon set the theme draws app icons from (same form as `id`), apart from `icon_pack`; absent or `null`, or an app the set lacks, shows the app's shipped icon. No built-in set exists. A set that is not installed is not a file error |
| `embedded` | no | only in theme files outside the library: the icon pack and app-icon set the theme names, each a whole file of its kind (see "Theme files with embedded sets"). A library file with this key is refused |
| `seeds` | yes | `neutral`, `accent` and `status.good/warn/bad/info`, all required |
| `shape` | no | `null`, or `{ "radius": { control, surface, window, panel, button, pill? }, "radius_offset": { control?, surface?, window?, panel? }, "button_radius": 7, "edge": "flat" or {"bevel": {"width": 1}}, "knob": "round" or "tab", "wells": "square" or "round" }`; `knob` is the shape of a value track's thumb (default `"round"`; Classic's `"tab"` is an upright tab); `wells` is the shape of a colour well that stands on its own, SwatchPair's (default `"square"`; Adwaita, Breeze and Soft are `"round"`); a radius is a number or `"full"`; `radius` needs the first five keys when present and fixes the radii at every Size; `surface` is the radius of popups and menus; `radius_offset` (numbers, negative allowed, a missing key adds nothing) is added to the control, surface, window and panel radii in force, so the theme keeps its own shape at every Size (Soft: control +1, surface +2, window +2, which makes 7/10/14 at Comfortable and 4/6/8 at Compact); a "full" radius is not offset, and a sum below 0 is 0; `button_radius` (a radius) replaces the button radius in force at every Size (Soft: 7; `"full"` gives capsules); `button` and `pill` take no offset; `pill` (switch, slider, progress and badge shapes, clamped to half the part's height) defaults to `"full"`, and Classic sets it to 0 |
| `light`, `dark` | no | colour pins: dotted token path to `#RRGGBB`, `#RRGGBBAA` or a reference `"{token.path}"` (see References); surfaces (`surface.*` except `surface.scrim`) must be opaque. A `seeds` key holds that mode's seed overrides: `neutral`, `accent` and `status.good/warn/bad/info`, each optional; a field it names replaces the theme's `seeds` value in that mode and the rest fall through |
| `high_contrast` | no | `{ "light": {...}, "dark": {...} }`, pins used only in high contrast; no `seeds` key (it is an error there and in `apps`) |
| `apps` | no | per-app `{ light, dark, high_contrast, shape }`, applied over the theme's values for that app; its `high_contrast` pins apply after the theme's; its `shape` (as the theme's `shape`) merges over the theme's key by key for that app: each key it sets wins, `radius_offset` merges per key, and `radius` and `edge` are taken whole; `null` or no key keeps the theme's. A key the app's shape leaves out takes the theme's value, not the Size preset's |

- JSON, at most 256 KiB (a file outside the library with embedded sets: see "Theme files with embedded sets"). `schema_version` is the format; `version` is the author's revision.
- Paths are flat dotted strings (`"surface.panel"`), never nested objects.
- References: a pin value `"{accent.solid}"` takes the final value of that colour token (after derivation and the contrast pass) for the theme, mode, contrast and size being resolved, so it follows the accent when the theme's accent changes. A target the theme pins reads the pinned value, a reference may name another reference, and a derived target reads the value derived from the other references' final values (the theme resolves again with every reference applied until no reference's value changes). References that never settle, such as `"state.selected": "{state.selected_hover}"` where the hover state derives from the selected one, are an error naming the key. It works in `light`, `dark`, `high_contrast` and `apps` maps. A name that is no colour token, and a cycle of references, are errors naming the key and the reference. Only colour pins take references; `seeds` do not.
- A pin map or `seeds` override for a mode the theme lacks is an error when it is not empty.
- Two-variant themes whose modes need different seeds (Pro, Soft) put the differing fields in `light.seeds` or `dark.seeds` instead of pinning the derived colours.
- `write` refuses a theme that would not parse back (`ThemeDef::validate`: pins for a missing
  mode, overrides of the wrong kind, translucent surfaces, negative or non-finite lengths).
- Unknown keys outside the pin maps are allowed and kept byte for byte when the store rewrites
  the file. An unknown path inside a pin map is an error.
- A newer `schema_version` is refused and the file left alone. A file with another `schema`
  (the earlier `craft-theme` format) is skipped by the library and counted, not reported.
- `themecraft-cli check <file>... [--json]` reports every error with its path (`dark."surface.panel":
  not a colour`) and every contrast warning per appearance. Exit code 1 for errors, 0 otherwise.

### Built-in themes

Seventeen themes with 28 mode variants. A theme with both modes is two variants.

| Theme | Id | Modes |
|---|---|---|
| ArtCraft | `craft.artcraft` | light, dark |
| Pro | `craft.pro` | light, dark |
| Pro Light Gray | `craft.pro-light-gray` | light |
| Graphite | `craft.graphite` | light, dark |
| Studio | `craft.studio` | light, dark |
| Solarized Dark | `craft.solarized-dark` | dark |
| Solarized Light | `craft.solarized-light` | light |
| Adwaita | `craft.adwaita` | light, dark |
| Breeze | `craft.breeze` | light, dark |
| Classic | `craft.classic` | light |
| Soft | `craft.soft` | light, dark |
| Tokyo Night | `craft.tokyo-night` | light, dark |
| Gruvbox | `craft.gruvbox` | light, dark |
| Nord | `craft.nord` | dark |
| One Dark | `craft.one-dark` | dark |
| VectorCraft Modern | `craft.vectorcraft-modern` | light, dark |
| VectorCraft Modern Medium | `craft.vectorcraft-modern-medium` | light, dark |

`craft.soft` has `contrast_intent: low`. `craft.app-default` is not a theme: it stands for the
app's own palette, and settings lists it beside the others. High contrast is a setting, not a
theme. `SUITE_DEFAULT` is `craft.artcraft`.

## Contrast rules

Users must be able to tell text and state indicators apart; nothing else is a rule.

High contrast meets every minimum below: it moves pinned values that miss one. Standard contrast follows the theme's design: a pinned value never moves, and a pair it misses is reported as a warning (the `warning =` lines of the token dumps), not a failure. Colours a theme leaves unpinned are still derived to meet the Standard minimums.

| Pair | Standard | High |
|---|---|---|
| `text.normal`, `text.muted`, `text.faint` on surfaces (background, panel, chrome, raised, sunken, control), `state.hover` and `state.pressed` | 4.5 | 7 |
| `text.on_selected` on `state.selected` and `state.selected_hover`; `text.on_inverse` on `surface.inverse` | 4.5 | 7 |
| `accent.text` on `surface.panel`, `surface.raised` and `surface.sunken`; `accent.on_soft` on `accent.soft` | 4.5 | 7 |
| Status text (`status.good.fg` ...) on `surface.panel`, `surface.raised` and its own `status.*.bg` | 4.5 | 7 |
| `text.on_accent` on `accent.solid`, `accent.hover` and `accent.pressed`; `text.on_strong` on `accent.strong`, `accent.strong_hover` and `accent.strong_pressed`; `text.on_status` on the status solids and their hover and pressed steps | 4.5 | 7 |
| `line.focus` on the surfaces; `accent.solid` on the control surfaces (panel, raised, sunken: checked and selected marks); `line.mark` (slider marks and ticks, the badge ring) on the control surfaces, `state.hover` and `state.pressed`; `overlay.stroke`, `overlay.cursor` and `overlay.caret` (the text caret of an editor on the canvas, which follows `overlay.stroke` unless a theme pins it) on `overlay.halo` over black and over white | 3 | 4.5 |
| State cues: `accent.border` (the outline of a selected or on control) on the control surfaces; `overlay.handle_stroke` on `overlay.handle_fill` (a selected anchor against a hollow one); the data channel colours (`data.red` ... `data.yellow`) on `surface.sunken` (a curve editor's plot) | 0 (listed, never warned) | 4.5 |
| The thumb of a canvas scroll bar (`text.faint`, `text.muted`) on its track (`surface.chrome`) | 0 (listed, never warned) | 3 |

Component styles in `craft-ui` derive their state fills from these tokens. In high contrast a selected or on state is identifiable (WCAG 1.4.11): a fill, an edge or a mark reaches 4.5 on what it sits on. Where a fill carries the state alone, it moves along OKLCH lightness to the nearest step that does, with its text still readable on it (`craft_theme::Identify`, `identifiable_outline`). The hover fill of a list row stays at least 1.12:1 from the rest surface and from the selected fill (`visible_hover`), so the mouse cue always shows. Standard contrast keeps the theme's own fills and has no minimum for these cues.

Hover, pressed, dividers and disabled text have no rule, and control edges have none in Standard, so they take their derived
or pinned values in Standard contrast (and in High contrast, for hover, pressed, dividers and disabled text), as do the guide colours and `overlay.line`, the bare accent
line of a transform box, path outlines, a pen draft and warp boundaries, and `overlay.ghost`, the
draft a drag shows before it commits (a shape being drawn, moved layers), which follows
`overlay.line` unless a theme pins it: a bare line on an image can't promise a ratio. A pinned
`overlay.ghost` or `overlay.caret`, like a pinned `overlay.cursor`, keeps its pin under a user's accent. `overlay.handle_stroke` follows `overlay.stroke`, pinned or not, and the
contrast pass moves it from there as far as `overlay.handle_fill` needs; so a theme that pins an
`overlay.stroke` failing on the white handle fill gets handle outlines off its pin, and no
warning names them. A translucent fill is measured over `surface.panel`.
`text.on_selected` defaults to `text.normal`'s ramp step, so a neutral selection looks like the
rest of the text and a coloured one (a navy or blue selection) gets its own readable text.
`text.on_strong` is white, and `accent.strong` is `accent.solid` with only its OKLCH lightness
moved, as far as white text needs to reach the minimum: the accent itself where white already
reads on it, a slightly deeper accent where it doesn't (Pro's dark #378EF0 becomes #1B77D7). A
`accent.strong_hover` and `accent.strong_pressed` are `accent.strong` with its lightness moved away from the text (darker under white text) by the distance `accent.hover` and `accent.pressed` lie from `accent.solid`, in every appearance, so the three fills differ and the variants read wherever `accent.strong` does. Accent fills that carry text use the strong pair; fills without text (check marks, slider fills) use `accent.solid`. A
pinned `accent.strong` stays in standard contrast; unpinned text on it turns black where white
misses, as on the other solid fills, and pinned text that misses is reported.

| | Standard contrast | High contrast |
|---|---|---|
| Unpinned colour that misses | moved to the minimum | moved to the minimum |
| Pinned colour that misses | kept, reported as a warning | fixed, pins included |
| Pinned text on solid fills that misses | kept; the unpinned fills under it move | fixed, pins included |
| State fill under text that cannot reach 7 | n/a | the fill moves away from the text, as far as needed |

A failing pair is reported once, as the semantic pair.

A theme with `contrast_intent: standard` should resolve with no warnings; built-ins do in both
contrasts, except the soft themes in standard contrast.

## Selection

The suite has one selection, in `selection.json` of the suite folder: the suite's choice ("All apps"), each app's own
choice, and the library themes shown in the apps. Each field is set once a user picks it; an app shows its own
choice's field, else the suite's, else its own default, so one app's default never reaches the others.

```json
{ "schema_version": 2, "revision": 17, "library_revision": 4,
  "suite": { "theme": { "light": "craft.artcraft", "dark": "craft.graphite" },
             "mode": "system", "contrast": "system", "size": "compact", "text_size": "small" },
  "apps": { "photocraft": { "theme": { "dark": "hot-dog-stand" }, "mode": "dark" },
            "wordcraft": { "mode": "light" } },
  "shown": ["hot-dog-stand"],
  "adopted": ["photocraft", "wordcraft"],
  "written_by": "pdfcraft 0.15.0" }
```

| Field | Values |
|---|---|
| `suite.theme.light`, `suite.theme.dark` | a theme id per mode; each slot optional |
| `suite.mode` | `light`, `dark`, `system` |
| `suite.contrast` | `standard`, `high`, `system` |
| `suite.motion` | `full`, `reduced`, `system` |
| `suite.size` | `compact`, `comfortable` |
| `suite.text_size` | `tiny`, `small`, `medium`, `large` |
| `apps.<app id>` | the app's own choice: the same fields as `suite`, each optional; the key is the app's `AppInfo::id` |
| `shown` | the library themes shown in the apps' theme menus and pages ("Show in apps"); built-ins are always shown |
| `favorites` | the themes marked as favourites, for every app; optional |
| `adopted` | the apps that have adopted the suite, by app id: each kept the look it showed before as its own choice, once (see [In an app](#in-an-app)); optional |

- Picking a two-variant theme sets both slots; a single-variant theme sets only its own mode's
  slot.
- A write names its scope (`Scope::Suite` or `Scope::App(id)`) and merges field by field into that choice. A suite
  write also clears the fields it sets from every app's own choice, so "All apps" reaches every app; an app's
  choice left with no field is removed and the app follows the suite again.
- Picking a library theme in any scope adds it to `shown`. New library themes start hidden. The apps list the
  built-ins, the `shown` themes and every library theme in use (`Accepted::shown_in_apps`). An import for the apps
  (`Store::import_with` with `show_in_apps`) adds the theme to `shown` in the same library change. A file without `shown`
  reads as the suite's library themes. A theme in use can't be hidden or deleted (`InUse`); deleting a theme drops
  it from `shown`.
- Version 1 files (`suite.theme` a string, `mode` only) are read by putting the theme in both
  slots; the next write is version 2. A `schema_version` of 3 or above is refused and never
  changed. Keys the app doesn't know are kept on every write, in `suite` and each app entry too, so builds
  that predate `apps` and `shown` keep them.
- No `selection.json` means nobody has chosen anything. Besides the user's picks, an app writes it once, on its
  first start with the suite: its adoption (see [In an app](#in-an-app)).

### In an app

An app's appearance is its own choice over the suite's. Each field (theme per mode, mode, size, text size, contrast,
motion) is either the app's own or followed from the suite; an app with no entry follows the suite in every field.

What a user sees and does:

- **Follow the suite, or choose.** The Appearance group of the app's Preferences shows what the app shows. Its Apply to
  row picks where a change goes: **This app** (the default each time Preferences opens) writes the app's own choice;
  **All Apps** writes the suite's choice and clears the fields it sets from every app's own choice, so it reaches
  every app. Switching Apply to keeps the edits made so far.
- **Use the Same as All Apps** clears the app's whole own choice, so it follows the suite in every field again. The
  status line under Apply to says whether the app follows the suite or holds its own fields; a row whose field the app
  sets itself ends with "{App} only" while Apply to is This app.
- **Preview while Preferences is open.** A dialog that waits for OK shows the draft in this app only and writes
  nothing; Cancel restores nothing. Other apps change on OK.
- **Import.** Import Theme… in the group, Import Theme… in the Appearance menu and a `.crafttheme` file dropped on any
  window install the theme, shown in the apps. While Preferences is open the new theme is picked in its draft (OK uses
  it, Cancel leaves it installed but unused). Otherwise a "Theme installed" question offers Not Now, Use in All Apps
  and Use in {App}. A theme that is already installed, or a different one that holds its id (Keep Both installs a
  copy), gets its own answer.
- **Remove.** A theme's row menu has Remove…, with a confirmation. It is disabled, with the users named, while the
  suite, any app or the draft uses the theme. Removing deletes the theme file for every app and ThemeCraft.
- **Favourites** are suite-wide (`Accepted::favorites`, the `favorites` key of `selection.json`). A theme's row shows a
  star; the Appearance menu lists the favourites.
- **The Appearance menu** is for quick switching: every pick writes this app's own choice only. All Apps and Use the
  Same as All Apps live in the group.
- **Adoption.** An app keeps the look it showed before it followed the suite, as its own choice in every field, until
  the user changes it in that app or picks All Apps. A new install has nothing to keep and follows the suite.

In the code:

- `SuiteChoice::with_defaults(&AppDefaults)` fills the unset fields from the app's
  `AppDefaults { theme: ThemePair, mode, size, sizes: AppSizes }`. `sizes` is the app's own size
  overrides, read from its `sizes.json` with `AppSizes::parse`: base values (`size.control.md`,
  `space.gap.row`, `radius.button`, `typography.body.size`) that derived sizes follow. `all`, `compact` and `comfortable` hold the paths; a size set's
  own map wins over `all`. Themes don't set sizes.
- An app's own choice is its `apps` entry, not a preference: `Accepted::choice(&Scope::App(id))` is
  `suite.with_app(&entry)`, the app's fields over the suite's, and `SuiteClient::shown(&scope)` adds the changes on
  their way. `SuiteClient::follow_suite(app)` removes the entry. The component set is never stored; it is
  `AppDefaults::set`.
- `resolve_selection(&selection, system, fallback_mode, &defaults, app, lookup)`, with `lookup` a
  `&mut dyn FnMut(&ThemeId) -> Option<ThemeDef>` (`&mut |id| store.theme(id)`), returns
  `Shown { theme, appearance, resolved, notices }`. `System` mode or contrast uses what the OS
  reports (`SystemAppearance`); with no answer, mode uses `fallback_mode` (notice
  `SystemSilent`) and contrast is standard.
- `theme_for(&pair, mode, &defaults, lookup)` picks the theme for one mode. An unknown theme id falls back to the
  app default's slot, then to `SUITE_DEFAULT`, with an `UnknownTheme` notice. A single-variant theme in the other mode's slot shows its own variant
  (notice `OnlyVariant`).
- A UI app follows the suite through `craft::ui::shell::SuiteFollow` (craft-framework.md 2.2): it holds the app's
  `SuiteClient`, its app id and its `AppDefaults`, and puts the result into the app's `RootEnv` each frame, a
  library theme as its definition (`RootEnv::set_library_theme`), and the library icon packs and app-icon sets its
  themes name (`RootEnv::set_icon_packs`, `RootEnv::set_app_icon_sets`). A theme editor's preview drops the user's
  accent with `ThemeScope::without_accent`.
- `SuiteFollow::follows` names what the app takes from its choice: `Follows::Appearance` (the default) puts the theme,
  mode, contrast, motion, size and text size at the root; `Follows::Theme` puts only the theme, its icon packs and
  app-icon sets there, for an app whose own controls set the other values. ThemeCraft follows `Follows::Theme`: its
  mode and size controls are the component browser's view, and its preview toggle puts the open draft over the
  followed theme.
- `SuiteFollow::frame(ctx, &mut input)` runs once per frame: it syncs with the suite, carries the import and removal
  steps on, applies the followed values to `input.root` and claims `.crafttheme` drops in the runtime
  (`FrameInput::claimed_extensions`), so the app's own drop targets never see them. `take_dropped(&mut output)` takes
  the claimed files from `FrameOutput::claimed_files`; call it before the app reads `output`.
- `SuiteFollow::adopt(ShownBefore)` runs on every start, right after `SuiteFollow::new` or `open`,
  in apps that showed an appearance of their own before they followed the suite. The first time, one write puts the app
  in `adopted` and gives its own choice every field it showed: the fields its entry already holds, over what it
  showed, over its `AppDefaults`. Once the app is in `adopted` the call sends nothing, so a later pick or a choice
  cleared with Use the Same as All Apps is never pinned again. `ShownBefore` says what the app showed:

  | `ShownBefore` | The app showed | Pass it when |
  |---|---|---|
  | `Nothing` | nothing; it follows the suite | the app has no preferences file: a new install |
  | `Own(SuiteChoice)` | these fields over its defaults, ignoring the suite | its earlier builds kept the appearance in its own preferences; unset fields are its defaults |
  | `Suite` | the suite's choice over its defaults, read from the file when the adoption is written | its earlier builds read the suite's fields |

  `SuiteFollow::adopted()` is true once the suite holds the adoption; only then does the app drop the preference keys
  it kept its earlier look in, so a crash between the two writes loses nothing. A failed adoption shows as the client's
  failure, with Retry, and the next start tries again.
- `SuiteFollow::view()` returns the app's `SuiteView` (`app`, `suite`, `own`, `shown`, the library `snapshot` and
  `importing`) for the group. `choose(change)` writes a `SelectionChange` to the app's own choice (the menu's path).

- An app ships its icon on its host (`HostBuilder::app_icon(AppIconSource)`: the SVG master and optional 16, 24 and
  32 point drawings, each `include_bytes!` of an `assets/app-icon/` file). The app's icon is the entry for its
  `AppInfo::id` in the app-icon set the shown theme names, else the shipped one (`EnvView::app_icon`). The window
  icon on Windows and Linux and `AppIcon::app` show it and follow a theme change at once; macOS keeps the bundle's
  icon.

## Appearance group

`craft::ui::patterns::preferences::appearance::AppearanceGroup` is the Appearance group of every app's Preferences. It
has the same rows in every app and no options: Apply to (with its status line and Use the Same as All Apps), Mode,
Theme (a list with Built-in and Installed sections, a `ThemeThumbnail` per row, and Import Theme… under it), Size, UI
Font Size, Contrast and Motion. Its words are `AppearanceWords`.

```rust
let mut draft = AppearanceDraft::default();        // the host keeps it, bound as a `Bind<AppearanceDraft>`
let view = follow.view();                          // SuiteFollow::view
let out = AppearanceGroup::new(&view, bind).show(ui);
if let Some(action) = out.action { follow.run(action); }
```

`AppearanceGroup::new(&SuiteView, Bind<AppearanceDraft>)` edits the draft only. `AppearanceGroupOutput` holds the
`response`, `changed` (the draft changed this pass) and `action: Option<AppearanceAction>`: `Import`, `Remove(ThemeId)`
or `Favorite(ThemeId, bool)`. These are library changes that run at once, outside the draft; the host passes the action
to `SuiteFollow::run`.

### The draft

`AppearanceDraft { target: Target, same_as_all_apps: bool, change: SelectionChange }` is what the user asked for and
where it goes. `Target` is `ThisApp` (default) or `AllApps`. `SuiteFollow::commit(draft)` writes it: first it clears
the app's own choice when `same_as_all_apps` is set, then it writes `change` to the target scope. The rows show the
edited choice, the draft applied over the suite's (All Apps, or Use the Same as All Apps) or over the app's own
choice over the suite's. `SuiteClient::shown_with(&AppId, &AppearanceDraft)` returns that choice.

### Per host kind

| Host | Draft lives | While editing | Written |
|---|---|---|---|
| Dialog with OK and Cancel (`PreferencesMode::Staged`), also a dialog that applies live but keeps Cancel (`LiveCancel`) | In the host's model | Each pass while the group is open: `follow.preview(Some(&draft))`. The app shows the draft in this app only; nothing is written. | OK or Apply: `follow.commit(draft)`, which ends the preview. Cancel: `follow.preview(None)`; nothing to restore. |
| Live window (`PreferencesMode::Live`) or a backstage page | An empty draft the group edits | Each pass that reports `changed`: `follow.commit(draft)`, then the host empties the draft. | Each change |

`preview` with the draft already shown is no work. A host calls `preview(Some(&draft))`, a Live host with its empty
draft, while its group shows, because that tells the follow where an import lands: while a preview is set, every
import (the group's, the menu's or a drop on any window) goes to `SuiteFollow::take_imported`, which returns the
installed `ThemeId` once. The host puts it in the draft with `SelectionChange::pick_theme` and shows the page that
holds the group; the list scrolls to the theme. With no preview set, the "Theme installed" question appears instead,
and its Use in answers commit at once. A theme the previewed draft picks counts as in use for Remove.
`SuiteFollow::importing()` is true from an Import until its theme is installed or the picker is cancelled; the view
carries it, and the group disables Import Theme… meanwhile.

With All Apps as the target, the preview shows only in this app. A commit that another app's write blocks shows the
client's conflict notice (`SuiteClient::conflict`) with Apply Mine.

### Where the group goes

- **In the Preferences window.** Give the page's first Appearance group one `RowKind::CustomRows` row and draw the
  group from `PreferencesModel::custom_row`. The window adds no label, so the group's own rows carry theirs. The page
  puts its groups on one label column.
- **In an app's own UI** (a backstage page, a settings screen). Wrap the group, with the app's own rows if any, in one
  `FieldGroup` so every label shares a column.
- **App-specific rows** (the app's own colour, scale or document options) go in the app's own group directly after the
  Appearance group, never inside it.

### The Appearance menu

`craft::menu::ThemeMenu::of(&follow.themes(), follow.selection())` builds the Appearance submenu: Mode radios (Sync with
System, Light, Dark), Favorites (the app passes `.favorites(&ids)` from `SuiteClient::accepted().favorites`), Light
Theme and Dark Theme submenus with Built-in and Installed headings, Next Mode, Import Theme…, and Appearance Settings….
Each row's command runs `ThemeChoice::from_command(..)`, and the app handles the result:

| `ThemeChoice` | What the app does |
|---|---|
| `Mode(ModeChoice)`, `Theme { id, dark }`, `NextMode` | `follow.choose(choice.change(follow.selection())?)` writes this app's own choice. A theme row sets that mode's slot and switches a fixed mode only when the theme lacks it (Sync stays). Next Mode steps Sync, Light, Dark. |
| `Import` | `follow.run(AppearanceAction::Import)` |
| `Settings` | Opens Preferences on the page that holds the group, and scrolls to it. |

`Import` and `Settings` have no `change`; `ThemeChoice::change` returns `None` for them. On macOS the submenu has
`ItemRole::Appearance`, which `mac_layout` places after Settings… and Language.

## Suite folder and store

`SuiteDir::resolve(app_isolated)` picks the folder in this order:

1. `CRAFT_SUITE_DIR`. Set but empty: in memory, nothing on disk is read or written.
2. In memory when the app runs without a disk store (`app_isolated`: constructors, tests,
   portable installs).
3. `ArtCraft/themes` under the local config folder: `~/.config` on Linux and the BSDs,
   `~/Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows.

Web builds keep the suite in the page's localStorage (see [In the browser](#in-the-browser)): in memory when
`app_isolated`, or when the page has no localStorage it may use (`DirSource::NoBrowserStorage`: a worker, private
modes, a sandboxed frame).

```text
ArtCraft/themes/selection.json                     suite selection and revisions
ArtCraft/themes/selection.lock                     lock file, never deleted
ArtCraft/themes/library/<id>.json                  one user theme per file
ArtCraft/themes/icons/<id>.json                    one icon pack per file
ArtCraft/themes/app-icons/<id>.json                one app-icon set per file
ArtCraft/themes/selection.broken-<unix-ts>.json    a damaged selection, moved aside on the next write
```

Reading never creates anything; the folder appears with the first write.

### Writes

Reads take no lock; every write replaces the file by atomic rename. A write takes the exclusive
`selection.lock` (retries for 2 s, then `Busy`), reads `selection.json`, merges, writes with
`revision` one above the file's, and checks the file again just before the rename.

A damaged `selection.json` (or one over 64 KiB) is moved to `selection.broken-<unix-ts>.json`
before the next write. A file from a newer build gives `TooNew` and stays read-only.

`Store::update(base, change)` takes the state the user's change was made on and a
`SelectionChange` with the fields that changed (`theme_light`, `theme_dark`, `mode`, `contrast`,
`size`, `text_size`). Per field:

| Field | Disk | Result |
|---|---|---|
| not changed | anything | disk's value |
| changed | not chosen | mine |
| changed | equal to mine | disk's value |
| changed | another value, equal to base's | mine |
| changed | another value, not base's | conflict: another app chose it after the caller read |

A conflict returns `Conflict { disk, mine }` and writes nothing; the app offers "Apply mine".
A change naming a library theme that no longer exists is `NotFound`.

Library operations take the same lock and bump `library_revision`:

- **Import** validates the file and writes its original bytes to `library/<id>.json`, never
  replacing a file (`IdExists`); "import as copy" picks the first free `<id>-2`, `<id>-3` ...
- **Save** replaces a library theme with new bytes when its file still has the stamp the caller
  loaded it with; a file another app replaced since is `Changed` and stays as it is. Built-ins
  are refused (`BuiltIn`).
- **Delete** refuses built-ins and a theme the suite's choice or any app's own choice uses, in either mode (`InUse`),
  and removes the theme from `shown` and `favorites`.
- **Favorite** (`Store::favorite(id, on)`) marks or unmarks a built-in or library theme as a favourite of every app;
  a change that alters nothing writes nothing.
- **Follow suite** (`Store::follow_suite(app)`) removes an app's own choice, never conflicts and writes nothing when
  the app has no entry.
- **Adopt** (`Store::adopt(app, defaults, before)`) marks the app in `adopted` and, unless `before` is `Nothing`,
  fills its own choice in every field, in one write; it never conflicts and writes nothing for an app already marked.
  Nothing clears the mark.
- **Export** returns a library theme's stored bytes, or a built-in written as a theme file.

Ids a user couldn't create (`craft.` prefix, device names) are `NotFound` and never reach the
file system. A failed write is undone and the error returned.

Importing a theme that names a library icon pack the library doesn't have still works:
`Imported::missing_pack` names the pack, and the theme draws the default icons until it is added.

### Icon pack files

An icon pack is one JSON file in `icons/`, read and written by `craft_theme::icon_pack`:

```json
{
  "schema": "craft-icon-pack", "schema_version": 1,
  "id": "user.rounded", "name": "Rounded", "version": 1,
  "base": "craft.phosphor", "stroke_width": 1.5,
  "icons": { "close": "<svg ...>...</svg>", "arrow-left-right": "<svg ...>...</svg>" }
}
```

| Key | Required | Value |
|---|---|---|
| `schema`, `schema_version` | yes | `"craft-icon-pack"`, `1`; a newer version is `TooNew`, another schema `OtherSchema` |
| `id` | yes | the pack id, which is also the file name; `craft.` ids are the built-in sets and are never files |
| `name` | no | display name; default the id |
| `version` | no | the author's revision, default 1 |
| `base` | no | the built-in set (`craft.<set>`) the icons the pack does not draw fall back to; absent, or an id this build lacks (logged), the default set. Never a library pack |
| `stroke_width` | no | the drawings' own stroke width in view-box units, above 0. Set, every `stroke-width` is scaled to the theme's icon stroke; absent, drawn as drawn |
| `icons` | yes | icon id (`[a-z0-9][a-z0-9_-]{0,63}`: catalog names use `_`, app icon names `-`) to SVG text of at most 64 KiB. Ids no catalog or running app has are kept |

A pack file is at most 4 MiB; unknown top-level keys are kept and written back. The SVG text is
checked once, when an app builds the run-time pack (`IconPacks::follow` over `Snapshot::active_packs`): a drawing
that fails falls back to the default icon.

Packs take the same lock and `library_revision` as themes. `import_icon_pack` (with "as copy"),
`save_icon_pack` (stamp-checked), `export_icon_pack` and `load_icon_pack` work as their theme
counterparts. `delete_icon_pack` refuses a pack that a theme in either suite slot names (`InUse`);
other themes that name it draw the default icons. Built-in ids are `BuiltIn`.

### App-icon set files

An app-icon set is one JSON file in `app-icons/`, read and written by `craft_theme::app_icons`. It holds each app's
own icon, keyed by app id, apart from the in-app icon pack:

```json
{
  "schema": "craft-app-icons", "schema_version": 1,
  "id": "user.aurora", "name": "Aurora", "version": 1,
  "apps": {
    "photocraft": {
      "master": { "svg": "<svg ...>...</svg>" },
      "sizes": { "16": { "png": "iVBORw0KGgo..." }, "32": { "svg": "<svg ...>...</svg>" } }
    },
    "pdfcraft": { "master": { "png": "iVBORw0KGgo..." } }
  }
}
```

| Key | Required | Value |
|---|---|---|
| `schema`, `schema_version` | yes | `"craft-app-icons"`, `1` |
| `id` | yes | the set id, which is also the file name; `craft.` ids are refused |
| `name`, `version` | no | as in pack files |
| `apps` | yes | app id to its icon: `master` (required) and `sizes` (optional, keys `16`, `24`, `32`) |

A drawing is an object with one of `svg` (full-colour SVG text) or `png` (base64 PNG data).

| Drawing | SVG | PNG |
|---|---|---|
| master | at most 256 KiB | square, 1024 to 4096 px, at most 2 MiB |
| `16`, `24`, `32` | at most 64 KiB | square, 1 to 4 times the size, at most 64 KiB |

A set file is at most 32 MiB; unknown keys at the top level and in each app's entry are kept. Only a PNG's
header is read when the file is parsed; images and SVG text are checked once, when an app builds the run-time set
(`AppIconSets::follow` over `Snapshot::active_app_icons`): an SVG must parse and have a square view box. A master
that fails shows the app's shipped icon, and a small drawing that fails shows the master. Errors name the entry
(`apps.pdfcraft.master.png`).

App-icon sets have the same store operations as packs: `import_app_icons`, `save_app_icons`, `export_app_icons`,
`load_app_icons`, `app_icon_sets`, and `delete_app_icons`, which refuses a set that a theme in either suite slot names.

### Theme files with embedded sets

A theme saved outside the library travels as one file: its `embedded` key holds the icon pack and the app-icon set
the theme names, each as the whole file of its kind. `craft_theme::format::parse_shared` reads such a file (at most
256 KiB + 4 MiB + 32 MiB, the theme and the two files it can carry); each embedded set keeps its own format's checks
and limits and must have the id the theme names. `format::parse`, which the library uses, refuses `embedded`.

`Store::import` of such a file adds the sets first, in the same library change as the theme. A set whose id is free,
or taken by a file with the same content (the same text once parsed and written again), keeps its id; a set whose id
is taken by other content is added as `<id>-<n>`, and the stored theme names the copy. The stored theme carries no
`embedded` key and is otherwise byte for byte the file's. `Imported::installed` lists the sets added.

### Watching

Apps use `SuiteWatch::open(dir, options, wake)`, which owns the store on a worker thread and
publishes an immutable `Snapshot` (`accepted`, `index`, `active`, `packs`,
`active_packs`, `app_icon_sets`, `active_app_icons`, `problems`, `results`, `generation`).
`active` holds the library themes the suite and the apps' own choices use; `Snapshot::app_themes()` is the list the
apps' menus and pages show. `active_packs` and `active_app_icons` hold the library icon packs and app-icon sets those
themes name, and also those named by `Op::Shown` (`SuiteClient::set_shown`), the ones
an app shows besides its themes' own, such as an open draft's. The worker checks the stamp of `selection.json` and of the themes, packs and
sets in use every 500 ms, compares bytes every 10 s, and lists the library's files only when
`library_revision` changes or on `Op::Rescan`. Each change publishes a snapshot and
calls `wake` once.

Each frame the app compares `generation()` (one atomic load) with its cache key and rebuilds its
styles only when it changed. Changes go through `request(Op)`: `Update`, `Import`, `Save`,
`Delete`, `Export`, their icon pack counterparts `ImportPack`, `SavePack`, `DeletePack` and
`ExportPack`, their app-icon set counterparts `ImportAppIcons`, `SaveAppIcons`, `DeleteAppIcons` and
`ExportAppIcons`, `ShowInApps`, `Rescan` and `Shown`; the result appears in `snapshot().result(id)`. `SuiteWatch::memory()`
runs without a thread, applying each request before it returns.

The lock file and revision protocol follow
[pdfcraft#1090](https://github.com/storytold/pdfcraft/pull/1090).

### In the browser

A web build keeps each file as one localStorage item, keyed by its path in the folder above under `ArtCraft/themes/`,
through craft-settings' `Items` (the layer app settings use too). The value is the file's text.

| Item | Key |
|---|---|
| selection | `ArtCraft/themes/selection.json` |
| user theme, icon pack, app-icon set | `ArtCraft/themes/library/<id>.json`, `icons/<id>.json`, `app-icons/<id>.json` |
| damaged selection | `ArtCraft/themes/selection.broken-<n>.json`, the first free `n`; every copy is kept |

- **No lock.** The web has no synchronous lock across tabs. Each store operation runs inside one JS task, so nothing
  else in the page comes between its read and its write, and each write checks the item once more just before it,
  as on file systems without locks. A file's stamp is its length and a hash of its text. Browsers show a tab another
  tab's writes a moment later, so two tabs writing at the same moment can both read the same revision and the later
  write wins.
- **Room.** Browsers give a site about 5 million characters, shared by everything it stores. The suite's items, broken
  copies included, may take `BROWSER_BUDGET` (3 MB), so app settings and drafts keep room. An import or save past it,
  or past the browser's own quota, fails with `io::ErrorKind::QuotaExceeded` ("not enough browser storage: ...") and
  changes nothing. Selection writes are not held to the budget, so a full library never stops a pick. App-icon sets
  with PNG masters rarely fit.
- **Other tabs.** `SuiteWatch::open` adds a listener for the page's `storage` event, which the browser fires in every
  other tab of the site when an item changes. An event for a suite item runs one poll and calls `wake`, as the
  desktop worker's timer does. Two watches in one page get no events from each other: open one per page.
- **Deletes** hold the deleted file in memory until the selection is written, so a delete never needs room for a
  second copy.

## Editing themes in ThemeCraft

ThemeCraft is the gallery's Theme workspace, built on `craft-theme-editor` (see its README). The theme file is the
document: each open file has one editing session with a draft, one undo history and a saved state. For the
user's view of the editor see [ThemeCraft help](themecraft-help.md).

### Documents

A session's source is a built-in theme (read-only), a library theme, or a File: a theme file outside the library,
keyed by its path. Open picks a file; one inside the library folder opens as the library theme of that name, any other
as a File session. A File may carry a library theme's id and stays a document of its own. The Library panel lists
the built-ins, the library and the open Files, and each open document has a tab; the settings keep the shown File as `theme_file`, and a file that
is missing at the next start gives a note and the default theme.

Each open document has a tab over the Preview, in the order the user gives them by dragging; the settings keep the
list as `open`. Opening or creating a document adds its tab, a click shows it, and its × closes it as Close does. A
closed shown document is replaced by the tab after it, else the one before, else the default theme.

| Command (File menu) | Shortcut | Does |
|---|---|---|
| New Theme… | Cmd+N | Opens the New Document dialog (Built-in and Library categories); the new theme is a library theme from the chosen theme, under a name the user gives |
| Open… | Cmd+O | Opens a theme file (`.crafttheme`, or `.json` from earlier exports) as above. A theme file dropped on the window, a file argument at launch, and a Finder open, Open With or Dock drop on macOS open the same way |
| Open Recent | | The last 10 documents; Clear Menu empties the list |
| Close | Cmd+W | Closes the session and its tab; with changes it asks Save, Don't Save or Cancel |
| Save | Cmd+S | Writes the draft with `version` one above the saved one |
| Save As… | Cmd+Shift+S | Writes the draft as a new theme, in the library or a file; the new theme is shown and the old session returns to its saved state |
| Save a Copy… | Cmd+Alt+S | Writes the saved theme as a new theme; the open session keeps its draft |
| Revert to Saved | | Sets the draft to the saved theme, as one undo step |
| Add to Library | | Imports a File session's draft into the library; the File session stays |
| Export › Theme File… | Cmd+E | Writes the theme as a `.crafttheme` file to share (the JSON of the theme file format). Import and Add to Library take `.crafttheme` and `.json`; an exported built-in joins the library as a copy under a new id |
| Export › Icon Set…, App-Icon Set… | | Writes the theme's icon pack or app-icon set as a file |
| Theme Info… | Cmd+I | The theme's name, variants and contrast intent (read-only for a built-in) |

Cmd is Ctrl on Windows and Linux. New Theme, Save As and Save a Copy ask for a name. The id is a slug of the name
(lowercase letters and digits, other runs one `-`, at most 64 bytes), never `craft.`; a taken id gets `-2`, `-3`... A
copy records the theme it came from as `based_on` (id and version). `ThemeDocuments::is_enabled` says which commands
apply; Save is enabled for an editable, changed document.

Save of a library theme goes through the store (`save_theme` against the stamp the session loaded). Save of a File
session checks the file's metadata against the session's stamp and then writes it. A changed stamp opens a question:
Reload takes the file on disk and drops the draft and history, Overwrite writes the draft anyway, Save As… saves it
elsewhere, Cancel leaves everything. The buttons follow the platform's footer order. A successful Save sets
`session.saved` and discards the draft record.

### Drafts

Each changed editable session is written as a draft record on a one-second autosave timer, and restored without asking
at the next start. A record holds the theme's id, the stamp and path of the file it is based on, the base and draft as
theme file text, and the base and draft of each companion with changes. Native builds keep records as files in the
app's recovery folder; the web build keeps them in one browser storage item (2 MiB). Save and Reload discard the
record.

### The window

| Part | What it holds |
|---|---|
| Menu bar | File, Edit, View, Theme, Window, Help. Native on macOS, in the title bar elsewhere; both read one model and one set of command states |
| Panels | Basics, Roles, Inspector, Issues, Changes, Icons, App icons, Library, and the Preview in the centre. Window › each panel shows it; Window › Reset Panels restores the layout |
| Context bar | Over the preview: Scene, Mode (Light, Dark, Side by Side), Contrast, Density, Scope, and the toggles Pick Tool, Before and After, Show Uses, Highlight Changes, Preview Current Theme in ThemeCraft; while Show Uses outlines something, a legend with the colour, its code, the place count and a × to clear |
| Status bar | The theme's base, the changes since saved, the contrast issues, the scope and the mode; each item opens its panel |

A panel is a `ThemePanel` (`panels.rs`); the gallery's `PanelId` names its tab. App sizes is a further panel of the
Developer workspace.

| Panel | `ThemePanel` | Shows |
|---|---|---|
| Basics | `Basics` | The six seeds with their scales, the shape fields and the read-only sizes |
| Roles | `Roles` | Every colour role as a tree of families: a swatch for each mode, the short code of its source, and the link or broken-link icon |
| Inspector | `Inspector` | The selection's view, with back and forward through the selection history |
| Issues | `Problems` | The contrast pairs the theme falls short on, Show (an eye button) and Fix Contrast… |
| Changes | `Changes` | Every difference between two versions of the theme and its companions, each with a Revert |
| Icons | `Icons` | The icon pack's coverage, stroke width and a searchable grid of icons |
| App icons | `AppIcons` | Each app's icon: source drawing and the small sizes |
| Library | `Library` | The suite library's themes, icon packs and app-icon sets |

### Notation

Panels show short codes, not sentences: `neutral-6` (a seed's scale step), `accent.solid` or `surface.panel` (a role),
`#3A3A3A` (an overridden colour), `artcraft` after the base icon (the base theme). A link icon on a role means it follows its source; a
broken-link icon means it is an override. Tooltips carry the rest. `code.rs` formats every source code, so each panel
writes one the same way. Edit › Copy Code copies the selected value's code.

### Selection and the Inspector

One `Selection` is shared by every panel. Clicking a row, a swatch, a part of the preview (with the pick tool) or an
Issues row sets it; the Inspector shows the view of its kind.

| Selection | Inspector view (`inspector/`) | Shows |
|---|---|---|
| `Role` | `role.rs` | Its value and source in each mode, the chain it follows, the contrast pairs it is in, Used by |
| `Seed` | `seed.rs` | Its colour in each mode, the scale it makes, the roles it drives, which of them an edit moved, Used by |
| `Part` | `part.rs` | The elements under a pick, their states, one colour row per slot with the role it takes. Read-only: change a part's look through its roles |
| `Shape` | `shape.rs` | The field's control with the value in force, the changed mark and ↺, the density presets it falls back to and the value of the theme it is based on |
| `Icon`, `AppIcon` | `icon.rs`, `app_icon.rs` | The samples, Replace… (also a drop target) and ↺ |
| `Size` | `inspector.rs` | The size's value, where it is set and its range |
| `Issue`, `None` | | An issue shows the role view of its foreground role; `None` shows nothing |

### Pick tool, Used by and highlighting

The pick tool (Theme › Pick Tool, `I`) selects the part of the preview under the pointer. The preview's regions record
which role each style slot takes (`StyleTrace`, with sentinel tokens that do not depend on the theme's values), so
`RoleUses` (`uses.rs`) knows the places of every role without a value edit changing them. Each record also notes the
state its component is drawn in (`Drawn`: disabled, its flags, pressed while open; not the pointer's hover or press),
and only the slots a component paints in that state (`StyleTrace::shown`) make it a place. A plain style colour painted
only in some state says so with `#[style(shown = "selected")]`; the focus ring counts only while focus is visible. The
Used by section of a role lists its places by component, slot and state, and the states nothing is drawn in now.
Show Uses (`Cmd+Shift+H`) outlines those places, or one Used by row's, and the context bar's legend names them. An
Issues row's Show outlines the places of its pair.

### Scope

An edit writes to the scope (`Scope`: an app or all apps, and standard or high contrast). All Apps writes the theme's
values, which every app shows; one app writes that app's section. Theme › Scope picks it, Theme › Remove App Values
deletes the section's values. Scope lists every suite app (`craft_theme::suite_apps`, the one list the Scope menu, Use in and the App icons panel read), whether or not the theme has a section for it; the first edit under an app adds its section. Theme › Use in ▸ All Apps, or one app, makes the shown theme the choice of all apps or of that app, for every mode the theme has: All Apps writes the suite's light and dark slots and clears the same slots from each app's own choice; an app writes only that app's entry in `selection.json`. Built-in themes work the same, so a user can go back to one. The Library rows offer the same menu from their More button. Use in turns Show in apps on for a library theme. Agents: `themeWorkspace.use {theme, app?, mode?}`, which also writes one mode.

**Show in apps.** Each library theme has a Show in apps / Hide in apps state (`shown` in `selection.json`), set with the eye icon on its Library row. Only shown themes, and the themes in use, appear in the apps' Appearance menus and pages; built-ins are always shown. A copy starts hidden. Hiding or deleting a theme that the suite or an app uses is refused with the store's reason, shown under the row. A row also lists who uses the theme (All, an app's name, or a count).

The mode link (`ModeLink`, the sun and moon icons joined) makes an edit write every mode or only the mode shown. Theme › Variants sets Light
and Dark, Light Only or Dark Only.

### Issues and Fix Contrast

The Issues panel lists the contrast pairs the draft fails for the shown appearance, current as soon as the draft is.
Fix Contrast… (`fix_contrast.rs`) lists, for each failing pair, the nearest passing colour for the foreground in each
mode it fails in, with a check box each; applying the checked rows is one undo step. Copy Report copies the list.

### Changes and comparing

Changes lists the differences since saved or since base (`Since::Saved`, `Since::Base`; the base is the theme named by
`based_on`), with a Revert for each row and Revert All. Since base leaves out the theme's own name, author and description, and Revert All there, like Theme › Revert All to Base, is one undo step. Highlight Changes (`Cmd+Alt+H`, enabled when the draft has changes) outlines the places in the
preview that the changes touch. In the preview, View › Before and After (`\`) and Compare with Base (`Shift+\`) show
the earlier version while the key is held, and Compare with Theme… shows another theme beside the document.

### Menu commands

| Menu | Command | Shortcut |
|---|---|---|
| Edit | Find… (focuses the Roles search) | Cmd+F |
| View | Scene › Components, States, A-G | Cmd+1 … Cmd+9 |
| View | Back, Forward (the Inspector's selection history) | Cmd+Alt+[ , Cmd+Alt+] |
| Theme | Check Contrast (shows Issues), Fix Contrast…, Revert All to Base | Cmd+Shift+K, none, none |
| Window | Basics, Roles, Inspector, Preview, Issues | Cmd+Alt+Shift+1 … 5 (Cmd+Alt+1 … 3 are Mode) |

File › Library… is not a command: the Library panel is a Window item.

### Scenes

View › Scene picks what the preview shows: Components and States (the sampler controls once, and in every state), the
shell scenes Canvas with Docked Panels, Full-Frame Panels with Timeline, Ribbon Document, Module and Browse, Node Graph,
Reader and Launcher and Start Page, and the Icons and App Icons scenes. Components and States are in
`chrome/sampler.rs`; the others are in `chrome/scenes.rs` and the viewer's preview state.

### Library panel

The Library panel lists the library's themes, icon packs and app-icon sets. A theme row opens (becomes the shown
document), uses the theme in apps (sets the suite's light and dark slots by the theme's variants), or deletes it after
a confirmation. Packs and sets can be deleted. A refusal (`InUse`, `NotFound`) shows under the row. Themes in the suite's slots are marked. Each theme row shows a
`ThemeThumbnail` (craft-ui-patterns, `preferences::appearance`), the same thumbnail the apps' Appearance group lists.

### Where the code lives

| Type | File | Role |
|---|---|---|
| `ThemeWorkspace`, `ThemeSubject` | `subject.rs` | What a host keeps: sessions, selection, scope, app layer; the theme under inspection |
| `ThemeSession`, `SessionKey` | `session.rs` | One document with its draft and history |
| `ThemeCommands`, `ThemeDocuments` | `document.rs` | File-menu commands and the state machine behind them |
| `WorkspaceCommands` | `commands.rs` | Edit, Theme-menu and Changes commands |
| `Selection`, `Scope` | `selection.rs`, `scope.rs` | The shared selection; where edits write |
| `RolesPanel`, `Inspector`, `Basics`, `Problems`, `Changes` | `roles.rs`, `inspector.rs`, `basics.rs`, `problems.rs`, `changes.rs` | The panels' views |
| `RoleUses` | `uses.rs` | Places of each role in the preview |
| `ThemeStatus` | `status.rs` | The status bar's summary |

### Agents

Agents make themes through `themecraft-cli` (`run` for scripts, `mcp` for agent tools). Every command is saved to the library at once as the theme's next version, so ThemeCraft and the other apps show it. Setup, commands, ops and error codes: [themecraft-mcp.md](themecraft-mcp.md).

### Companions of a theme

The icon pack and the app-icon set a theme names are its companions. They are edited inside the theme document: the
session holds a draft of each beside the theme draft, with one undo history over all of them (`icon_pack::PackEdit`
and `app_icons::AppIconsEdit`; `icon_pack::diff` and `app_icons::diff` for the Changes rows).

- A theme that names no pack gets a new empty pack `<theme-slug>-icons`. Its `base` is the built-in set
  the theme named, so the theme looks the same until icons are replaced. A theme that names no set gets an empty
  `<theme-slug>-app-icons`, so every app shows its shipped icon until one is replaced.
- The host asks the suite for the companions the shown draft names (`SuiteClient::set_shown`); they appear in
  `active_packs` and `active_app_icons`, and the preview draws the draft's.
- Save of a library theme writes the companions with changes first, the pack and then the set (`save_icon_pack` or
  `save_app_icons` against the stamp, or `Op::ImportPack` or `Op::ImportAppIcons` for a new one, whose free id the
  theme then names), then the theme. A companion whose file changed asks Overwrite or Cancel, and nothing after it is
  written; a companion already written stays saved.
- Several library themes can name one pack or set; an edit reaches all of them. The Icons panel shows how many others
  name the pack.
- A theme file outside the library never writes the library. Save puts the companion edits in the file's `embedded`
  copies ([Theme files with embedded sets](#theme-files-with-embedded-sets)).
- A draft record keeps each companion's draft and saved version.

The Icons panel (`ThemePanel::Icons`) shows the pack's coverage (replaced catalog and registered app icons), its stroke
width, and a searchable grid of every icon drawn under the draft. Replace… or a drop of an SVG file on the picked icon
replaces it. `IconsHost` reads the file and refuses one over `MAX_DRAWING_BYTES`, one that is not UTF-8, or one
`check_icon_svg` cannot parse; the reason shows at the icon. The Icons preview (`ThemePanels::icon_sheet`) lists every
catalog and app icon at 16, 20 and 24 points in each ink, the directional ones again right to left, each marked
replaced or fallback under a library pack. The App icons panel (`ThemePanel::AppIcons`) and its preview do the same for
each app's icon, master and 16, 24 and 32 point drawings.
