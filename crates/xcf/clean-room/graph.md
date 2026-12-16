# Inert effect graph reader

This record covers the text passed to `effects::graph::parse` only. There is
no new XCF wire layout here. The API projects a documented chain notation into
an inert, caller-declared schema. The source remains available in `Graph::raw`.
No operation runs. A malformed graph returns an error and leaves the caller's
input untouched.

The parser was written independently from the public data declarations, the
published documentation below and the project's existing behavioral tests.
The tests also exercised internal helpers for budget, token and cancellation
checks, so their call signatures were retained. The former parser bodies were
not consulted. The existing tests define reader behavior and cannot establish
another implementation's behavior.

## Evidence boundaries

The [two published corpus examples](../PROVENANCE.md#graph-text) establish
only a single operation and one chain reusing an earlier input. No new corpus
files, pixel comparisons or XCF authoring were involved. The supplemental
command-line observations below include a versioned replay and do not establish general GEGL conformance, acceptance of a
clean-room plan, or a freeze of undocumented syntax. A claim to implement
additional undocumented features would need the separate plan, approval,
freeze and verification described in [the format standard](../../../docs/clean-room.md).

## Sources in consultation order

The following is a retrospective index for 2026-12-12 UTC. The initial
session recorded the order and probe inputs but did not record the time of
every page open. The initial reads and probes occurred before 10:16 UTC.
No implementation links were followed.

1. [Craft clean-room standard](https://raw.githubusercontent.com/storytold/craft-contrib/main/standards/clean-room.md),
   §1 and §4, for source and fixture eligibility. A repository issue-title
   search for `repo:storytold/craft-libs XCF graph` and main-branch path
   history checked for duplication. Neither was used for format information.
2. The installed CLI help and XML output identified a way to inspect
   hand-authored chains without loading an image. Runs 1–3 below.
3. [GEGL operation chain guide](https://gegl.org/gegl-chain.html), updated
   2025-04-18, “Examples” and “Color management”, and the
   [graph operation documentation](https://gegl.org/operations/gegl-gegl.html),
   “pipeline”. These show consecutive operations, assignments, quoted words,
   references, bracketed inputs, comments and relative units. The guide's
   `#syntax` URL resolved to the same guide.
4. CLI controls, property types and scalar probes, runs 4–111.
5. [GEGL Color constructor](https://developer.gimp.org/api/gegl/ctor.Color.new.html)
   and [chain creation](https://developer.gimp.org/api/gegl/func.create_chain.html),
   API 0.4, documentation for 0.4.72. The former takes a color string but
   supplies no full grammar. The latter describes the command-line input and
   relative dimension. [CSS Color 4](https://www.w3.org/TR/2026/CRD-css-color-4-20261207/),
   §§5.2, 6.1 and 6.3, supplies the hexadecimal byte expansion, sRGB keyword
   values and transparent black. [GLib shell argument documentation](https://docs.gtk.org/glib/func.shell_parse_argv.html),
   API 2.0, describes grouping arguments without shell expansions. It motivates
   a reader policy and says nothing about GEGL internals.
6. CLI graph string probes, runs 112–130. The subsequent project test
   integration used the declarations and regression expectations, including
   the public limits in the [crate README](../README.md#graph-fixed-caps).

## Classification of the observation log

The [clean-room standard](https://github.com/storytold/craft-contrib/blob/main/standards/clean-room.md)
§1.4 permits a separate tool process to check output. The
[format process](../../../docs/clean-room.md) calls for a per-run record
of black-box observations. That is the basis for retaining
`graph-probes.jsonl` here as an experiment log. It is outside the fixture
set. Neither the reader nor its tests load it. It is not a specification,
a set of expected test outputs or a grant of rights to GEGL material.

- The project authored the probe program, argument lists and synthetic
  Rust tests. The chain guide documents the notation separately.
- The JSONL header identifies the original run. Each numbered record mixes
  the authored arguments with measured process facts and selected values
  derived from tool output. Those include operation and property names,
  serialized scalar values, types, flags and decoded rejected input keys.
  These fields record observations of the identified runs only. They are
  not project-authored examples of how a conforming parser must behave.
- The log excludes raw diagnostic messages, help text, full XML, application
  assets and implementation code. The [versioned replay](#versioned-replay)
  documents the package, identity checks and the matching records. Keeping
  this evidence does not resolve the separate inherited provenance decisions.

## Command-line observations

[Probe program](graph-probe.py) and [per-invocation record](graph-probes.jsonl).
The original inputs were generated for this work. The program accepts a
path to a local, prebuilt GEGL command-line executable. It uses the Python
standard library and sends only the arguments in the program, without a
shell, a plug-in written for this project, or an input file.

```sh
python -I graph-probe.py /path/to/gegl > local-results.jsonl
```

The tested executable was the Windows `gegl.exe` supplied in the installed
GIMP 3 distribution. Its SHA-256 is
`38a9356eb6741ae8b9812740e1c879affd0fe794f4a28c661f6e036894efca06`.
The version switch produced usage information, so there is no independently
verified GEGL release number or installer provenance for this local binary.
No binary or application output file is included. The log retains input
arguments, process status, a stderr flag, selected public property facts,
and our own decoded test keys. It omits raw diagnostics and help text.
A zero exit code alone does not indicate a valid chain.

Runs are numbered in the order of the original exploratory commands.
The Python replay at 10:19:58 UTC initially checked stdout alone for usage
information in runs 1–2. The corrected replay at 10:20:50 UTC checks both
streams. Runs 3–130 produced identical recorded fields in both replays.
The latter replay is committed. These observations are scoped to these
inputs. They are not a zero-tuning verification of an undocumented format.

### Versioned replay

On 2026-12-15 UTC we checked the Windows package registration (GIMP
3.2.4.0) and the bundled `lib/pkgconfig/gegl-0.4.pc` (GEGL 0.4.70), then
checked the signed installer against the [official release index](https://www.gimp.org/gimp_versions.json)
(STABLE, 3.2.4, Windows, 2026-04-18). The Authenticode signature was valid.
The replay began at 19:31:52.389530 UTC using the command above with the
installed executable. No producer source or input image was needed.

| File | SHA-256 |
| --- | --- |
| `gimp-3.2.4-setup.exe` | `ec31d757dd82831d201ffcf47ffeac4175df739e0c02d5122e89aeeadfb988cc` |
| `bin/gegl.exe` | `11489a5d55b034766460a9213c320159e618bdf80a58a21ac77ef4bb12b5ddd6` |
| `bin/libgegl-0.4-0.dll` | `95b3be41918aa3c16552552f5764173b79131b690c54f832abcdfc3a7b6e32b3` |
| `lib/pkgconfig/gegl-0.4.pc` | `226ab65b8b413da2efabfb2ccd94b6858dee15ebc6dc10b1e9e721c4728dde0d` |

We also verified the three installed file hashes against the installer
metadata. In this package the second Inno Setup metadata stream starts
at byte 186309707. After its 13-byte header, verify and remove the four-byte
CRC preceding each chunk of up to 4096 bytes. Expand the concatenated
LZMA1 stream using its five property bytes. The three raw SHA-256 digests
occur at offsets 801663, 804956 and 705899 respectively in the expanded
metadata, counting from zero.

The [invocation log](graph-probes.jsonl) also records every replay result.
Only the first line (executable hash and UTC start) differed. Lines 2-131
were identical, including arguments, exit status, stderr flags and recorded
values. Their SHA-256 with UTF-8, LF and a final newline is
`c2b597288b2e1206a6ed0276084a660dfaabaaaec2f21d1f4a01fabdd263621d`.
The replay supplies versioned evidence for these inputs without assigning
a release to the earlier binary.

### Observations and reader choices

| Runs | Observed boundary | Reader policy |
| --- | --- | --- |
| 1–8 | CLI controls, typed property names, XML output, nested graph string | No run-time CLI dependency. The caller declares types. |
| 9–26, 71–82 | Opposite-default Boolean properties agreed. `true`, `True`, `TRUE`, `yes`, `Yes`, `YES`, `y`, `Y`, `1` and `on` produced true. `ON`, `TrUe`, `2` and other tested counterexamples produced false. | This finite affirmative list is the project convention. The original word remains available even for other spellings. No general case folding or trimming. |
| 27–42 | Signed offsets and unsigned seeds truncated ordinary decimal fractions toward zero. Some malformed spellings were coerced and some unsigned results wrapped. | Accept complete finite decimal numbers, truncate in decimal, check the API's i64 or u32 range, retain unsupported integer text with an indexed diagnostic. No platform overflow, hexadecimal coercion or partial number consumption. A relative coefficient remains unresolved. |
| 43–70, 83–102 | Hex and keyword results differed from literal RGB component output. Some color names and negative RGB probes caused warnings. CMYKA alpha in the XML differed from the supplied alpha. | Keep sRGB for CSS hex and the 16 basic names. `none` and `transparent` denote transparent black. RGB(A) is a linear component record. Read finite comma-separated RGB(A) and CMYK(A) fields exactly as numeric inputs, including written alpha, allowing ASCII whitespace around functions. Never infer a profile, normalize CMYK, clip, or reproduce a fallback color. Unsupported forms are errors. |
| 103–111 | Short operation names serialized with a `gegl:` qualifier. Case and underscore substitutions failed in the tested names. Repeated scalar assignments in run 106 produced the last value. Run 109 gave no useful error for an unfinished quote. | Prefer an exact declaration, then permit a single `gegl:` prefix on an otherwise unqualified name. Preserve original spelling. Match field and label names exactly. Reject duplicate direct properties and unfinished quotes. |
| 112–130 | A nested graph's unknown-property diagnostics revealed our own decoded keys. Quoted fragments and escaped spaces joined. A comment after whitespace ended at newline. A backslash before an ordinary letter survived double quotes. | Group words without expansion, preserving single-quoted content. Outside quotes, remove an escaped newline. Inside double quotes, unescape double quote, backslash, dollar, backtick and newline. Retain any other backslash. Reject NULs and dangling escapes. |

## Structural choices made by this reader

- A word splits at its first decoded equals sign. An unquoted opening bracket
  at the beginning of the value starts an auxiliary chain. Empty quoted
  segments have no payload. Unquoted trailing closing brackets terminate
  blocks. Quoted or escaped delimiters remain data. Unquoted keyframe
  openers are unsupported. No substitutions, commands or paths are evaluated.
- The root starts with the source. Auxiliary inputs start disconnected.
  Label definitions are local to one parse. A reference must already be
  resolved. A pending node becomes visible after all its inputs, preventing
  cycles. A scalar edit through a reference can replace an earlier scalar,
  never an edge. Updating a scalar also updates its diagnostic.
- Exact declared choice words take precedence over declared numeric values.
  Unknown operations and fields retain their spellings with indexed
  diagnostics. Configuration is opaque. These are schema rules, independent
  of any particular installed operation registry.
- The reader enforces the documented project caps and checks cancellation.
  It debits anticipated allocation growth before reservation and accounts
  for any extra reported capacity. On success only the returned graph's
  owned capacities remain billed. A non-cancellation failure releases
  retained storage. Work already performed remains charged.
