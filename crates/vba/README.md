# craft-vba

This beta proposes shared ownership and releases in craft-libs under [RFC-0158](https://github.com/storytold/craft-contrib/pull/158).
Use `cargo build --locked -p craft-vba` and `cargo test --locked -p craft-vba` at the workspace root.
Windows builds require the regional API additions in [craft-win32 #12224](https://github.com/storytold/craft-libs/pull/12224).
The process bridge has its own review. This proposal has not been released.

> Experimental integration checkout: use the matching modified GridCraft v63 host (documentEvents 2, debugger 4, UserForms 14, runtime checkpoint 22). ADO/COM remain bounded adapters; this is not full VBA/VBE compatibility.
VBA macros for the craft apps (GridCraft, DeckCraft and WordCraft), as an add-in that runs in its own
process. The app draws the Developer tab (Visual Basic, Macros, Record Macro); craft-vba does the
language:

- reads and writes the document's VBA project (`vbaProject.bin`, [MS-OVBA]);
- runs its macros with an interpreter for VBA ([MS-VBAL]);
- reaches the app's objects through its `host/sync`, the same object paths as the Office
  add-ins' bridge: Excel's (`Range`, `Cells`, `Worksheets`, …) in GridCraft, PowerPoint's
  (`ActivePresentation`, `Slides`, `Shapes`, …) in DeckCraft, Word's (`ActiveDocument`,
  `Paragraphs`, `Selection`, …) in WordCraft, chosen by `initialize`'s `host.id` (`deckcraft`
  gets PowerPoint's, `wordcraft` Word's, every other app Excel's);
- records GridCraft's, WordCraft's and DeckCraft's commands as a VBA Sub (DeckCraft's is a craft
  extra: PowerPoint itself has had no macro recorder since 2007).

It speaks the craft plugin protocol (JSON-RPC 2.0 over standard input and output, one message per
line), version 1.1. Everything comes from the published specifications and public documentation
(clean room).

## Historical standalone installation

> The following release notes, capability versions and installation instructions are historical. For the current contract use the requirements at the top of this file.

In GridCraft, open **File › Options › Add-ins**, type `sirmmo/craft-vba` in **Install from GitHub**
and confirm. GridCraft downloads the release zip for your computer (macOS Apple silicon or Intel,
Windows x64, Linux x86_64) and loads it; the **Developer** tab appears. Macros in a workbook
stay off until you click **Enable Content** (Developer › Macro Security changes that).

This needs a GridCraft with protocol 1.1 and the Developer tab (branch `feat/officejs` for now).

## Building from source

```sh
cargo build --release
mkdir -p ~/.config/gridcraft/plugins/vba
cp target/release/craft-vba ~/.config/gridcraft/plugins/vba/
target/release/craft-vba --manifest > ~/.config/gridcraft/plugins/vba/plugin.json
```

(`~/Library/Application Support/GridCraft/plugins/vba` on macOS.)

## Protocol 1.1

The app asks (besides `initialize`):

| Request | Answer |
|---|---|
| `macros/list {}` | `{"macros": [{"name": "Module1.Hello", "module", "procedure"}]}`: public Subs without required parameters, of standard and document modules |
| `macros/run {"name": "Module1.Hello" \| "Hello", "control"?: {"id", "tag"}}` | `{}`, or an error `{"code": 1, "message": "Run-time error '13': Type mismatch", "data": {"module", "line", "number", "compile"}}` |
| `macros/modules {}` | `{"modules": [{"name", "kind": "standard"\|"class"\|"document", "source"}]}` |
| `macros/saveModule {"name", "source"}` | `{}` (or `{"compileError": {"line", "message"}}`: saved anyway); creates the project when there's none |
| `macros/deleteModule {"name"}` | `{}` |
| `macros/record {"steps": [{"command", "params"}], "name"?}` | `{"source": "Sub Macro1()…End Sub"}` (Excel's objects in GridCraft, Word's in WordCraft, PowerPoint's in DeckCraft) |

While the app waits for an answer, craft-vba asks it:

| Request | Answer |
|---|---|
| `host/sync {"actions": [...]}` | `{"results": [...]}`, or an error whose `data` is `{"code": "ItemNotFound", "action": i}` |
| `host/vbaProject/get {}` | `{"base64": "…" \| null}` |
| `host/vbaProject/set {"base64": "…"}` | `{}` |
| `host/message {"text", "title"?}` | `{"result": 1}` (MsgBox) |
| `host/log {"text"}` | `{}` (Debug.Print) |

Line numbers count the module's stored source, its `Attribute VB_Name` line included.

`control` is the ribbon button that ran the macro: a Sub with a parameter gets it as Excel passes
it (`Sub Go(control As IRibbonControl)`, with `control.Id` and `control.Tag`); a Sub without
parameters runs as it is. Such callbacks aren't in `macros/list`, as in Excel's Macros box.

## What runs

- **Modules:** `Option Explicit`, `Option Base`, `Option Compare Text`; module variables and
  constants (`Public`/`Private`), `Enum`; `Sub`, `Function`, `Property Get` with `ByVal`/`ByRef`,
  `Optional` with defaults, `ParamArray`. Calls across modules (`Module1.Proc` too) and
  `Application.Run`.
- **Statements:** `Dim`/`Static`/`ReDim [Preserve]`/`Const`/`Erase`; assignment, `Set`, `Let`,
  `Call`; `If` (block and single-line), `Select Case` (`Is`, `To`, lists), `For … Step`,
  `For Each` (arrays, ranges, worksheets, collections), `Do While/Until … Loop While/Until`,
  `While … Wend`, `Exit`, `With`, labels and `GoTo`, `On Error Resume Next/GoTo label/GoTo 0`,
  `Resume Next`, `Resume label`, `End`, `Debug.Print`;
  files: `Open … For … [Access …] [lock] As #n [Len=…]` (`Shared`/`Lock Read`/`Lock Write`/
  `Lock Read Write` are enforced and take a real OS advisory lock), `Close`, `Seek`,
  `Print #` (`Spc`, `Tab`, zones), `Write #` (quoted strings, `#TRUE#`/`#NULL#`/`#ERROR n#`,
  universal dates), `Input #` (by declared type), `Line Input #`, `Width #`, `Get`/`Put` —
  over one explicitly authorized host-held file per workbook.
- **Values:** Variant, Integer (overflow is error 6), Long, Double, String, Boolean, Date, Object,
  arrays (multi-dimensional, bounds checked), `Collection`, `Err` (`Number`, `Description`,
  `Raise`, `Clear`).
- **Functions:** strings (`Len`, `Left`, `Right`, `Mid`, `InStr`, `InStrRev`, `Replace`, `Trim`,
  `UCase`, `LCase`, `Split`, `Join`, `Format`, `Space`, `String`, `StrReverse`, `StrComp`, `Chr`,
  `Asc`), conversions (`CStr`, `CInt`, `CLng`, `CDbl`, `CBool`, `CDate`, `Val`, `Str`, `Hex`,
  `Oct`), tests (`IsNumeric`, `IsEmpty`, `IsNull`, `IsArray`, `IsObject`, `IsMissing`, `IsDate`),
  math (`Abs`, `Int`, `Fix`, `Round` (banker's), `Sqr`, `Sgn`, `Exp`, `Log`, `Sin`, `Cos`, `Tan`,
  `Atn`, `Rnd`), dates (`Now`, `Date`, `Time`, `Timer`, `Year`, `Month`, `Day`, `Hour`, `Minute`,
  `Second`, `Weekday`, `DateSerial`, `TimeSerial`), `UBound`, `LBound`, `Array`, `IIf`, `Choose`,
  `TypeName`, `VarType`, `RGB`, `MsgBox`, and the `vb…`/`xl…` constants.
- **Excel:** `Application` (`ActiveSheet`, `ActiveCell`, `Selection`, `ActiveWorkbook`,
  `ThisWorkbook`, `Worksheets`, `Sheets`, `Range`, `Cells`, `Rows`, `Columns`,
  `WorksheetFunction.Sum/Max/Min/Average/Count/CountA`, `ScreenUpdating` and friends accepted),
  `Worksheets` (`Count`, `Item` by name or number, `Add`, `For Each`), `Worksheet` (`Name`,
  `Index`, `Range`, `Cells`, `Rows`, `Columns`, `UsedRange`, `Activate`, `Select`, `Delete`),
  `Range` (`Value`/`Value2` (one value, or a 1-based 2-D array), `Formula`, `NumberFormat`,
  `Text`, `Address`, `Row`, `Column`, `Count`, `Rows`, `Columns`, `Cells`, `Item`, `Offset`,
  `Resize`, `EntireRow`, `EntireColumn`, `End(xlUp/xlDown/xlToLeft/xlToRight)`, `Font` (`Bold`,
  `Italic`, `Color`, `Size`, `Name`, `Underline`, `Strikethrough`), `Interior.Color`,
  `ClearContents`, `ClearFormats`, `Clear`, `Select`, `Activate`), `IRibbonControl` (`Id`, `Tag`,
  `Context`). Colours are VBA's numbers
  (`RGB(255, 0, 0)` is red).

### PowerPoint (DeckCraft)

- `Application` (`ActivePresentation`, `ActiveWindow`, `Presentations`, `Name`, `Version`,
  `Run`), `Presentation` (`Slides`, `Name`).
- `Slides` (`Count`, `Item`/`(i)`, `Add(Index, ppLayout…)`, `FindBySlideID`, `For Each`),
  `Slide` (`SlideIndex`, `SlideNumber`, `SlideID`, `Shapes`, `Layout`, `CustomLayout.Name`,
  `Delete`, `Select`).
- `Shapes` (`Count`, `Item`/`(i)` by number or name, `AddTextbox`, `AddShape`, `AddLine`,
  `For Each`), `Shape` (`Name`, `Left`, `Top`, `Width`, `Height`, `Id`, `Type`, `HasTextFrame`,
  `TextFrame`, `Fill`, `Line`, `Select [Replace]`, `Delete`).
- `TextFrame` (`TextRange`, `HasText`, `WordWrap`, `AutoSize`), `TextRange` (`Text` (paragraphs
  end with `vbCr`, as in PowerPoint), `Length`, `Start`, `InsertAfter`, `InsertBefore`, `Font`),
  `Font` (`Bold`, `Italic`, `Underline`, `Size`, `Name`, `Color`), `ColorFormat` (`RGB`, `Type`),
  `FillFormat` (`ForeColor`, `Visible`, `Transparency`, `Solid`), `LineFormat` (`ForeColor`,
  `Weight`, `Visible`).
- `Shapes.FindById`, `Shape.IncrementLeft`/`IncrementTop`.
- `ActiveWindow.Selection` (`Type`, `ShapeRange`, `SlideRange`, `TextRange` (the one selected
  shape's text), `Unselect`; a range of one shape or slide answers for it, `Left`/`Top`/`Width`/
  `Height`, `IncrementLeft`/`IncrementTop` and `Delete` apply to all its shapes, `SlideRange.Delete`
  to all its slides),
  `ActiveWindow.View` (`GotoSlide`, `Slide`), `IRibbonControl`.
- `AddShape` draws `msoShapeRectangle`, `msoShapeRoundedRectangle`, `msoShapeOval`,
  `msoShapeIsoscelesTriangle`, `msoShapeRightTriangle`, `msoShapeDiamond`,
  `msoShapeParallelogram`, `msoShapeTrapezoid`, `msoShapeOctagon`, `msoShapeHexagon`,
  `msoShapeRegularPentagon`, `msoShapeCross`, `msoShapeCan`, `msoShapeCube`, `msoShapeBevel`,
  `msoShapeFoldedCorner`, `msoShapeSmileyFace`, `msoShapeDonut`, `msoShapeNoSymbol`,
  `msoShapeBlockArc`, `msoShapeHeart`, `msoShapeLightningBolt`, `msoShapeSun`, `msoShapeMoon`,
  the arrows (`Right`, `Left`, `Up`, `Down`, `LeftRight`, `UpDown`), `msoShapePentagon`,
  `msoShapeChevron`, `msoShapeFlowchartProcess` and the 4, 5, 8, 16, 24 and 32-point stars.
- The recorder is a craft extra (PowerPoint has none): it writes DeckCraft's steps as
  PowerPoint VBA that craft-vba runs back. Indexes in the steps are 0-based, slides in VBA
  1-based; shapes are found by their id on the slide showing, or are the selection.
  `slide.new` → `ActiveWindow.View.GotoSlide ActivePresentation.Slides.Add(i, ppLayout…).SlideIndex`
  (after the current slide by default, with the layout PowerPoint would pick; `title`/`body` set
  `Shapes(1)`/`Shapes(2)`'s text), `slide.delete` → `Slides(i).Delete`,
  `Slides.FindBySlideID(id).Delete` or `Selection.SlideRange.Delete`, `slide.go`/`next`/
  `previous`/`first`/`last` → `ActiveWindow.View.GotoSlide …`, `slide.selectSlides` (one
  slide) → `Slides(i).Select`, `insert.textBox` → `Shapes.AddTextbox(…).Select`, `shape.insert`
  → `Shapes.AddShape(msoShape…, …).Select` (or `AddLine`), then the text through
  `Selection.TextRange.Text`, `text.insert` → `Selection.TextRange.InsertAfter` (typing in a row
  is one line), `text.set` → `….TextFrame.TextRange.Text`, `format.bold`/`italic`/`underline` →
  `Selection.TextRange.Font.Bold = msoTrue|msoFalse|msoTriStateToggle`, `format.size`/`font`/
  `color` → `….Font.Size`/`Name`/`Color.RGB`, `shape.fill` → `….Fill.ForeColor.RGB`,
  `Fill.Visible = msoFalse`, `Fill.Transparency`, `shape.line` → `….Line.ForeColor.RGB`,
  `Line.Visible`, `Line.Weight`, `shape.move`/`arrange.nudge` → `IncrementLeft`/`IncrementTop`
  (or `Left`/`Top`), `shape.resize`/`shape.setBounds` → `Left`/`Top`/`Width`/`Height`,
  `shape.rename` → `Name`, `edit.select`/`selection.select` →
  `Shapes.FindById(id).Select [msoFalse]`, `edit.deselect` → `Selection.Unselect`,
  `edit.delete` → `….Delete`; `text.edit`/`text.exit` write nothing; any other step becomes a
  comment (`' (step not recorded: transition.apply)`), as do theme colours and presets craft-vba
  can't draw.
- Constants: `msoTrue`/`msoFalse`/`msoTriStateToggle`, `msoTextOrientation…`, `msoShape…`,
  shape types (`msoAutoShape`, `msoTextBox`, …), `ppLayout…`, `ppSelection…`, `ppAutoSize…`.
- Tri-states read as `msoTrue` (-1), `msoFalse` (0) or `msoTriStateMixed` (-2); colours are
  VBA's numbers. `Slides(99)` is run-time error 9, as a missing slide or shape is.

### Word (WordCraft)

- `Application` (`ActiveDocument`, `ThisDocument`, `Documents`, `Selection`, `Name`, `Version`,
  `Run`), `Documents` (`Count` = 1, `Documents(1)` or by name), `Document` (`Content`,
  `Paragraphs`, `Range` (`Range()` is the whole document, `Range(0, 0)` its start), `Name`,
  `BuiltInDocumentProperties("Title"/"Subject"/"Author"/"Keywords"/"Comments")` (or
  `wdPropertyTitle`…, `.Value`), `Styles(name or wdStyle…)`, `Save`). A `ThisDocument` module
  is also the document (`ThisDocument.Paragraphs`).
- `Paragraphs` (`Count`, `Item`/`(i)`, `First`, `Last`, `Add`, `For Each`), `Paragraph`
  (`Range`, `Style`, `Alignment`, `SpaceAfter`, `SpaceBefore`, `LeftIndent`, `RightIndent`,
  `FirstLineIndent`, `LineSpacing`, `Format`, `Next`, `Previous` (`Nothing` past the ends)).
- `Range` (`Text` (paragraphs end with `vbCr`, as in Word; a paragraph's range and `Content`
  end with the final mark), `InsertAfter`, `InsertBefore`, `InsertParagraphAfter`,
  `InsertParagraphBefore`, `Font`, `Bold`, `Italic`, `Style`, `Paragraphs`, `ParagraphFormat`,
  `HighlightColorIndex`, `Select`, `Delete`), `ParagraphFormat` (`Alignment`, spacing and
  indents, over all the range's paragraphs), `Font` (`Bold`, `Italic` (`True`, `False`,
  `wdToggle`), `Size`, `Name`, `Color`, `Underline`), `Style` (`Name`, `NameLocal`).
- `Selection` (`Text`, `TypeText`, `TypeParagraph`, `Font`, `Range`, `Paragraphs`,
  `ParagraphFormat`, `Style`, `HomeKey`/`EndKey Unit:=wdStory`, `WholeStory`, and the
  `Range` members above), `IRibbonControl`.
- Constants: `wdAlignParagraph…`, `wdUnderline…` (`None`, `Single`, `Words`, `Double`,
  `Dotted`, `Thick`, `Dash`, `DotDash`, `DotDotDash`, `Wavy`), `wdColor…` (`Black`, `White`,
  `Red`, `Green`, `BrightGreen`, `Blue`, `Yellow`, `Turquoise`, `Pink`, `DarkRed`, `DarkBlue`,
  `Teal`, `Violet`, `DarkYellow`, `Gray50`, `Gray25`, `Orange`, `Gold`, `Automatic`), the
  highlight indexes (`wdNoHighlight`, `wdBlack` … `wdYellow` 7 … `wdGray25`), `wdStyle…`
  (`Normal`, `Heading1`…`Heading9`, `Title`, `Subtitle`, `ListParagraph`, `Quote`,
  `IntenseQuote`), `wdProperty…`, `wdUndefined`, `wdToggle`, `wdStory`, `wdLine`, `wdExtend`.
- Colours are VBA's numbers (`RGB(255, 0, 0)` is red). A font property that differs across
  the text reads `wdUndefined` (9999999), as in Word (a name reads `""`), and so does a
  paragraph format that differs across a range's paragraphs. `Paragraphs(99)` is run-time
  error 9.
- The recorder writes WordCraft's steps as Word does: `text.insert` → `Selection.TypeText`
  (line breaks in it → `Selection.TypeParagraph`), `text.newParagraph` →
  `Selection.TypeParagraph`, `format.bold`/`italic` → `Selection.Font.Bold = True|False|wdToggle`,
  `format.underline`, `format.size`, `format.font`, `format.color` (→ `wdColor…` or `RGB(…)`),
  `format.highlight` → `Selection.Range.HighlightColorIndex`, `para.style` →
  `Selection.Style = ActiveDocument.Styles("…")`, `para.alignLeft/alignCenter/alignRight/justify`
  and `para.align` → `Selection.ParagraphFormat.Alignment`, `caret.docStart`/`docEnd` →
  `Selection.HomeKey`/`EndKey Unit:=wdStory`, `select.all` → `Selection.WholeStory`; any
  other step becomes a comment (`' (step not recorded: caret.left)`).

A macro is one undo step in the app. Reads are cached (a sheet's used range is read once), writes
are sent in batches.

## Limits

- PowerPoint: not yet tables, pictures, groups, placeholders by type, `Characters`/`Paragraphs`/
  `Runs` (text formatting applies to a shape's whole text), `Rotation`, `ZOrder`, `Duplicate`,
  `Copy`/`Paste`, animations, slide shows, `Shapes.Range`, notes, `TextFrame2`, `DashStyle`;
  `AddTextbox` makes horizontal text only; `AddLine` keeps the line's box but not its direction
  (a line from bottom-left to top-right is drawn top-left to bottom-right); `Slides.Add` finds
  the layout by its standard name (Title Slide, Title and Content, Blank, …) in the first
  master's layouts and uses the app's default layout when it can't; several selected shapes
  answer only the members listed above (so a recorded format step replays on one selected
  shape, not several); `Selection.TextRange` is the selected shape's whole text, not the text
  selected in it (a recorded `text.insert` adds at the end of the text).
- Word: not yet character positions (`Range.Start`/`End`, `Document.Range(Start, End)` other
  than `(0, 0)`, `Characters`, `Words`, `Sentences`, `Selection.MoveLeft` and friends,
  `HomeKey`/`EndKey` other than `wdStory`), `Find`, tables, fields, bookmarks, lists, sections,
  headers and footers, inline shapes, `wdColorAutomatic` as a colour to set,
  `wdAlignParagraphDistribute`, other document properties and custom ones, `Styles.Add`.
  Paragraphs and ranges are known by the app's ids, which are positions: after a paragraph is
  added or removed before one a macro holds (`Set p = …`), reach it again; a range from
  `Selection.Range` follows its text when its `Text` is set, keeps its extent after
  `InsertAfter`, and can't be used after `InsertBefore`/`InsertParagraphBefore`/`Delete`
  (run-time error 5). `InsertAfter` on a paragraph's range adds the text at the end of the
  paragraph (before its mark). Mixed highlights read as `wdNoHighlight` (the bridge answers
  both as `null`).
- Remaining VBA work and support boundaries are tracked in the
  [current community inventory](https://github.com/Matheus-TestUser1/gridcraft/blob/8e75c7b8a29798ea658ef27f899283d26803c6e1/docs/vba-community-status.md). Core project classes,
  language file I/O and a Date-literal subset are implemented; external COM event
  sources, complete form/event coverage, InputBox and arbitrary Declare ABI are not.
- Module/Static variables survive in one interpreter; hosts may opt into typed checkpoints between requests.
- A macro stops after 20,000,000 statements and 200 nested calls; Debug.Print joins its items
  with spaces.
- New projects are written with no performance cache (`_VBA_PROJECT` version 0xFFFF, as
  [MS-OVBA] asks of writers), references to VBA, Excel and OLE Automation, code page 1252.
  Editing an existing project keeps its references, other storages and `PROJECT` lines.

## Licence

MIT OR Apache-2.0.

## Experimental modeless UserForms

The host may register a bounded `forms: [{name, controls: [name, ...]}]` inventory on
`macros/run` and `macros/runEvent`. The host owns validated text designers and control state.
`Entry.Show vbModeless` runs `UserForm_Initialize` once per load, `Me` and control names resolve
in the form module, and `host/userform` gets/sets values and captions or shows/hides/unloads the
form. `Unload` resets host state. `macros/runEvent` executes a qualified handler such as
`Entry.Save_Click`; an optional qualified `before` handler runs first in the same interpreter
(e.g. Change before Click), and absent handlers are skipped. If neither handler exists the
result is `handled: false`. Importing a form's code uses
`macros/saveModule` with `kind: "class"`, so handlers do not appear in the public macro list.

The initializer advertises `capabilities.macros.userForms.version: 8` for the list-array,
indexed setter and paired-event protocol. Use the matching GridCraft build.

The protocol method `host/userform` takes `{form, control?, op, member, value?, args?}`.
Operations are `control` (resolve a control), `get`, `set`, `call` and cooperative `await`. The host reports errors for
unsupported members. This adds no COM/ActiveX or operating-system access. The host still gates
every macro/event with its per-document consent and groups its writes for undo/rollback.

This decodes a supported flat binary MS-OFORMS subset. It does **not** implement standalone
.frx import, complete MSForms, arbitrary class instances or the full Excel/COM ecosystem.
With `persistState: true`, run requests consume/return a bounded `runtime` checkpoint. It
preserves typed module/Static values, array bounds, Collection aliases and supported Excel/form
references; cyclic graphs and unsupported objects return explicit errors. The host scopes it
to a document/project generation and commits it only on successful completion.

A host that supplies `modal: true` must service `host/userform {op: "await"}` asynchronously.
Default Show and vbModal suspend the interpreter, dispatch events from the returned
`{name, before?, close?}` descriptor inside the same call stack, and resume after Hide/Unload.
The registered inventory and host validate event names and interactive controls. Nested modal
forms, Initialize/Activate/Deactivate/QueryClose/Terminate, ByRef Cancel and programmatic
Value/Text/ListIndex Change are implemented for the supported subset. Supported document events now bind to persisted worksheet/workbook code names and obey real EnableEvents.
Other event/property ordering still requires conformance work. Unload resets the form module's globals and Static
slots. Host-level undo/rollback, cancellation, pipe deadlines and consent remain essential.

 Controls keep their state on the host. Supported
control members include Value/Text, Caption, Enabled and Visible. ListBox/ComboBox now also
forward AddItem (optional insertion index), RemoveItem, Clear, ListCount, ListIndex, indexed
List/Column, 2-D array assignment/readback, ColumnCount, ColumnWidths, BoundColumn, TextColumn
and ListBox Selected/MultiSelect. Indexed property setters retain their arguments. List-array
bounds returned from the host start at zero; Range.Value arrays retain their normal 1-based
bounds until assigned to a list. `fmMultiSelectSingle`, `fmMultiSelectMulti` and
`fmMultiSelectExtended` are available. JSON null returned by a control remains VBA Null,
including a multi-selection ListBox Value. The host enforces list dimensions, memory limits,
selection rules and rendering; older hosts may reject these members.

The matching v8 GridCraft host implements bounded RowSource/ControlSource, ColumnHeads and
editable/list-only ComboBox. Full matching, focus/keyboard behavior,
all ColumnWidths units, exact Forms error numbers or programmatic Change event recursion.
Use the matching GridCraft source patch and its `Products.frm` example for end-to-end tests.

## Read-only binary form discovery

`macros/forms {}` inspects preserved designer `f`/`o` streams and returns `{forms, unsupported}`,
without creating an interpreter or running Initialize. The decoder covers flat Label,
CommandButton, TextBox, CheckBox, ComboBox and ListBox controls with their basic state, positions,
dimensions and list settings. Descriptors are revalidated by GridCraft before use. Unsupported
forms have a rejection reason and remain preserved; ordinary macros can still run.

The parser follows public MS-OFORMS revision 9.1 (2025-08-19), with bounded aligned records,
compressed Unicode and UTF-16, site runs and cached control types. No third-party implementation
or Office assets/files were used. Nested containers, custom classes, pictures, data bindings,
password/MaxLength/MultiLine fields and additional controls still require implementation.
Font framing is read, while typography/colors/borders/tab order use host defaults and produce
an import limitation notice. Locked controls are disabled. Source edits now preserve BaseClass
PROJECT declarations in addition to the retained designer streams.

`cargo run --example native_userform -- output.bin` generates an original synthetic project;
add `--unsupported` to generate a form with a rejected control. These are fixtures, not files
validated in Excel. GridCraft's native integration test opens the project without a text-form
replacement, runs handlers, checks cells and byte preservation, and saves/reopens XLSM.


### v5 class/document extension

User classes now support New/As New, Me, independent fields, methods, typed/ByRef arguments,
Get/Let/Set and VB_UserMemId=0 default properties, constructor/termination events and bounded
persistent instance graphs. Class handles are arena IDs; aliases and class cycles survive
checkpoint schema 7. Project-class interfaces and ordered WithEvents events are supported in v14; external interfaces, host/COM events, predeclared instances and full lifetime semantics remain open. Module arrays and instance/reference scans have aggregate allocation limits.

For Excel, the host can supply a document context with workbook and worksheet code names.
Supported Change/SelectionChange/activation handlers receive real range/sheet handles; the
host returns event descriptors after checked mutations. EnableEvents suppresses delivery of
writes while disabled. Document event depth is bounded. The matching GridCraft build queues
common UI edits and Open after consent; BeforeClose is currently an explicit event API.

Scripting.Dictionary is an original bounded Rust implementation, available through CreateObject
and New, with default Item, key enumeration/rename, comparison modes and checkpoints. It adds
no general COM, ADODB, Windows API or file access. Consult the matching GridCraft
`docs/vba-classes-events.md` and `docs/vba-mission.md` for exact scope and remaining work.

### v6 worksheet binding extension

After a form access the Excel model invalidates cached cell reads and polls host/sync for
ControlSource writes and document events. This prevents stale reads and respects EnableEvents.
Requires the matching UserForms protocol 8 host; checkpoint schema is 3. The complete
binding subset and remaining conformance work are in GridCraft docs/vba-bindings.md.


### v7 native ADODB host adapter

With the matching GridCraft v7 host, `CreateObject("ADODB.Connection"/"ADODB.Command"/
"ADODB.Recordset")` and `New ADODB.*` create typed host handles through `host/ado`. The host
implements a bounded **SQLite-backed subset**, not itself a generic Windows COM, OLE DB or ODBC implementation.
Connection/Command/Parameter/Recordset/Field objects support real parameterized SQL, read-only
row snapshots, field-first GetRows arrays, nested transactions and ByRef RecordsAffected.
Named arguments and module/Static handle checkpoints are retained (schema 4). Scalar values,
Null and bounded arrays are encoded explicitly; cyclic/nested array parameters are refused.

The trusted application must grant one local database capability before Open. Unhandled errors
and cancellation roll back still-open transactions; committed SQL remains outside worksheet
Undo. Handles are document scoped and are collected after checkpoint reachability is known.
The interpreter does not open files or load native libraries. Without the matching host these
requests fail. See the GridCraft `docs/vba-ado.md` contract for exact limits and unsupported APIs,
including generic COM, other providers and updatable Recordsets.

### v8 Windows COM bridge

CreateObject and qualified New can create explicit host-approved ProgIDs through host/com.
Obj::Com references use checkpoint schema 4 with UserForms capability 8. The Windows host
requires the separate gridcraft-com-broker, which owns interfaces on one STA and invokes
safe WinSafe APIs. Scalars and returned objects, default/indexed reads, property writes and
positional method calls are implemented. The interpreter itself never opens native COM.

The native Dictionary and default SQLite ADODB implementation remain portable. Explicit
ADODB ProgID grants route activation to Windows instead. SAFEARRAY/Null/Missing/ByRef/named
arguments, PUTREF/indexed writes, enumeration, GetObject/events/ActiveX and complete library
reference/type metadata remain open. COM effects are outside worksheet/runtime Undo. See
the matching GridCraft docs/vba-com.md and its Windows acceptance test. Linux protocol tests
use an explicitly labelled synthetic fixture and are not Windows COM acceptance.

### v14 language extension

The matching GridCraft build requires UserForms capability 11/runtime checkpoint 7/debugger 1.
Project classes support Event/RaiseEvent, ordered WithEvents subscribers, shared ByRef values,
Implements procedure/property contracts and TypeOf. Fixed strings support null defaults, padding
and truncation in scalar/fixed-array/UDT fields with UTF-16 Len/LenB string lengths.

Declare metadata is parsed. Only kernel32 GetCurrentProcessId, GetCurrentThreadId, GetTickCount,
Sleep (bounded), GetSystemTime and GetLocalTime execute, through safe MIT-licensed winsafe wrappers
on Windows. SYSTEMTIME has a checked eight-Integer layout. Unlisted DLLs/APIs/signatures and
non-Windows calls fail explicitly. There is no arbitrary DLL loader, pointer ABI, COM event
connection-point support or full VBA compatibility. Native Windows execution needs platform testing.

See GridCraft docs/vba-language-v14.md for the full implemented contract and limits.

### v15 UDT array follow-up

Required ByRef typed record-array parameters now alias caller storage, including unallocated
arrays, nested forwarding, supported ReDim Preserve, multidimensional arrays and record fields.
Canonical type identities and omitted arguments are checked. The v15 milestone retained protocol 10 / checkpoint 6.
V16 supersedes that contract and adds Erase below; binary Get/Put and full UDT/Variant conformance remain open.

### v16: Erase

Fixed arrays reset to typed defaults; dynamic arrays release their storage and require
ReDim before bounds/index access. UDT fields and fixed strings reset recursively;
ByRef array parameters retain their caller's array kind. Checkpoint 7 preserves and
validates array kinds across requests; capability 11 requires a matching host.
See GridCraft docs/vba-erase.md for limits. Full temporary array locks, binary Get/Put,
complete UDT/Variant interoperability and broader language conformance remain open.

### v17: disk I/O, typed Variant records and array leases

Requires the matching GridCraft capability 12/checkpoint 8 host. Binary/Random Open,
Close, Seek, Get/Put and file intrinsics use an explicitly authorized host-held file.
Packed record encoding is independent of native ABI layout. Public exposed project
records and typed arrays can be copied through Variant and checkpoints. Scoped array
leases protect ByRef element addresses and For Each storage. See GridCraft's
`docs/vba-io-variant-arrays.md` for exact numeric, file, coercion and COM limitations.
`encoding_rs` 0.8.42 is `(Apache-2.0 OR MIT) AND BSD-3-Clause`; retain its notices.

### v18 UserForms

Capability 13/checkpoint 9 add host-owned read-only Controls/Pages collections, indexed access, enumeration, Parent and persisted references. The matching GridCraft supports hierarchical text Frame/MultiPage/Page. Binary containers/FRX, runtime collection mutation and full MSForms remain open. Restart with matching binaries.

### v19 binary UserForms

Matching GridCraft and interpreter use UserForms capability 14, runtime schema 9,
debugger 1. Native discovery accepts bounded Frame/MultiPage/Page child storages,
TabStrip page selection and PageID order. `macros/importForm {source,frx}` imports
a new class and all original designer streams from an explicit UTF-8 FRM plus
base64 CFB-backed FRX. It neither reads a referenced path nor executes the macro.
Only one OleObjectBlob and a CFB at its hex offset or within a 64-byte opaque client
prefix are accepted. The envelope is experimental; other FRX resources and binary
editing/export remain unsupported. Existing names and malformed trees are refused.
Run `cargo run --example native_containers -- OUTPUT_DIRECTORY` for an original
synthetic pair; no Office-authored fixture or assets are included. Nonzero promoted
site depths, images, custom ActiveX tables, scrolling/zoom and full MSForms/VBA
compatibility remain outside this increment.

## v20 live debugger expressions

The matching GridCraft editor adds pure Watches, conditional breakpoints (`condition`,
`hitCount`, `enabled`) and explicit Immediate commands while paused. The live stack and
ByRef aliases are retained. `host/debug` snapshots have version 2; `inspect` refreshes
Watches for a selected actual frame index, while `immediate` accepts one query (`? n`),
assignment, procedure call or Debug.Print statement. Automatic evaluation does not invoke
properties, user code or host/COM/ADO accessors. Limits: 64 expressions, 1,024 bytes per
line, 32 levels/256 nodes in pure evaluation, 100,000 additional steps per Immediate
operation. The last 32 commands/log entries are retained by the host. CPU pause,
break-on-error fault-frame inspection, Set Next Statement and full VBE parity remain open.

Use `cargo +1.95.0 test --locked` and the matching GridCraft integration tests. Protocol
capabilities: debugger **2**, UserForms **14**, runtime checkpoint **9**.

## v21 execution controls

Debugger capability/snapshot version 3 adds bounded host/debugPoll CPU checkpoints,
breakOnError none/unhandled/all (default unhandled), before-unwind fault frames, explicit
retry and Set Next Statement within the top frame's active lexical block. A relocation
renews the pause without executing its target. CPU checkpoints inside a loop continuation
do not permit relocation. Cross-block/procedure jumps and interrupting blocking native
calls remain outside this subset. See the matching GridCraft docs/vba-debugger.md.

## v22 editor metadata and stored-value inspection

macros/modules adds parsed symbolsVersion 1, signatures, scopes, source lines where known
and truncation flags (1,024 symbols/module, 2,048/project). It never executes code or loads
external references. Debugger/snapshot 4 adds previewDepth 0–4 and stored child nodes for
arrays, records, project classes, Collection and Dictionary; 256 children per snapshot,
32 per node, cycle/borrow/truncation diagnostics. Properties and external objects remain
shallow. The matching GridCraft editor provides contextual completion and a project symbol
browser. UserForms 14 and runtime checkpoint 9 are unchanged.

## v26 numeric language increment (2026-11-27)

CDec now creates a checked 96-bit Decimal Variant subtype. LongLong/LongPtr and
CLngLng/CLngPtr preserve signed 64-bit values on 64-bit builds, including arrays,
ByRef, UDT fields and checkpoints. Runtime checkpoint 11 requires matching host
binaries; restart both processes. See GridCraft docs/vba-language-v26.md for
exact operator, binary I/O, host-cell and COM/ADO limits. This is not full VBA.

Pinned arithmetic dependency rust_decimal 1.39.0 is MIT (MSRV 1.67.1), default
features off, std only. arrayvec 0.7.8 and num-traits 0.2.19 are MIT/Apache-2.0;
MIT notices for these packages are retained under licenses/. No Office runtime
or assets are included.

## v27 Single language increment (2026-11-27)

Single/CSng and decimal ! literals now have finite IEEE binary32 storage, checked
conversions/operations, four-byte Binary I/O and bit-preserving checkpoints. Typed
arrays, UDT fields and ByRef retain the type. Runtime checkpoint 12 requires the
matching host; restart both programs. No new dependency. See GridCraft
docs/vba-language-v27.md for precise contracts and limitations. This increment
does not expand the Excel object model or complete VBA conformance.

## v29 Excel objects and static type characters

The matching GridCraft host exposes bounded Find/Sort/AutoFilter/clipboard,
structural/dimension operations, Areas, workbook/sheet lifecycle and formula
functions. Declaration/use-site type characters check the resolved declaration;
they do not perform a conversion such as CSng. Typed constants and DefType are
supported within the documented subset. Runtime checkpoint 13 preserves multi-area
handles and Find state. See the release contract in the accompanying GridCraft
source package, docs/vba-objects-language-v29.md. Native Windows execution and
real Excel workbook acceptance remain unverified for this increment.

## v30 document events

Cancelable BeforeSave/BeforeClose run before file capture/close. Pending sibling
events are isolated from handler-local event suppression. Multi-area Change
targets preserve cut unions. Requires the matching documentEvents 2 host.


## Current integration

See the [integration draft](https://github.com/storytold/gridcraft/pull/5892) for the supported subset, test evidence and remaining work.
Earlier installation instructions and numbered sections above describe historical releases.
