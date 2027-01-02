# craft-theme

The Craft design system's theme model. A theme is a few seeds and optional pins; `resolve` turns
it, with an appearance (mode, contrast, size, text size), into tokens that apps map onto their
own styles.

Pure data and functions: no egui, no I/O, no threads, and it builds for wasm. Theme files on
disk, the suite folder and change watching belong to `craft-theme-store`; `craft_ui::style`
converts tokens for egui. [docs/suite-themes.md](../../docs/suite-themes.md) is the reference for
theme authors and app developers.

```rust
use craft_theme::{Appearance, Contrast, Mode, Size, TextSize, builtins, resolve};

let theme = builtins().iter().find(|t| t.id.as_str() == "craft.graphite").unwrap();
let appearance = Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
let resolved = resolve(theme, appearance, None);
// resolved.tokens: colours, shape, size, space and type tokens; resolved.warnings: contrast misses.
```

## Opt-in palettes

`palettes::definition` supplies cached Flat and Quiet definitions at four brightness tones.
The definitions retain their original VectorCraft theme ids and palette values. They are not
added to `builtins()` and do not change the suite default. The host registers its chosen
definition and keeps its preference parsing and brightness mapping.

The definitions are deliberately soft (`ContrastIntent::Low`, so a picker can label them): their
pinned control edge and accent text miss the Standard minimums on some tones, and a Standard
resolve reports those pairs in `Resolved::warnings`. The `vectorcraft.` prefix stays because
VectorCraft saved those ids in its users' preferences.

`palettes::apply_corners` applies the selected corner scale to a host's cached `AppSizes`
without replacing its other size, spacing or type overrides. Call it while constructing the
size sets, not on every frame. Quiet changes palette and shape tokens; this API does not draw
panel separators, remove panel cards or integrate segmented dock tabs.

## Tokens

Two layers, the second derived from the first:

1. **Primitives**: sRGB and OKLCH colour, WCAG contrast, 12-step colour ramps, fixed scales
   (space, radius, stroke, opacity, duration, easing, elevation).
2. **Semantic tokens**: surface, text, line, state, accent, status, overlay, data and caption
   colours; shape, size, space, motion and type tokens. Seeds (neutral, accent, four status
   colours) generate ramps, and ramps fill the tokens.

A theme sets **seeds** and may **pin** any colour token (`"surface.panel": "#F0F0F0"`) per mode. Pins win over derivation. Apps can pin per app (`apps.<id>`).

## Contrast

Text, state indicators, canvas overlays and data graphics have rules: text on surfaces, state fills
and solid fills (4.5, high contrast 7); focus rings, accent marks and a list's drop marker on its
halo (3, high contrast 4.5); overlay strokes on their halo and the marquee on its dashes (3, high
contrast 4.5); and the channel colours a curve editor draws (`data.red`, `data.green`, `data.blue`,
`data.cyan`, `data.magenta`, `data.yellow`) on `surface.sunken` (3, high contrast 4.5). Panel edges (`line.border`),
dividers (`line.divider`), and the edges of fields and selects (`line.control_edge`) have a rule in High contrast only
(3), except for `line.control_edge` with distinct controls (below). Hover, pressed, knob faces and row selection fills have none, and
neither have guide and smart-guide colours, which are the user's choice, nor `overlay.line`, the
bare accent line of boxes, paths and meshes on the canvas. In standard contrast an unpinned colour is moved to the minimum and
a failing pin is kept and reported, with every component pair it makes fail; in high contrast every colour is fixed, pins included.

An app section selects `ControlDerivation::Distinct` with `"controls": "distinct"` under
`apps.<id>` (`AppOverrides::controls`). Pro Medium Gray's DeckCraft section selects this option. It derives
`surface.control` from the panel, keeping the resting, hover and pressed fills distinct, and
includes `line.control_edge` on the panel, raised and sunken surfaces in the contrast pass
(3:1 standard, 4.5:1 high). It also requires the handle boundary to reach 3:1 in standard
contrast so the app section meets the overlay minimum checked by `assert_meets_spec`.
Its pins are starting values: the existing contrast pass corrects failing foregrounds and solid
fills at the selected appearance's minima, including 4.5:1 text (7:1 high).
No arbitrary control-fill or edge colour pins are needed. The selector survives a theme-file
read and write.

An absent `controls` field selects `ControlDerivation::Preserve`: `surface.control` keeps its
hover alias and standard contrast preserves pins. Preserved pins can miss standard minima;
Pro Medium Gray's faint-text/pressed pair is one example. These failures remain reported warnings.
The app-section guard exempts a pair only when its foreground is pinned and the resolver reports
that same failing foreground/background pair under `Preserve` in standard contrast. The handle
boundary retains the default rule's standard minimum unless `Distinct` is selected.
High contrast and `Distinct` have no preserved-pin exceptions.

## Files, built-ins, selection

| Module | What it is |
|---|---|
| `format` | the `craft-design-theme` v1 file: `parse`, `write`, `to_file`; every error with its path |
| `builtins()` | twenty `craft.*` themes, embedded from `themes/*.json` |
| `selection` | `Selection`, `SuiteChoice` (the suite's choice or an app's own; `with_app` lays an app's over the suite's), `AppDefaults` (with the app's `AppSizes`), `resolve_selection`: what the user picked, filled in and resolved against what the OS reports |
| `ThemeId`, `AppId`, `APP_DEFAULT`, `SUITE_DEFAULT` | ids `[a-z0-9][a-z0-9._-]{1,63}`; `craft.` is reserved for built-ins |

`themecraft-cli check <file>... [--json]` parses and validates theme files and prints
contrast warnings for every appearance. It exits 1 if any file has an error.

The selection types and the enums they hold implement `Serialize`/`Deserialize`:
colours as `"#rrggbb[aa]"`, ids as strings, enums in snake_case.
