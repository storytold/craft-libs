# craft-ole-object

The file inside an embedded OLE object. A document keeps such an object as a compound file, for
example `word/embeddings/oleObject1.bin` in a `.docx`. `read` takes those bytes and says what they
hold:

```rust
match craft_ole_object::read(&storage)? {
    // The storage is the document itself: save `storage` with this extension.
    Embedded::Office(program) => save(program.extension(), &storage),
    // Any other file, wrapped by the Windows packager with its name.
    Embedded::Packaged(file) => save_as(&file.label, &file.source_path, &file.bytes),
    _ => {}
}
```

- **Untrusted input.** A packaged file comes out at the length its stream gives for it, or as an
  `Error` when the stream ends before that. It is never larger than its storage. That length is
  trusted: a wrong one that fits in the stream gives a file that is cut short, or that has other data
  at its end. The size at the start of the stream is not compared with the rest.
- **An Office document is told by its main stream's name.** A damaged document is still given: it is
  the author's file, and its program may be able to repair it. A Microsoft Graph chart has Excel's
  stream name but not its version number, and is `Unknown`.
- **Names are not made safe.** They can hold folders, reserved or invisible characters, or a
  caption in place of a name, and the source path can hold the author's user name. The app decides
  what is safe to show and to save under.
- The UTF-16 names are used only when the stream has all of them in full, and each one only when it
  is not empty. Otherwise the name is the first copy, which can have lost characters: it is in the
  author's Windows code page, which the stream doesn't name, and is read as Windows-1252. Invalid
  UTF-16 becomes U+FFFD.

Not read: objects that keep their data in other streams (`Package`, `CONTENTS`), Microsoft Graph
charts, packages whose two markers are not 2 and 3, and the preview picture.

Linked files are untested. No sample shows which markers they have, so one may be refused or may
come out as an empty file.

## Where the layout comes from

| Part | Source |
|---|---|
| The storage | `craft-cfb` ([MS-CFB]) |
| `WordDocument`, `Workbook`, `PowerPoint Document` | [MS-DOC] §2.1.1, [MS-XLS] §2.1.7.20, [MS-PPT] §2.1.2 |
| A Microsoft Graph chart's `Workbook` and its version | [MS-OGRAPH] §2.1.7.3 and §2.4.13, [MS-XLS] §2.4.21 |
| `Book` (Excel 5.0 and 95) | The National Archives' format registry, PRONOM fmt/59 |
| `\1Ole10Native`: a size, then the data | [MS-OLEDS] §2.3.6 |
| What the packager puts in the data | Not in a Microsoft specification. [`clean-room/`](clean-room/README.md) gives the layout, the one Word 16 object it was checked against, and what is not known |
