# craft-font-marks

Reads what the user keeps about their font library (collections, tags, favorites, library folders and smart filters) so that every Craft app can show it, and matches it to the installed fonts. It never writes the data.

## Reading

`LibraryReader::open()` reads `config.toml` in `library_dir()`: the `library` folder in the folder that `FONTCRAFT_CONFIG_DIR` names, else in the owning app's data folder. `LibraryReader::open_at(dir)` reads another folder.

Opening never fails. `Library::state` says why the data is empty or incomplete:

| State | The file | The data |
|---|---|---|
| `Loaded` | was read, or is blank or damaged and its backup was read | all of it |
| `Partial` | has values that can't be read | the rest; a list with a damaged entry is empty |
| `NoFolder` | has no folder on this platform or in this profile | empty |
| `Missing` | isn't there | empty |
| `Damaged` | isn't valid TOML and has no good backup | empty |
| `TooLarge` | is over 16 MiB | empty |
| `Newer` | was written by a newer version | empty |
| `Unreadable` | can't be opened | empty |

Keys this build doesn't know are ignored. A smart-filter rule it doesn't know keeps its name (`Field::Other`, `Op::Other`).

The reader does not write, lock, move aside or repair the file, and it creates no folder.

`LibraryReader::refresh()` looks for a change. It rereads the library when the file's metadata changes or when the backup's metadata changes while the file is blank or damaged. A file that couldn't be opened (`Unreadable`) is tried again on every refresh, even when its metadata is unchanged.

## Matching

The data names a face by `FaceId`, a hash of the face's table directory, named instance and PostScript name. The same font in two folders has one id, and another version of it has another.

`FaceIndex::update(&catalog)` computes the ids of a `craft_font_catalog::Catalog`'s faces. The first call reads the table directory and `name` table of every font file, so run it on a background thread. Later calls rebuild the index when the catalog changes or a previously unavailable, replaced or unreadable file can be opened and matches the catalog's scan. A file that opens but keeps failing while it is read is tried less and less often, at least once in 1024 calls.

`FaceIndex::resolve(&members)` gives the installed faces and their families in the user's order, and the ids it doesn't find in `ResolvedMembers::missing`. A missing id can still be an installed font: one whose file couldn't be read, or has changed since the catalog's scan. A font that is only in a library folder is missing until the catalog scans that folder (`Catalog::set_app_dirs`).

`MarksIndex` answers the other question: which collections and tags a face is in, and whether it is a favorite.

## Compatibility

The types keep the names and the stored form of the app that writes the data, so that app can use them for its own store. The stored form includes British spellings (`colour`, `favourites`). `FaceId`s are stored in users' files, so how `Sfnt::face_id` makes them can't change.
