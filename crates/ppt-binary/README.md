# craft-ppt-binary

Reader for the PowerPoint 97-2003 binary file format (`.ppt`, `.pot` and `.pps`) and writer of
`.ppt` presentations, to and from the `craft-pptx` presentation model. It is DeckCraft's reader,
on `craft-cfb` for the compound file.

| Document | Used for |
|---|---|
| [MS-PPT] PowerPoint (.ppt) Binary File Format (Microsoft Open Specifications) | the Current User stream, the edit chain and persist directories, documents, masters, slides, notes, text and its styles, headers and footers |
| [MS-ODRAW] Office Drawing Binary File Formats | shapes, their property tables and geometry, the BLIP store and its pictures |
| [MS-CFB] Compound File Binary File Format | through `craft-cfb` |

```rust
// Not a compound file: an error, never a panic.
assert!(!craft_ppt_binary::sniff(b"not a .ppt"));
assert!(craft_ppt_binary::import(b"not a .ppt", &craft_pptx::Plain).is_err());
```

- `sniff(bytes)`, `import(bytes, &defaults)` and `import_checked(bytes, &defaults)`, which also
  names the slides the file lists but whose objects are gone, and `pictures` when the picture
  stream can't be read.
- Main masters become masters, with their colour scheme, fonts, text styles, background and
  decorative shapes. Title masters become layouts of their main master.
- Slides keep their shapes (preset and freeform geometry, groups, rotation and flips), fills, lines,
  shadows, pictures (PNG, JPEG, DIB, TIFF, EMF and WMF), tables (with merged cells, borders,
  diagonals and row heights), and text with the master's styles resolved into it, along with fields,
  numbering, headers and footers (kept off title slides when the document says so), notes and the
  notes master, comments, hidden slides, and their transitions (PowerPoint 97's effects, speed,
  sound, advancing on a click or after a time; a plain cut reads as no transition, which looks the
  same), and animations: the PowerPoint 2002 timeline when the slide has one with an effect in it
  (entrance, emphasis, exit, motion path and media effects with their timing, triggers, sounds and
  paragraph builds, read as a `.pptx` slide's timing is), else the PowerPoint 97 builds (each effect
  as the nearest entrance effect, in build order, on a click or after the previous one, by paragraph
  to the level the build names, word or letter, following the master's placeholder where the build
  says so, with dimming or hiding afterwards). The presentation keeps its first slide number, its
  slide show settings (looping, kiosk mode, pen colour, slide range, timings and narration) and its
  custom shows.
- `export(&presentation)` writes a `.ppt` file, and `export_report` also names what the file
  couldn't keep (once each): transitions with no PowerPoint 97 effect, transition sounds that aren't
  embedded WAV or AIFF, lengths other than the three speeds', waits before advancing past a day,
  animation sounds that aren't embedded WAV or AIFF, animations of shapes the file leaves out or of
  parts of a shape other than its text (such as a chart's), animations of paragraphs the text no
  longer has, animations triggered by shapes the file leaves out, animations past a slide's 10,000
  time nodes, turned or flipped tables (written upright), table styles, table rows and columns under
  half a point (widened to just over half a point), table cells past the cell limit, charts, audio
  and video, ink, links and click actions, freeform geometry (written as its box), preset shapes
  with no PowerPoint 97 shape type (written as rectangles, named), adjustments of presets other than
  a rounded rectangle, crops of picture fills, shapes on layouts, picture bullets, embedded objects
  and 3-D models (kept as their picture when they have a preview or poster, reported when they
  don't), shapes with no position, pictures in formats the file can't hold (GIF, WebP, SVG) or past
  the 4,095 a file can hold, page sizes outside 1 to 56 inches, first slide numbers past 9,999,
  comment replies at every level (written as comments of their own), comments past 10,000 on a
  slide, resolved states and shape anchors of comments, custom shows past 1,000 and their slides
  that aren't in the deck, strikethrough, gradient and pattern text fills (written in one colour),
  font names past 31 characters (cut), Mongolian and right-to-left stacked text directions, the
  laser pointer colour and media controls of the slide show, sections, the handout master, embedded
  fonts and document properties. The file is written as one edit: masters with their colour scheme,
  text styles, background and shapes; slides with their shapes, groups, rotation, flips and hidden
  flags, fills (solid, gradients of any number of colours, picture), lines, shadows, theme
  background styles, group fills, vertical text, paragraph direction, pictures (PNG, JPEG, TIFF,
  BMP, EMF and WMF), tables (cells, borders and diagonals as a table group), placeholders, their
  layout's background and colour map, comments, and text with its formatting and numbering written
  out; the document's header and footer settings, notes pages and the notes master (its places,
  scaled to the page, and its body's look and text style), hidden slides, transitions with their
  sounds, animations (the PowerPoint 2002 timeline with the effects' sounds, with each shape whose
  first effect is an entrance also given its nearest PowerPoint 97 build for older readers), the
  first slide number, slide show settings and custom shows. A deck of more than 4,094 slides,
  masters and notes pages together, counting the notes master when there are notes, or a file past 2
  GB, is refused (`WriteError::TooLarge`). `writable_transition(kind, option)` and
  `writable_preset(name)` tell an app beforehand whether a transition or a preset shape will be
  kept.
- Damaged files read as far as they can: a broken edit chain falls back to a scan of the edits,
  and unknown or damaged records are skipped. Sizes, counts, nesting and picture decoding are
  bounded, and a presentation's text makes at most 65,536 paragraphs and runs in all (text past
  that is left out, with a warning). This limit applies to PowerPoint 95 files too.
- Password-protected files are refused (`PptError::Encrypted`). Formats older than PowerPoint 95
  aren't read: a compound file whose current user record has neither of [MS-PPT]'s tokens and
  that has no edit record is refused as too old (`PptError::TooOld`), and a file that isn't a
  compound file is `PptError::NotPpt`. No file from an earlier PowerPoint was tried.

## PowerPoint 95

PowerPoint 95 (7.0) files use the same compound file and many of the same record numbers, but a
16-byte record header and a single record tree with no edit chain. A file whose `PowerPoint
Document` stream starts with that tree is read on its own path; anything else takes the
PowerPoint 97 path. The tree's Document must hold its DocumentAtom, which counts the slides;
`import_checked` names the slides a cut-short file is missing ("slide 3"): those the count says it
should hold, and any cut off after its header, which is left out. What
was learned of the format came from files PowerPoint 95 itself wrote,
one feature per file, and the public [MS-PPT] numbering where the records keep it.

So far a PowerPoint 95 file imports with its slide size, its masters (each the caller's default
master wearing the file's colour scheme, and its background when that isn't the scheme's), and
its slides in order with their master, layout type and, when a slide doesn't follow the master's,
its own background: a solid colour, or none when the slide's background has no fill. A slide also
says whether it shows the master's objects and whether it uses the master's colour scheme or its
own. Slides hold
their placeholders (title, body, centred title, subtitle, and the date, footer and slide number)
and text boxes, each with its box and its text: the text's anchoring (top, middle or bottom, and
whether it's centred across) and word wrap, paragraphs with their level, alignment (justified
included), line spacing, space before and after (in lines or points), bullet character and the
indents of the text's ruler, and runs with their font, size, bold, italic, underline and colour
(an RGB or a colour scheme slot). The text is Windows-1252. The master's placeholders set where the
default master's placeholders go, and its date, footer and slide number those of every layout. The
master's text styles become its title, body and other styles, level by level. Shapes and lines
read too: all 24 of PowerPoint 95's shapes (rectangle, rounded rectangle, ellipse, diamond, the
two triangles, parallelogram, trapezoid, hexagon, octagon, plus, five-point star, the arrow and
the thick arrow in their four directions, home plate, cube, balloon and seal) as DrawingML presets
with their adjust values (the trapezoid, wide at the top in PowerPoint 95, as its own outline, so
its text stays upright), each with its fill (or none), its line (or none) with its colour, its
width (the six line styles, 1 to 10 pt) and its dots or dashes, and its shadow with the shadow's
colour, offset and transparency; and lines from their start to their end, with their arrowheads.
A shape code no probe showed reads as a rectangle. PowerPoint 95 measures angles
counter-clockwise, DrawingML clockwise, so each is negated. A shape's geometry holds its outline
as drawn, quarter-turns and mirror included, so its angle and flips come from there (a box turned
by an odd number of quarter-turns is turned back); the rectangle, rounded rectangle and ellipse
take the angle the user set. A shape that draws nothing but text is a text box; a shape's text is
read as a text box's is. PowerPoint 95 lays it out in the box the geometry holds, turned by the
text's own angle, so the text of a shape turned before it was typed stays upright: such text is
`upright`, at its own angle, with its insets on that box's edges (a balloon's measured from its
body). A preset with a text rectangle of its own, such as an arrow's shaft, applies the insets
inside that rectangle, where PowerPoint 95 measures them from the whole box, so such text can sit
off from where PowerPoint 95 puts it. Freeforms read as custom paths through their points, in
their box, with
their format's fill, line and shadow, and open ones with their arrowheads. Groups read as groups
of their members, which keep their places on the slide (PowerPoint 95 can't turn or flip a
group), nested up to 32 deep. Pictures read as picture shapes in their box, with their crop and
the line and fill PowerPoint 95 draws them with. PowerPoint 95 keeps every picture as a Windows
metafile, whatever was inserted; each becomes `image/x-wmf` media as stored, as the PowerPoint 97
path keeps its metafiles, read once however many shapes show it, and all of them within the
PowerPoint 97 path's 2 GiB budget. A picture whose picture can't be read is left out. Each slide's
notes page gives the slide its notes: the text of the page's notes placeholder, its paragraphs
and runs formatted as a slide's are.

The caller's `craft_pptx::Defaults` supplies the master each of the file's masters starts from:
its layouts and placeholders. The file's masters then place and style the placeholders that
master has. With `craft_pptx::Plain` (one blank layout, no placeholders), the slides still read
with their own boxes.

The reader was written for DeckCraft (storytold/deckcraft#1137); the history of
`crates/ppt-binary` names its authors. Its tests build `.ppt` files from records; no file made
by PowerPoint is used. One optional test reads real PowerPoint 95 files from the directory
`CRAFT_PPT95_SAMPLES` names, and prints a `SKIPPED:` line when it is unset; no such file is in the
repository.
