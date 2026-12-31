# craft-odp

OpenDocument presentations (`.odp`, templates `.otp` and flat `.fodp`; ODF 1.3 Part 3), read into
and written from the presentation model of `craft-pptx`, on `craft-odf` for the package.
Clean-room. No `unsafe`.

```
use craft_odp::{Kind, Options, export, import};
use craft_pptx::{Defaults, Plain, Presentation};

let mut deck = Presentation::default();
let (master, last_id) = Plain.master(deck.slide_size, 0);
deck.masters.push(master.into());
deck.next_id = last_id + 1;

let mut options = Options::default();
options.kind = Kind::Flat;
let file = export(&deck, &options)?;
let read = import(&file.bytes, &Plain)?;
assert!(read.cut.is_empty() && file.lost.is_empty());
# Ok::<(), craft_odp::Error>(())
```

- `import(bytes, defaults)` gives an `Import`: the presentation, what a limit cut (`cut`) and the
  slide transitions the model has no name for (`transitions`). `defaults` is `craft-pptx`'s trait:
  the master, theme and text style for what a file leaves out.
- `export(presentation, options)` gives an `Export`: the file and what it could not keep (`lost`).
  Both lists hold short English phrases an app can show or translate.
- An encrypted package is `Error::Encrypted`; decrypt it with `craft_odf::crypt::decrypt` first.

`Options` takes from the caller what this crate can't compute: `cell_look` gives a table cell the
look of its table style, and `picture` draws what ODF has no form for. Hand `Import::transitions`
back in `Options::transitions` to write those transitions as they were, without the ones the user
has changed since.

## What is kept

Kept in both directions: slides with their names, hidden state, backgrounds and notes; master
pages with their shapes; text with runs, lists, links and paragraph formatting; preset and path
shapes, lines, groups, turns and flips; pictures (a crop is written, not read), sound and video;
tables with merges, fills and borders; charts ODF has a form for; transitions, animations, click
actions and custom shows; slide number, footer and date.

Approximated when read:

- text takes its own paragraph and text styles, but not the font, size and colour of its frame's
  or master page's style: titles and outlines get LibreOffice's default sizes instead;
- a transition the model has no name for shows as the nearest one (its own form is in
  `Import::transitions`), and an animation with an unknown preset as what its parts look like;
- a shape outline built on formulas is a rectangle, unless its type names a known preset;
- hatches are their background colour;
- each master page is a master with one layout.

Approximated when written: gradients keep their first and last colours, patterns become hatches
or a flat mix, connectors become lines, ink becomes polylines, and each pair of master and layout
that slides use becomes one master page.

Dropped when read, without a note in `Import::cut` (which names only what a limit cut): comments,
3-D scenes, forms, scripts, and embedded documents other than charts, of which the picture stays.

Dropped when written and named in `Export::lost`: shadows, glows and other effects, mouse-over
actions on text, transitions and animations ODF lacks, and chart types ODF lacks, 3-D models and
embedded objects, which become pictures: the caller's, else the preview stored with a model or
object (a shape with neither is left out). Also named: stacking in a chart of several kinds whose
columns or areas are not all stacked alike, space added around a cropped picture, sounds and
rewinding of animations, and, in a flat document, pictures used as fills, sounds and videos.
Dropped without being named: comments, layouts no slide uses, text columns, vertical and warped text, and picture
recolouring.

A chart in a flat file saved by LibreOffice comes in as its picture, if it has one: LibreOffice
writes a paragraph before the chart, which `craft_odf::flat` doesn't look past.

## Actions that start a program

A click action that starts a program is read into the model and written back like any other; this
crate starts nothing. An app that converts files from people it does not trust decides whether to
keep such actions, and removes them from the presentation if not.

## Hostile input

The package is read within `craft-odf`'s limits (20,000 entries, 1 GiB in all) and the XML within
`craft-drawingml`'s. Bounded over the whole file: 5,000 slides, 20,000 shapes, 200 masters,
200,000 table cells, 32 MiB added by repeats and by a master's footers on its slides, 32 MiB of
font names and links, and chart data; and in one place: 64 nested groups, 2,000 effects on a slide,
200,000 cells in a chart's table.
Repeats are held to what is left of these before anything is expanded. Style names and values past
1,024 bytes are left out.

## Fixtures

`tests/fixtures/make.sh` remakes the two decks LibreOffice wrote from `source.fodp`.
