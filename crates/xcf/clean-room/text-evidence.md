# XCF text layers — public evidence and limits

**Decision.** Keep the saved layer pixels and opaque parasite bytes. Report
editable text as unsupported. This survey covers published documentation only.
No sample, binary observation, undocumented derivation or freeze is part of it.

## What the file specification establishes

- [XCF][xcf], *Basic concepts → Text* and *Layer properties*, describes an
  ordinary layer with text metadata. Property 26 (`PROP_TEXT_LAYER_FLAGS`)
  carries a 32-bit word. Bit 0 protects the layer name on text edits. Bit 1
  signals changes to the pixels since rendering. In particular, recreating
  the text can lose paint edits.
- [XCF][xcf], *Parasites* and `PROP_PARASITES`, defines property 21 as a
  sequence bounded by its byte length. Each entry has a name (XCF string),
  32-bit flags, a 32-bit byte count and that many payload bytes. For duplicate
  names on the same element the last entry takes precedence.
- The [parasite registry][registry] describes `gimp-text-layer` as a persistent
  layer entry carrying a serialized text object with a final NUL. The byte
  count still bounds the payload. [XCF version history][xcf] records a font
  format change at version 19. Neither reference specifies the inner grammar
  or a mapping between font representations.

## What public interfaces establish

| Question | Documented behavior | Limit for a reader |
| --- | --- | --- |
| Paragraph direction | The [layer API][base] exposes a [base direction][dirs], including vertical modes. [Pango automatic direction][auto] defaults to per-paragraph detection, with surrounding context for neutral paragraphs. It can swap left and right alignment when paragraph and context differ. | The API does not establish which mode the writer uses or how to map a saved direction to individual paragraphs. |
| Unequal resolution | [XCF][xcf] `PROP_RESOLUTION` stores separate horizontal and vertical pixels per inch. [Font size][size] includes a unit. [PangoCairo][dpi] uses one resolution to convert points to drawing units. | No axis choice, aspect correction, transform order or rounding rule follows from these facts. |
| Spacing | The [text tool][tool] describes signed pixel adjustments for letters and lines. See also the [letter][letters] and [line][lines] getters. [Pango markup][markup] specifies its own letter-spacing units and [layout spacing][spacing] uses Pango units. | The controls do not define serialized units, scaling or how layer and run settings combine. |
| Weight | The [markup getter][getter] returns Pango markup. Its [weight attribute][markup] accepts names or numbers. [Pango weights][weight] include normal 400 and bold 700. | This supplies no conversion for numeric weights inside an XCF font record or policy for matching a missing face. |
| Legacy GDynText | Neither the [file specification][xcf] nor the [registry][registry] identified a GDynText field schema in the searches below. | Leave legacy data opaque, including any presumed version, separators, escaping, field positions, units and defaults. |

Deriving the missing rules would require a separate record under the
[format procedure](../../../docs/clean-room.md), including initial assumptions,
a maintainer-approved plan before experiments and a freeze before verification.

## Source log

2026-12-12 UTC. Times below identify the start of each lookup group. Links
identify the pages in lookup order. Only public documentation was used.

- 10:14 — Reviewed the local format procedure and [shared standard][rules].
- 10:14:31 — [XCF][xcf], find `text layer`. Took the version change and flags.
  Nearby prose named implementation files for layer modes and flags. No source
  links were followed or implementation details used.
- 10:14:39 — Same page, find `gimp-text-layer`, `PROP_RESOLUTION`, `GDynText`,
  `PROP_PARASITES`. Found the two resolutions and entry structure.
- 10:14:45 — Same page, *Parasites*, *Text* and property 21. Checked the
  length boundary, duplicate handling and layer type.
- 10:14:53 — [Standards index][index] for related documents, then
  [text tool][tool], [automatic direction][auto] and [weights][weight]
  for control units, paragraph behavior and weight scale.
- 10:15:02 — GIMP 3.0 [base direction][base], [directions][dirs],
  [font size][size], [letter spacing][letters] and [line spacing][lines].
  Checked the API meanings and available modes.
- 10:15:11 — Web searches for the registry and legacy format, in order.
  Only the registry was a new relevant document.
  - `site:developer.gimp.org/core/standards/ "gimp-text-layer" parasite GDynText`
  - `site:docs.gimp.org "GDynText" parasite format`
  - `site:developer.gimp.org "gimp-text-layer" "parasites" text format`
- 10:15:18 — [Registry][registry], find `gimp-text-layer` and `gdyntext`.
  Confirmed the current entry and terminator. No legacy match.
- 10:15:25 — [Registry][registry], find `dynamic` and `text`, then
  [XCF][xcf], find `text`. No further field definitions found.
- 10:15:44 — [Markup getter][getter], [markup][markup],
  [resolution][dpi] and [layout spacing][spacing]. Checked distinctions
  between API values and layout units.
- 10:15:58 — Rechecked [markup weight][markup], [point conversion][dpi]
  and the [XCF text section][xcf] for the scope of those statements.

[rules]: https://raw.githubusercontent.com/storytold/craft-contrib/main/standards/clean-room.md
[xcf]: https://developer.gimp.org/core/standards/xcf/
[index]: https://developer.gimp.org/core/standards/
[tool]: https://docs.gimp.org/3.0/en/gimp-tool-text.html
[auto]: https://docs.gtk.org/Pango/method.Layout.set_auto_dir.html
[weight]: https://docs.gtk.org/Pango/enum.Weight.html
[base]: https://developer.gimp.org/api/3.0/libgimp/method.TextLayer.get_base_direction.html
[dirs]: https://developer.gimp.org/api/3.0/libgimp/enum.TextDirection.html
[size]: https://developer.gimp.org/api/3.0/libgimp/method.TextLayer.get_font_size.html
[letters]: https://developer.gimp.org/api/3.0/libgimp/method.TextLayer.get_letter_spacing.html
[lines]: https://developer.gimp.org/api/3.0/libgimp/method.TextLayer.get_line_spacing.html
[registry]: https://developer.gimp.org/core/specifications/parasites/
[getter]: https://developer.gimp.org/api/3.0/libgimp/method.TextLayer.get_markup.html
[markup]: https://docs.gtk.org/Pango/pango_markup.html
[dpi]: https://docs.gtk.org/PangoCairo/func.context_set_resolution.html
[spacing]: https://docs.gtk.org/Pango/method.Layout.set_spacing.html
