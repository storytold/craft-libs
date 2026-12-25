# craft-plotter

The command languages of vinyl cutters and pen plotters. A job (polylines in millimetres, tool
settings, registration marks) goes in; the exact command bytes of one language come out. The
device queries and the parsers of their replies are here too. The crate does no I/O and builds
for wasm: opening a port, writing to it and waiting for the device stay with the caller.

| Language | Module | What it writes |
|---|---|---|
| HP-GL (the `IN SP PU PD` subset, also valid HP-GL/2) | `hpgl` | `IN;` `SP<n>;` then `PUx,y;` / `PDx,y,…;` per path, `PU;` `SP0;`. 40 units per mm, origin bottom-left, y flipped about the design's bottom edge. One command per line. `VS`, `FS` and `AS` after `SP` when an operation sets them; with an `hpgl::Setup`, the blade offset (`FC`), media feeds (`PG`) and band tiling. |
| DMPL | `dmpl` | `;:` `EC1` `A`, then `Ux,y` / `Dx,y,…` per path, `U0,0`, `@`. Absolute coordinates in 0.001 in units, origin bottom-left. One command per line. Experimental. |
| GP-GL, plain | `gpgl` | `!<speed>` when set, `M<down>,<right>` / `D<down>,<right>` at 0.1 mm steps, park `M<below>,0`. Each command ends with ETX. |
| GP-GL, Silhouette dialect | `gpgl::silhouette` | Setup preamble per generation (legacy, Cameo 3, Cameo 4 line), registration marks, `M`/`D` at 0.05 mm units, park `M<below>,0` `SO0`. Each command ends with ETX. Status, firmware-version and tool-setup queries and their reply parsers. |
| Summa OPOS print-and-cut | `summa_opos` | The marker parameters, `LOAD_MARKERS`, then DM/PL under `ECN` (0.025 mm), origin at the lower right mark, X up the page. For one sheet, following sheets or copies on a roll. Experimental. |

G-code is not here: it is [`craft-gcode`](../gcode/src/lib.rs).

## Use

```rust
use craft_plotter::{hpgl, Job, Operation};

let job = Job {
    operations: vec![Operation { holder: 1, paths: vec![vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]], ..Operation::default() }],
    ..Job::default()
};
let program = hpgl::encode(&job)?;
let bytes = program.to_stream();      // what to write to the device
let lines = program.transcript();     // one command per line, for a dry run
```

Paths are `(x right, y down)` in millimetres from the media's top-left corner. `ToolSettings` has
force, speed and acceleration in the device's own steps, passes, line-segment overcut at sharp
corners, and the blade settings. The Silhouette encoder also takes a `Setup`: the generation, the
cutting region, the mat and the media preset.

`hpgl::encode` writes `VS<speed>;`, `FS<force>;` and `AS<acceleration>;` after each operation's
`SP` for the values the operation sets, and does not send unset values. A value stays in force on
the machine until it is set again, so an operation that leaves a value unset cuts with the panel's
value or the one an earlier operation sent. `hpgl::encode_with` also takes an
`hpgl::Setup`, whose default adds nothing:

- `blade_offset`: each blade operation's `blade_offset_mm` as `FC<offset>,0;`, in 0.025 mm units.
  Pens get none.
- `feed_before_mm` and `feed_after_mm`: `PG<n>;` before the first cut and after the closing `SP0;`,
  with the feed length in plotter units.
- `band_mm`: the design is cut in bands of this length, rounded to whole plotter units, along the
  feed (down) axis, from its top
  edge, with `PU;` and `PG<band length>;` between two bands. A path that crosses a band edge is split there,
  and a line that runs along an edge is cut in one band only. Each band is flipped about its own
  bottom edge, one band length below its top, so the origin moves by the feed from band to band.
  A design that fits in one band gives the program without bands. A job in more than one band is
  refused when an operation that leaves a speed, force or acceleration unset cuts in a later band
  before another operation sets it (`Error::BandSettings`).

A Silhouette program with registration marks has `registration_wait`: send the first part
(`Program::split_at_registration`), wait until the device reports the marks found
(`parse_status` gives `Status::Ready`), then send the rest.

The optional `serde` feature gives `gpgl::silhouette::Mat` `Serialize` and `Deserialize`, as its
short name (`"12x24"`).

## Summa OPOS

`summa_opos` takes the mark layout and the cut paths, both in page millimetres, and gives the
squares to print and the program for the cutter:

```rust
use craft_plotter::{Job, Operation, summa_opos};

// The lower right corner of the lower right mark, then the distances between the mark columns
// and rows, and the number of rows.
let marks = summa_opos::Marks::new((190.0, 280.0), 160.0, 180.0, 2);
let squares = marks.rects()?; // print these black
let job = Job {
    operations: vec![Operation { paths: vec![vec![(50.0, 200.0), (80.0, 200.0)]], ..Operation::default() }],
    ..Job::default()
};
let program = summa_opos::encode(&marks, &job, summa_opos::Run::Sheets)?;
```

`Run::Sheets` turns on the cutter's sheet mode: each further sheet is loaded and cut without
sending the job again, until RESET on the cutter. `Run::Roll` cuts copies printed
`Marks::roll_pitch_mm` apart. None of this has been tried on a cutter.

Refused: columns outside 30 to 1600 mm apart, rows outside 30 to 1300 mm apart and a roll offset
over 4000 mm (the ranges the commands take), more than 64 rows or fewer than 2, and marks outside
2 to 10 mm (the guide's advice on size; the size commands themselves take 1.2 to 10 mm).

## Limits

Input is not trusted. A job is refused, and nothing encoded, past 64 operations
(`MAX_OPERATIONS`), 2,000,000 points (`MAX_POINTS`) or 10 passes (`MAX_PASSES`), with an overcut
outside 0 to 2 mm (`MAX_OVERCUT_MM`), with an acceleration outside 1 to 10 (`MAX_ACCELERATION`), or when a
coordinate, offset or setting is not finite. The HP-GL encoder also refuses a blade offset outside
0 to 2 mm when it sends one (`hpgl::MAX_BLADE_OFFSET_MM`), a feed or band length outside 0 to
10,000 mm (`hpgl::MAX_FEED_MM`), more than 256 bands (`hpgl::MAX_BANDS`), and more than 2,000,000
points made at band edges. These bounds are the crate's own. A device reply is read
only up to 256 bytes (`gpgl::silhouette::MAX_REPLY_LEN`) and reports at most 8 tool holders
(`MAX_TOOL_HOLDERS`). Coordinates past the integer range saturate. Nothing panics.

What a particular machine accepts (cutting area, force and speed range, which tools and mats) is
not checked here. That is a table of products, and it belongs to the caller.

## Where the protocol facts come from

None of these languages has a vendor specification that covers what current machines accept, so
the facts are from public documentation and from community descriptions of the command sets.
They were not verified on hardware by this crate's authors.

- Silhouette dialect (units, framing, the escape queries and their replies, the preamble of each
  generation, mat and tool codes, registration-mark commands): the command documentation and
  device notes published by the community driver projects
  [`fablabnbg/inkscape-silhouette`](https://github.com/fablabnbg/inkscape-silhouette) (GPL-2.0),
  [`virtualabs/inkscape-cutcutgo`](https://github.com/virtualabs/inkscape-cutcutgo) (GPL-3.0),
  `pklaus/Silhouette-Cutting-Plotters`, and the `robocut` lineage they credit.
- GP-GL: Graphtec's GP-GL command list (CraftRobo Pro S / CE5000):
  <https://web.archive.org/web/20160801023226/http://ohthehugemanatee.net/uploads/2011/07/GP-GL.pdf>.
  The plain encoder assumes the panel's GP-GL step size is 0.1 mm and the Silhouette axis order
  (feed first).
- HP-GL: the long-published `IN`, `SP`, `PU`, `PD` instructions of the HP-GL and HP-GL/2
  references. `VS` (velocity select, the pen-down speed): the HP 7475A Interfacing and Programming
  Manual,
  <https://archive.org/stream/HP7475AInterfacingandProgrammingManual/HP7475AInterfacingandProgrammingManual_djvu.txt>.
  `FS` (force select), `AS` (acceleration select) and `PG` (page feed) are instruction names of
  the HP-GL instruction set; how a cutter scales their values, `PG` with a feed length, and `FC`
  in the GP-GL `FC p,q` form of the GP-GL list above were not checked against a published cutter
  manual. They are experimental: test on scrap.
- DMPL: [Summa Cutters Programmer's Guide](https://support.summa.eu/helpdesk/attachments/43536422444),
  section 2.1, documents language selection, coordinate resolution, absolute addressing, vector
  commands, and deselect. Hardware coverage is experimental: test on scrap.
- Summa OPOS: the same guide, sections 3 and 4 (marker parameters, `LOAD_MARKERS`, `RECUT`, mark
  layout, sheet and roll samples). Where it differs from itself, `summa_opos` sends: `ESC ; @ :`
  to start the command interpreter, as in the samples (the text of section 3 lists the bytes in
  another order); `SET name value.` as in the automation samples, with `SET SPECIAL_LOAD=OPOS.`;
  at most 64 rows (section 3.1.5 also says 128); `RECUT n.` with the period; `@` to end a sheet and
  `e @` to end a roll job. It sends `SET OPOS_SHEET_MODE OFF.` for one sheet and for a roll, which
  the samples don't, and no `RECUT_OFFSET` for sheets, which one sample does. `RELOAD_MARKERS` is
  not used. Marks are at least 2 mm (section 4.4.2; section 3.1.3 takes 1.2 mm; its 5 mm ceiling is
  for the camera sensor). Coordinates are separated by spaces as in the section 4.6 samples, not
  written `x,y` as in section 2.1.8. The margin past the last row on sheets is the 80 mm of section
  4.4.3's text, not the 40 mm of its illustration. Not tried on a cutter.

Those drivers were read as specifications only: for the facts of what a device accepts, not for
code. No GPL code was ported or adapted; the Rust here was written from the facts, and the crate
is MIT OR Apache-2.0 like the rest of the repository. Vendor binaries were not disassembled,
decompiled or debugged. The line-segment overcut is this crate's own geometric rule, not a
captured vendor stream. When extending the crate, keep to this: public documentation and
observed device behaviour, never GPL driver source.

## HP-GL byte lexer

`hpgl::lex` also exposes a borrowing HP-GL/2 lexer with PCL/PJL framing,
label/comment skipping and encoded polyline values. It does not interpret drawing
commands or replace the existing cutter encoder. The caller supplies numeric
storage and controls document/geometry budgets; scanning time is proportional to
input consumed, not capped by this API. PJL language detection copies at most 256
bytes of a line. Malformed-input recovery retains the original VectorCraft behavior,
except that only `@PJL ENTER LANGUAGE` selects a language: COMMENT/ECHO/SET text
mentioning LANGUAGE no longer hides subsequent HP-GL commands. This is not a full
PJL validator; the remaining permissive language-value handling is unchanged.

This module comes from dotCooCoo's VectorCraft `crates/cad/src/hpgl/lex.rs`,
commit `74ea25cd6c4dffa4cd41f6ee9a76f7afd4225622` (MIT OR Apache-2.0),
with public visibility for reuse. Existing plotter encoders and their device limits are unchanged.

## HP-GL import

`hpgl::read::read` plays an HP-GL or HP-GL/2 file into the shapes it paints, and `hpgl::is_hpgl`
tells a plot file by its content:

```rust
let drawing = craft_plotter::hpgl::read::read(bytes)?;
for shape in &drawing.shapes {
    // shape.path (kurbo), shape.fill, shape.stroke, shape.pen, shape.ro
}
```

Shapes come in paint order, in plotter units (40 to the millimetre, y up), already turned by RO.
Each keeps the pen that drew it and the RO angle in force, so an importer can put pens on layers
and turn a plot a driver rotated for its media back upright. Units, layers and clipping are the
caller's. What the reader leaves out or approximates (labels, symbol marks, raster images, `IW`
clipping, hatched fills, which come back solid, and anything past its budgets) is listed in
`Drawing::warnings`. Later pages (after `PG`) are not left out: their shapes are drawn over the
first page's, in `Drawing::shapes`, with a warning.

The reader (`hpgl/read.rs`, `hpgl/plot.rs`) and its tests are VectorCraft's
`crates/cad/src/hpgl.rs`, `crates/cad/src/hpgl/plot.rs` and `crates/cad/src/hpgl/tests.rs` by
dotCooCoo, as of commit `cd1388444831995b6438e98a5699c6b54752e2d8` (MIT OR Apache-2.0), with
VectorCraft's document types taken out. The state types at the top of `hpgl/plot.rs` (`Stroke`,
`LinePattern`, `FillRule`, `LineCap`, `LineJoin`) are the ones already here (#2295);
Adaptive dash information is recorded on the imported `Shape`, keeping existing `LinePattern` literals compatible.
