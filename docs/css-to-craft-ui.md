# From CSS to craft-ui

You know how a layout is built with flexbox or grid. This page says what the same layout is called in craft-ui. It is for people and for coding agents that turn a web page, a mock-up or a design file into a Craft interface.

Translate the structure, not the pixels: find the rows, columns and gaps in the design, then name them with the components and tokens below. Do not compute rects, and do not copy a design's pixel values into the code. The sizes come from the theme, so every theme, density and text size applies.

## Containers

| CSS | craft-ui |
| --- | --- |
| `display: flex; flex-direction: row` | `Row::new()` |
| `display: flex; flex-direction: column` | `Stack::new()` |
| `display: grid; grid-template-columns: auto 1fr 2fr` | `Grid::new(&COLUMNS)` with `const COLUMNS: [ColumnWidth; 3] = [ColumnWidth::Content, ColumnWidth::fill(1.0), ColumnWidth::fill(2.0)];` |
| `minmax(120px, 1fr)` | `ColumnWidth::fill_at_least(1.0, 120.0)` |
| `flex-wrap: wrap` | `Row::new().wrap(true)` |
| a grid that becomes one column when it is narrow | `Grid`'s default, `GridFit::Stack`; no media query |
| `overflow: auto` | `.scroll(..)` |

The containers are in `craft_ui::layout_components`, `Gap`, `Pad` and `Sizing` in `craft_ui::contract`, `RowAlign` and `CellAlign` in `craft_ui::layout`, `ColumnWidth` in `craft_behavior`.

## Size

| CSS | craft-ui |
| --- | --- |
| `width: fit-content` | the default, `Sizing::Content` |
| `width: 100%` | `.fill_width()` |
| `width: 100%; height: 100%` | `.fill()` |
| `flex-grow: 1` | `.fill()` on the child, in a `Row` or `Stack` that is given its room. Children that fill share the room equally |
| `flex-grow: 1` beside `flex-grow: 2` | a `Grid` with `ColumnWidth::fill(1.0)` and `ColumnWidth::fill(2.0)` |
| `min-width` | `.least_width(LeastWidth::..)` on a `Stack`, by the role of the box (a side menu, a dialog), not by a number |

## Space

`gap` and `padding` take a name, not a number.

| CSS | craft-ui |
| --- | --- |
| `gap` between lines of a form or list | `.gap(Gap::Stack)` |
| `gap` between controls side by side | `.gap(Gap::Item)` |
| `gap` between groups or sections | `.gap(Gap::Section)` |
| `padding` of a panel or card | `.pad(Pad::Regular)` |
| `padding` of a dialog | none: `Dialog` brings its own |
| `padding: 0 x` / `padding: y 0` | `.pad(..).pad_edges(PadEdges::Inline)` / `.pad_edges(PadEdges::Block)` |
| `margin` on one child | none: a parent spaces its children. Put the children that belong together in a container of their own |

## Alignment

| CSS | craft-ui |
| --- | --- |
| `justify-content: center`, `flex-end`, `space-between` | `.align(RowAlign::Center)`, `RowAlign::End`, `RowAlign::SpaceBetween` on a `Row` that is given its width (`.fill_width()`) |
| `margin-left: auto` on the last child | `RowAlign::SpaceBetween` with two children: what stays left, and what goes right |
| `align-items: center` in a row as high as its tallest child | the default |
| `align-items: center` in a row that is given more height | `.center_line()` |
| centre in both directions | `Row::new().fill().center_line().align(RowAlign::Center)` |
| `align-items: start` in a grid | `.cells(CellAlign::Top)` |

Left and right follow the reading direction, as `start` and `end` do in CSS.

## Colour and type

| CSS | craft-ui |
| --- | --- |
| `color`, `background: var(--..)` | the component's tone, variant or surface. Not `Color32::from_rgb` |
| `font-size`, `font-weight` | the role of a `Text`. Not `FontId::proportional(13.0)` |
| `:hover`, `:focus`, `:disabled` | nothing to write: components draw their states |

## Example

```css
.settings { display: flex; flex-direction: column; gap: 16px; padding: 12px; }
.header   { display: flex; justify-content: space-between; align-items: center; }
.actions  { display: flex; gap: 8px; }
```

```rust
use craft_ui::buttons::Button;
use craft_ui::contract::{Gap, Pad, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};

fn settings(ui: &mut egui::Ui) {
    Stack::new().fill_width().gap(Gap::Section).pad(Pad::Regular).show(ui, |ui, _| {
        Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
            Text::new("Export settings").show(ui);
            Row::new().gap(Gap::Item).show(ui, |ui, _| {
                Button::new("Reset").show(ui);
                Button::new("Save").show(ui);
            });
        });
        Text::new("Choose what the file keeps.").show(ui);
    });
}
```

The same in raw egui needs a number for every gap, and no theme can change them:

```rust
ui.add_space(12.0);
ui.horizontal(|ui| {
    ui.label("Export settings");
    ui.add_space(ui.available_width() - 130.0);
    // ..
});
```

## When something does not fit

- No gap or padding has the right size: use the nearest name. If the design needs the difference in more than one place, add a token or a component here in craft-libs, not a number in the app.
- `position: absolute`, `z-index`: popovers, menus, dialogs and tooltips are components that place themselves ([Dialogs](ui-dialogs.md)). Free placement is for canvases.
- A ready-made component may exist: look in the [component index](components-index.md) before you build one from rows.

[`craft-design-lint`](../crates/design-lint/README.md) reports literal sizes, spacing, fonts and named colours in the code, and names the token to use. It does not see whether the result looks like the design: compare a screenshot with it.
