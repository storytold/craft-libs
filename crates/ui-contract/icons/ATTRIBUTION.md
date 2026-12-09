# Icon sources

Each folder holds only the files `icons.toml` lists, unchanged from the pinned source (exception: the drawings named below the table), and the set's licence as `LICENSE`. To add an icon, copy its file from the npm package of the version in the table.

| Folder | Set | Licence | Source (tag, commit) | Files taken from |
|---|---|---|---|---|
| `lucide/` | [Lucide](https://lucide.dev) | ISC | [lucide-icons/lucide](https://github.com/lucide-icons/lucide) `1.63.0`, `2ca268e74888d3506b3319fb8f94aaaaf70ceca9` | `icons/` |
| `phosphor/` | [Phosphor](https://phosphoricons.com), regular weight | MIT | [phosphor-icons/core](https://github.com/phosphor-icons/core) `v2.0.8`, `d42782b2abe747d904b971ccab48b182a1455f86` | `assets/regular/` |
| `carbon/` | [IBM Carbon](https://carbondesignsystem.com/elements/icons/library/) | Apache-2.0 | [carbon-design-system/carbon](https://github.com/carbon-design-system/carbon) `v11.119.0` (`@carbon/icons` 11.91.0), `571cd549545dd156e11f06fd046eb14efa6a61c3` | `packages/icons/src/svg/32/` |
| `tabler/` | [Tabler Icons](https://tabler.io/icons), outline | MIT | [tabler/tabler-icons](https://github.com/tabler/tabler-icons) `v3.50.0`, `6904efd245391ad396df17654738f52f6da8c40e` | `icons/outline/` |

The `camera`, `loop`, `wrench`, `speaker`, `microphone`, `film`, `audio`, `bell`, `code`, `export`, `import`, `captions`, `stopwatch`, `drive`, `network`, `music_note` and `zigzag` catalog entries use the unchanged package files named in `icons.toml`, from the pinned releases above.

Carbon's licence file is the repository's root `LICENSE` (the icons package has none of its own).

<<<<<<< HEAD
Every set folder's files come from the npm package of the version in the table (`@phosphor-icons/core` 2.0.8, `lucide-static` 1.63.0, `@carbon/icons` 11.91.0, `@tabler/icons` 3.50.0), the same releases as the tags above. Phosphor files are `regular` weight, except `star-filled.svg`, `circle-filled.svg` and `warning-filled.svg`, which are Phosphor's `fill` weight (`star-fill.svg`, `circle-fill.svg`, `warning-fill.svg`). `panel-left.svg` is Phosphor's `sidebar-simple` unchanged, and `panel-right.svg` is the same glyph mirrored. `scribble.svg` is Phosphor's `scribble-loop` unchanged (2.0.8 has no `scribble`). `checkerboard.svg` and `sphere.svg` come from `@phosphor-icons/core` 2.1.1 (same MIT licence), which added them after 2.0.8.
=======
Every set folder's files come from the npm package of the version in the table (`@phosphor-icons/core` 2.0.8, `lucide-static` 1.63.0, `@carbon/icons` 11.91.0, `@tabler/icons` 3.50.0), the same releases as the tags above. Phosphor files are `regular` weight, except `star-filled.svg`, `circle-filled.svg`, `warning-filled.svg` and `lock-filled.svg`, which are Phosphor's `fill` weight (`star-fill.svg`, `circle-fill.svg`, `warning-fill.svg`, `lock-fill.svg`). `panel-left.svg` is Phosphor's `sidebar-simple` unchanged, and `panel-right.svg` is the same glyph mirrored.
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb

The transform and layout files added for the flip, scale, skew, padding and gap glyphs are these packages' copies, byte for byte, comments and classes included: Lucide's `flip-horizontal`, `flip-vertical`, `gap-horizontal` and `gap-vertical`; Tabler's `flip-horizontal`, `flip-vertical`, `skew-x`, `skew-y`, `arrow-autofit-width`, `arrow-autofit-height`, `spacing-horizontal` and `spacing-vertical`; and Phosphor's `arrows-out-line-horizontal` and `arrows-out-line-vertical`.

`phosphor/` also holds drawings made for the suite, for glyphs the pinned Phosphor release lacks. They follow Phosphor's regular style (256 view box, 16-unit round-capped strokes, some converted to filled outlines), take their shapes from PhotoCraft's glyphs, and carry the suite's own licence:

- `bandage-sparkle`, `brush-replace`, `clip-below`, `clip-release`, `convert-point`, `direct-select`, `eraser-background`, `eraser-magic`, `font-similar`
- `phosphor/bug.svg` (Bug, original SVG drawn for the Craft suite's report dialog, MIT OR Apache-2.0)
- `distribute-*`, `symmetry-*`, `painting-symmetry` (the symmetry glyphs follow PhotoCraft's axis icons)
- `lasso`, `lasso-magnetic`, `lasso-select`, `adjustment-layer`, `layer-mask`, `lollipop`, `marquee-column`, `marquee-row`, `pen-add-anchor`, `pen-curvature`, `pen-delete-anchor`, `pen-freeform`, `quick-selection` (the pen nib and the quick-selection brush follow Lucide's `pen-tool` and `paintbrush`, ISC)
- `gradient-linear`, `gradient-radial`, `gradient-angle`, `gradient-reflected`, `gradient-diamond`, `gradient-swatch` (the Gradient tool: PhotoCraft's rounded swatch with an opacity ramp), `fx` (the layer-style button)
- `adjustment-*` (the Adjustments panel's buttons and an adjustment layer's row in the Layers panel, one glyph per adjustment; first drawn by kobaltgit for PhotoCraft on Lucide's 24 px grid)
- `protractor` (the Ruler tool's pointer over an end point with Alt, which starts the protractor arm)
- `question-mark` (the colour well of a target whose colour does not apply: a hook, a stem and a point, drawn for the suite as its own plain rounded question mark rather than taken from any other product)
- `stroke-align-*`, `stroke-cap-*`, `stroke-join-*`, `route-straight`, `route-elbow`, `route-curved` (the stroke editor's and connector bar's segments; the other packs have no matching glyph and draw these)
- `sync-lock`, `mark-in`, `mark-out`, `insert-clip`, `overwrite-clip`, `lift-clip`, `extract-clip` (the timeline's lock and edit glyphs, after Premiere Pro's), `keyframe-linear`, `keyframe-bezier`, `keyframe-auto-bezier`, `keyframe-hold`, `keyframe-ease-in`, `keyframe-ease-out` (keyframe nodes after After Effects' shapes: diamond, square for Bezier, circle for Auto Bezier)
- `key-linear`, `key-linear-filled`, `key-hold`, `key-bezier`, `key-auto-bezier`, `key-continuous-bezier`, `key-ease-in`, `key-ease-out`, `keyframe-easy-ease` (the timeline's single keyframe marks and the graph editor's Easy Ease button, after FilmCraft's diamond, square and circle and After Effects' keys; solid shapes except the outline diamond and the rings), `key-previous`, `key-next` (the keyframe navigator's previous and next buttons, after FilmCraft's code-drawn filled triangles; own work)
- `font-variable`, `scaling`, `slice-select`, `square-dashed-mouse-pointer`, `text-warp`, `triangle-right`, `type-mask`, `type-mask-vertical`
- `flip-horizontal`, `flip-vertical`, `skew-horizontal`, `skew-vertical`, `padding-top`, `padding-right`, `padding-bottom`, `padding-left`, `gap-horizontal`, `gap-vertical` (the transform and layout panels' glyphs, drawn after the marks those panels make: a dashed axis between two triangles for a flip, a slanted rectangle for the skew along x and the same rectangle transposed for the skew along y, a frame with the space drawn solid on one side for a padding, and two items with a double arrow in the space between them for a gap)
- `crop-overlay-*` (the crop overlay menu's glyphs), `text-align-top`, `text-align-middle`, `text-align-bottom` (the vertical type options), `dash-align-exact`, `dash-align-corners` (the dash alignment options)
- `eye-outline` (Phosphor's `eye` without the pupil: the Outline view), `layer-template` (a dashed layer: the Template view)
<<<<<<< HEAD
- `angle` (two rays from a vertex and the arc between them: an angle setting; 2.0.8 has no `angle`)
=======
- `razor`, `selection-arrow` (the Selection tool's solid arrow), `marker`, `fx-off`, `track-select-*`, `ripple-edit`, `rolling-edit`, `rate-stretch`, `remix`, `slip`, `slide`, `go-to-*`, `previous-edit`, `next-edit`, `sequence`, `nest`, `proxy`, `freeform-view`, `track-mask-*`, `automate`, `sound-effect`, `ambience`, `play-in-to-out`, `sort-bars`, `save-to-preset`, `offline`, `fx-box` (the suite's `fx` in a rounded box), `sparkle-filled`, `mark-in-brace`, `mark-out-brace`, `insert-clip-box`, `overwrite-clip-box`, `lift-clip-box`, `extract-clip-box`, `fx-large` (`fx` filling the live area at a lighter stroke), `play-filled`, `pause-filled`, `step-back-filled`, `step-forward-filled` (the edit and transport glyphs): shapes from FilmCraft's code-drawn glyphs (own work)
- `film-audio` (the Source monitor's Drag Video and Audio): FilmCraft's code-drawn `Film` and `Audio` glyphs side by side, each fitted to half of a 3:2 box and drawn at their own lighter stroke, as FilmCraft's `crates/ui-egui/src/icons.rs` and `panels/source_drag.rs` drew them (own work, MIT OR Apache-2.0)
- `track-sync-lock`, `track-lock-open`, `track-mic`, `track-keyframes` (a video editor's track header: the sync lock's padlock with a check, the unlocked padlock with its shackle lifted open, the voice-over microphone on its stand, the keyframe lane's solid diamond): shapes from FilmCraft's code-drawn track header glyphs (own work)
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb

Where a pinned set already draws one of these meanings, that set uses its own file rather than the base set's: Lucide's `flip-horizontal`, `flip-vertical`, `gap-horizontal` and `gap-vertical`; Tabler's `flip-horizontal`, `flip-vertical`, `skew-x`, `skew-y`, `arrow-autofit-width`, `arrow-autofit-height`, `spacing-horizontal` and `spacing-vertical`; and Phosphor's own `arrows-out-line-horizontal` and `arrows-out-line-vertical` for the axis of scale. A set without one falls back to the base set's drawing, as it does for every other icon, so Lucide and Carbon draw Phosphor's two `arrows-out-line` marks for the axes of scale. The four paddings keep the base set's drawing in every set: the nearest marks the other packs have, Tabler's `box-padding` and `box-margin`, draw a uniform inset around the content, and that names no side.
