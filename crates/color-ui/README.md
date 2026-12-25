# craft-color-ui

Colour for Craft apps. With the `ui` feature, `craft_color_ui::ui` has the colour picker (`ColorPicker`, `ColorPopover`, `ColorArea`, `ColorStrip`, `ColorWheel`, `ColorDisc`, `ColorRamp`), the wells (`SwatchPair`, `Well`), `SwatchPalette` tables and the `HexField`. It also has the colour features built on them: the Color Picker dialog (`ColorPickerDialog`), dialog droppers (`DropperButton`, `DropperState`), the Eyedropper's options and ring, Color Sampler points, the screen colour picker (`ScreenColorPicker`), `ColorChoice`, `PaintChip` and `PaintList` (with their `PaintKindLabels` and `PaintListLabels`), the Color and Swatches panels (`ColorPanel`, `SwatchesPanel`), the Info panel (`InfoPanel`), the HUD Color Picker over a canvas (`ColorHud`), the profile mismatch prompt, the harmony wheel and Color Guide panel, the `LutPicker`, and `ui::gradient` (`GradientEditor`, `GradientStops`, the stop rules, `GradientRamp`).

Stories: `patterns/color/{picker-dialog, panel, swatches, eyedropper-bar, samplers, paint-chip, choice, harmony, lut-picker, profile-mismatch}` show each of those features in its states. The two dialogs run on a `DialogHost` (a "Show dialog" button in an Overview tile). The screen eyedropper is off in the stories, so none starts a screen capture.

Without `ui`: `CmykModel` (CMYK through a craft-cms profile), swatch files (`palette`: `.aco`, `.act`, `.ase`, `.gpl`, `.css`), the display transform and its caches (`display`), and colour harmonies (`harmony`).

The colour model and conversions are in `craft-theme`; profiles and transforms in `craft-cms`.

`ColorPanel::edited` can supply a colour's native components. Editing one channel preserves the other components,
even when the host renders the colour through a different working-space transform. Current host components take
precedence over the panel's remembered values. Canceling a channel or ramp gesture restores the host's complete opening
color, including its display color, alpha and native components. The `before` of an edit from the channels, the ramp,
a hex field, the readout, the out-of-gamut chip, the Black and White wells or a Recent Colors chip is that complete
color, so Undo returns to it.

CMYK and Grayscale channels show whole percents by default. An app that sets `InkDecimals::Hundredths` at its root
(`RootEnv::values`) shows and takes up to two decimals in the Color panel, the Color Picker dialog and the picker. A
channel row the app builds itself reads the same choice through `ChannelRule::in_scope`.
