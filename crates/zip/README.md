# craft-zip

ZIP archives from untrusted files, read within limits and written. No `unsafe`.

The [`zip`](https://crates.io/crates/zip) crate does the decoding. This crate is what every
reader of a ZIP-based format (OOXML, OpenDocument, EPUB, IDML, design-tool archives) otherwise
writes again around it. Written from the ZIP specification (PKWARE APPNOTE.TXT).

Every limit is the caller's number: the crate has no defaults. Entry-name rules (which names
are safe, which spellings are one part) stay with the format that knows them.

## Reading

```rust
use craft_zip::{Archive, Compression, Limits, Writer};

# let mut w = Writer::new();
# w.add("mimetype", b"application/epub+zip", Compression::Stored)?;
# w.add("content.xml", b"<a/>", Compression::Deflated)?;
# let bytes = w.finish()?;
let mut zip = Archive::open(&bytes, Limits { max_entries: 20_000, max_total_bytes: 512 << 20 })?;
if zip.has_duplicate_names() {
    // Two entries share a name; a format that must not guess which is real refuses here.
}
let part = zip.read("content.xml", 64 << 20)?;       // Ok(None) when there is no such entry
assert_eq!(part.as_deref(), Some(&b"<a/>"[..]));
assert_eq!(zip.budget().used(), 4);
# Ok::<(), craft_zip::Error>(())
```

- `Archive::open` runs `check_entry_count` first. `zip` reserves room for, and parses, as many
  central directory headers as the end record declares before its caller can count them, and a
  ZIP64 end record can declare millions. The check finds the end records the way `zip` does and
  refuses on the raw bytes.
- `Archive::read` refuses an entry that declares more than `max`, that expands past what it
  declares, or that does not fit in what is left of `max_total_bytes`. At most 64 KiB is
  reserved before bytes arrive, whatever the entry declares. Only a read that succeeds is
  charged.
- `has_duplicate_names`: `zip` keeps one entry per name, so a central directory with more
  headers than `zip` has entries repeats a name.
- `read_head(name, n)` reads the first `n` bytes only (a signature), charged to the total.
- `compressed_size` with `declared_size` gives the compression ratio an entry claims, for a
  format that limits it.
- A clone shares the directory and the bytes and keeps its own count, for reading behind `&self`.
- `budget_mut` is for a caller with its own charging rule (charging a failed read, say).
- `Error::is_limit` tells a limit from a broken archive.

## Writing

`Writer::add(name, data, Compression::Stored | Deflated | Level(n))`, then `finish()`. Entries
keep their order (a stored `mimetype` goes first by being added first). Every entry has the same
1980 timestamp, so equal input gives equal bytes. An entry of 2 GiB or more is written in the
ZIP64 form. A repeated name is an error. `Writer::to_writer(destination)` writes to a seekable
destination, which gets no more calls once one has failed.

## Strict preflight

`preflight::preflight(bytes, limits)` checks the whole structure on the raw bytes without
allocating: exactly one end record may span the end of the file, the ZIP64 pair must agree with
it, the directory must sit exactly before the end records and be filled exactly by its entries,
single disk only, with limits on entries, directory bytes and name length. It is stricter than
`zip` (it refuses archives with data before them and archives with two plausible end records),
so `Archive::open` does not run it: a caller that wants nothing ambiguous to reach a ZIP reader
calls it first.

`preflight::read_entry(reader, declared, max, &mut budget)` is the bounded read on any
`std::io::Read`; `Budget` is a named limit with a running total.

## Where it came from

`preflight`, `read_entry` and `Budget`: the ZIP half of the craft-archive proposal (#126, #129).
`check_entry_count`: craft-opc's `guard`. Duplicate detection: craft-penpot's rule, made exact
by walking the directory. The writer: craft-opc's `ZipOut`.

## Seekable indexing

`MetadataReader::new(reader, metadata_bytes)` wraps a `Read + Seek` source without loading its
payload into memory. During ZIP indexing it admits reads only from the last `metadata_bytes`
bytes and charges repeated reads against twice that number. Call `Indexing::finish` on the
returned handle after the ZIP index has been parsed to permit normal streaming payload reads.
The caller must still enforce entry-count, declared-size and overlap limits: the wrapper only
bounds metadata reads and does not validate the archive.

## Checking a whole archive

`SeekableArchive::verify(max_total_bytes, progress)` is for a caller that installs or replaces something
from an archive and must not start on a damaged one. It checks every entry, also those the caller would
pass over: the local headers agree with the central directory, no two entries share a name or overlap,
and each entry unpacks to the length and CRC-32 it declares. The DEFLATE stream of an entry must end exactly
where its declared compressed data ends, which reading the entry does not check. An empty entry marked as
deflated can also have no compressed data at all. A streamed entry must have its data
descriptor, and its values must agree with the central directory; it can have the signature or not, and
lengths of four or eight bytes. An entry that cannot be checked (encrypted, or a compression method this
crate does not decode) refuses the archive too. Nothing unpacked is kept.

`SeekableArchive::verify_into(max_total_bytes, &mut sink)` makes the same check and hands the unpacked entries
to a `VerifySink` on the way. An installer that verifies first and then reads unpacks its files twice; with a
sink it unpacks them once. The sink says for each entry whether it wants the bytes, and gets them in blocks of
at most 64 KiB. Entries that it does not want are checked all the same.

```rust
use craft_zip::{Error, OfferedEntry, SeekableArchive, SeekableLimits, VerifySink};
# use craft_zip::{Compression, Writer};

/// Collects the color tables of a pack. An installer would write them to a staging folder.
#[derive(Default)]
struct Tables(Vec<(String, Vec<u8>)>);

impl VerifySink for Tables {
    type Error = Error; // Any type that is `From<craft_zip::Error>`.

    fn begin(&mut self, entry: &OfferedEntry<'_>) -> Result<bool, Error> {
        let wanted = !entry.is_dir && entry.name.ends_with(".cube");
        if wanted {
            self.0.push((entry.name.to_owned(), Vec::new()));
        }
        Ok(wanted)
    }

    fn block(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if let Some((_, data)) = self.0.last_mut() {
            data.extend_from_slice(bytes);
        }
        Ok(())
    }

    fn end(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

# let mut w = Writer::new();
# w.add("look.cube", b"LUT_3D_SIZE 2", Compression::Deflated)?;
# w.add("look.jpg", b"a picture", Compression::Stored)?;
# let file = std::io::Cursor::new(w.finish()?);
let limits = SeekableLimits { max_entries: 1_000, max_metadata_bytes: 1 << 20, max_total_bytes: 1 << 30 };
let mut tables = Tables::default();
SeekableArchive::open(file, limits)?.verify_into(1 << 30, &mut tables)?;
// Every entry has passed, so the tables can be used now and not earlier.
assert_eq!(tables.0, [("look.cube".to_owned(), b"LUT_3D_SIZE 2".to_vec())]);
# Ok::<(), Error>(())
```

Use nothing that the sink has taken before `verify_into` has returned `Ok`, because a later entry can still
refuse the archive. An error that the sink returns ends the pass. Entries with an unsafe name are checked but
never offered. Two names that are stored differently but decode to the same text refuse the archive in
`verify_into` only. The bytes are limited by `max_total_bytes` and are not charged to `budget`.

`verify` refuses a descriptor whose end is not certain, so some archives that other readers open do not pass.
This concerns a streamed entry that unpacks to nothing and has no ZIP64 field in its local header. Its
descriptor with lengths of four bytes is also the start of the one with eight, so it must have four, and the
next header must follow at once. Padding, a signature block or lengths of eight bytes there refuse the
archive, whatever the bytes are. Opening and reading an archive without `verify` has no such rule.

All of this holds for `verify_into` too.

`progress` can stop the check, and a sink has a method of that name. Before its first call, the check reads each local header and searches all
bytes that belong to no entry for local headers the directory does not list. That work follows the length
of the file, not `max_total_bytes`: limit the length of a file from outside before opening it.

## Lenient reading (feature `lenient`)

`craft_zip::lenient` reads an archive from its raw bytes without the `zip` crate, for inspectors
(Craft Anything) that must list and describe damaged, prepended, split or oddly encoded archives
instead of refusing them. Only the central directory is trusted for the listing; entry reads are
bounded, checked against the declared size and CRC-32, and decode stored and DEFLATE entries, plus
bzip2 (`lenient-bzip2`), ZIP LZMA and XZ (`lenient-lzma`) and Zstandard (`lenient-zstd`).
`lenient::file::read_named_entry` reads one entry from a seekable file without loading the
archive. With `serde`, the listing types are `Serialize`.

Entry reads compare the local header's decoded, slash-normalized name, compression method and
encryption bit with the central entry before exposing compressed bytes or decoding them. This
also applies when CRC verification is explicitly disabled. The comparison preserves the existing
UTF-8/CP437 fallback and slash normalization; it is not a raw-byte filename equality check. A
validated central Unicode Path extra field can still supply the displayed name when the local
header retains the original name, including when that extra field appears only in the directory.
The fields follow [PKWARE APPNOTE 6.3.10](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT),
sections 4.3.7, 4.3.12, 4.4.4, 4.4.5 and 4.6.9.

### Source migration for local-header validation

`lenient::ZipEntry` retains the pre-alias decoded name in `header_name` only when a Unicode Path
field changes it. `parse` fills this automatically. A caller constructing a `ZipEntry` directly
must add `header_name: None` when `name` is also the decoded header name, or provide the original
decoded, slash-normalized name when `name` is a Unicode Path alias. Serialized listings omit this
metadata and keep their existing shape.

Adding the public field changes Rust struct literals and requires consumer action. Under the
[versioning policy](../../docs/versioning.md), this belongs in a minor release rather than a
compatible patch release. The known downstream constructor in Craft Anything's
`crates/formats/tests/zip_decoded_size.rs` must be adapted when its shared-library revision moves;
its separate `zip_legacy_tests.rs` defines its own test-only type. Existing commit pins are unchanged.
