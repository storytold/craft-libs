# craft-udf

Optical disc images, written from a tree of files and listed back:

- **UDF 1.02 with an ISO 9660 bridge**: the file system of DVD-Video discs and of most DVD-ROMs.
  Both file systems describe the same files at the same sectors.
- **UDF 2.50 with a metadata partition**: the file system of Blu-ray discs.

Clean room: written from the public specifications below; no other implementation was read. Ported
from DiscCraft's `disccraft-udf` (same author, MIT OR Apache-2.0). No dependencies beyond `std` and
`chrono` (the descriptors' timestamps), no `unsafe`.

| Document | Edition | Used for |
|---|---|---|
| ECMA-167, Volume and File Structure for Write-Once and Rewritable Media using Non-Sequential Recording | 3rd edition, June 1997 | descriptor tags and their CRC, the volume recognition sequence, anchor and volume descriptors, partition maps, file set descriptor, file identifier descriptors, file entries and extended file entries, allocation descriptors |
| OSTA Universal Disk Format Specification | revision 1.02 (August 1996) and 2.50 (April 2003) | OSTA CS0 names and dstrings, entity identifiers and their suffixes, the logical volume information and integrity descriptors, unique IDs, the metadata partition (2.50 §2.2.10) |
| ECMA-119, Volume and File Structure of CDROM for Information Interchange | 4th edition, June 2019 | primary volume descriptor, path tables, directory records, interchange level 1 identifiers (§7.5: SEPARATOR 1 is recorded also when the extension is empty) |
| ECMA-267, 120 mm DVD – Read-Only Disk | 3rd edition, April 2001 | the 16-sector ECC block a DVD-Video backup file must not share with the file it backs up |

## Writing

```rust
use craft_udf::{ImageFile, Source, WriteOptions};

let files = vec![
    ImageFile::new("BDMV/index.bdmv", Source::Path("index.bdmv".into())),
    ImageFile::new("BDMV/STREAM/00001.m2ts", Source::Path("00001.m2ts".into())),
];
let mut options = WriteOptions::new("MY MOVIE");
options.unix_time = 1_700_000_000;
let mut out = std::io::BufWriter::new(std::fs::File::create_new("movie.iso")?);
let report = craft_udf::write_udf250(&mut out, &files, &["BDMV/AUXDATA".into()], &options)?;
```

A DVD-Video image puts `VIDEO_TS` first, in DVD-Video order, with a 16-sector gap before each
backup; anything else in the tree follows it and leaves the video where it is:

```rust
let video = craft_udf::dvd::video_ts(vec![("VIDEO_TS.IFO".into(), Source::Path(ifo)), /* ... */], &[]);
let report = craft_udf::write_bridge(&mut out, Some(&video), &extras, &options)?;
// report.first_file_sector: where VIDEO_TS.IFO starts, for the navigation files' sector offsets.
```

- The writers stream: the image is written front to back into any `Write`, a source file at a time
  in 1 MiB chunks, so an image larger than memory needs only a buffered file. A source that changes
  size after the layout took its size stops the image (`Error::SourceChanged`), and
  `WriteOptions::cancel` stops it from another thread (`Error::Cancelled`).
- Every timestamp is `WriteOptions::unix_time`: the same files and options give the same bytes.
- `WriteOptions::implementation_id` names the writing program in the UDF descriptors (UDF
  2.1.5.2) and, without its leading `*`, in the ISO 9660 application identifier.
- UDF keeps names as they are: Latin-1 in one byte a character, anything else in two (UTF-16). ISO
  9660 gets interchange level 1 names (eight and three upper-case letters, digits and `_`), made
  unique in each directory with a number. The ISO 9660 volume identifier is
  `WriteOptions::iso_label`, or the label in those characters.
- A `FirstDir` puts one directory's files first on the disc, in the order given, with the gaps
  asked for (`dvd::video_ts` builds DVD-Video's). Both file systems name its files with level 1
  names.

### Layout

| | Bridge (UDF 1.02 + ISO 9660) | UDF 2.50 |
|---|---|---|
| Volume recognition | `BEA01`, `NSR02`, `TEA01` at 18 to 20, after the ISO 9660 descriptors at 16 and 17 | `BEA01`, `NSR03`, `TEA01` at 16 to 18 |
| Volume descriptor sequences | 32 and 48 (16 sectors each) | 32 and 48 (6 sectors each) |
| Integrity sequence | 64 | 64 |
| Anchors | 256 and the last sector | 256 and the last sector |
| Partition | from 261 (or after the first directory's ISO 9660 records), one type 1 partition map | from 512, a type 1 map and a metadata partition map; the metadata and its mirror from block 32, in allocation units of 32 blocks |
| Data | the first directory's files, then the rest of the tree breadth-first | the files breadth-first, each directory's entries by name |

An ISO 9660 root directory or path table longer than its one sector moves behind the tree, so the
first directory's files stay where they are however large the tree is.

### Limits the formats set

| | Bridge | UDF 2.50 |
|---|---|---|
| Name | 254 Latin-1 or 127 other characters; not empty, `.`, `..`, or with `\` or NUL | the same |
| Depth | 7 directories below the root (ISO 9660's eight levels) | none |
| File size | under 4 GiB (one ISO 9660 extent) | 100 extents of nearly 1 GiB |
| Directories, files | 60 000 each (16-bit path table numbers) | about 500 000 together: the metadata is one extent of at most 1 GiB, a block for each file entry |

## Reading

```rust
let mut image = std::fs::File::open("disc.iso")?;
for entry in craft_udf::list_udf(&mut image)? {
    println!("{} {} {:?}", entry.path, entry.size, entry.first_sector());
}
let iso = craft_udf::list_iso9660(&mut image)?;
```

`list_udf` and `list_iso9660` take any `Read + Seek` and return every file and directory, sorted
by path, with where its bytes are: runs of sectors (`Data::Extents`), or for UDF the bytes embedded
in the file entry (`Data::Embedded`). They read images from anywhere:

- every offset, length and count from the image is checked against the image's size and the
  partition's before it is used, with checked arithmetic; every extent listed lies in the image,
  and a UDF entry's extents or embedded bytes cover its size;
- every UDF descriptor's tag checksum and CRC are checked;
- a directory is read once however many identifiers name it, and the walk is a loop with an
  explicit stack, not recursion;
- `ReadLimits` bounds what one listing reads and keeps (`list_udf_with`, `list_iso9660_with`): the
  entries (1 000 000), the depth (255), the bytes of directories and embedded file data read and of
  paths listed, in all, a second pass through a metadata mirror included (256 MiB), and the extents
  listed in all (4 000 000). A metadata partition's runs are looked up by binary search, so a file
  cut into many extents costs no more than its extents.

Names are decoded (OSTA CS0 for UDF, the recorded bytes for ISO 9660, without the version and a
trailing full stop) and made safe as path components: `/`, `\` and NUL become `_`, and an empty,
`.` or `..` name becomes `_`.

What the reader reads:

- UDF 1.02 to 2.50: the anchor at sector 256, the last sector N or N - 256 (ECMA-167 3/8.4.2.1);
  the main volume descriptor sequence, or the reserve one when the main one is damaged or names a
  partition it has no descriptor for; the prevailing descriptors, those with the highest sequence
  number (3/8.4.3); type 1 and metadata partition maps, through the metadata file, with unrecorded
  ranges in it allowed, or through its mirror when the metadata file's entry or what the metadata
  holds is damaged or cannot be read; file entries and extended file entries with short, long or
  embedded allocation descriptors. When the reserve sequence or the mirror fails as well, the
  error is its read failure or exceeded limit, or else the main copy's error.
- ISO 9660: the primary volume descriptor's hierarchy, data after an extent's extended attribute
  record, and multi-extent files, whose records must carry the same identifier.

What it does not read, with `Error::Unsupported`: virtual and sparable partitions (CD-R/RW and
DVD±R packet writing), allocation descriptors continued in another extent, unrecorded or
unallocated extents of a file, extended allocation descriptors, logical blocks other than 2048
bytes (UDF and ISO 9660), ISO 9660 files recorded in interleaved mode, and ISO 9660 extents on
another volume of a volume set. It lists neither symbolic links nor other special files, nor
Joliet, Rock Ridge or El Torito records.

## Tests

`tests/it`: trees written and listed back through both file systems with their bytes intact
(names in Latin-1 and beyond it, empty files, nested and empty directories, level 1 name
collisions); DVD-Video order, backup gaps and layer-break gaps, and the video staying where it is
with content beside it; a root directory and path tables that move behind the tree; every volume
descriptor's tag, location and CRC, checked with a CRC written apart from the crate's; each volume
descriptor's own sequence number, the reserve sequence equivalent to the main one; every file
identifier's tag location in the partition; every directory's identifiers in name order; no parent
in a UDF 2.50 file entry; the integrity descriptor's counts; the metadata partition and its mirror;
refusals of trees the file systems cannot hold and of sources that change size; a hostile-input
sweep through `craft_testkit::hostile::hammer` over the sectors that hold the file systems (with
descriptor checksums and CRCs recomputed after the damage, so damaged values reach the reader),
images cut at every sector, a directory naming its ancestor, and the reader's limits; and images
patched as other writers or damage could leave them (`reader`): an anchor at N - 256, a main
sequence without its partition descriptor, a prevailing partition descriptor, metadata read from its
mirror when damage leaves it invalid, unsupported or unreadable (sharing the listing's budget), a
second copy's read failure reported over the main copy's damage, an unrecorded range in the
metadata file, an extent past the image's end, an entry shorter than its size, ISO 9660 extended
attribute records, interleaving, volume sets and multi-extent identifiers. `src/tests.rs`: files longer than one
allocation descriptor holds, with a small extent size, read back whole from both writers.
