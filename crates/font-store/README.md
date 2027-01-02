# craft-font-store

The suite's font store: the font indexes of every source, exact lookup of a missing font, verified installs into the one folder every app's font catalog reads ([`craft-font-catalog`](../font-catalog/README.md)'s `font_store_dir`), and, per family at the user's request, copies in the OS user font folder so that every other program can use it.

The indexes are [storytold/craft-font-index](https://github.com/storytold/craft-font-index) (format 1.x), designed by @kntrttm for photocraft#1135 and #2453. Every font file and licence in an index has a size and a sha256, and only families under a licence that allows redistribution are listed: OFL, Apache 2.0 and the Ubuntu Font Licence, and from format 1.3 also MIT, CC0, CC-BY, Bitstream Vera and DejaVu (`LICENSES`). A built-in source may list others its curators accepted; their value is kept as written. A user's or a host's index only lists `LICENSES`; a family under another is left out with a warning.

## Sources

| Source | ID | Curated | Fonts come from |
|---|---|---|---|
| Google Fonts | `google/fonts` | yes | [google/fonts](https://github.com/google/fonts) at the commit the index records |
| Noto | `notofonts` | yes | [notofonts](https://github.com/notofonts) repositories at the commits and release tags the index records (the full CJK fonts from noto-cjk, and script families, widths and UI variants Google Fonts lacks) |
| Craft Fonts | `artcraft-fonts` | yes | the font files' own repositories and release archives, as listed by [craft-font-mirror](https://github.com/storytold/craft-font-mirror) at the commit the index records; its URL templates try the Craft Fonts file service (`fonts.artcraft.build`, by sha256) first, then jsDelivr, then raw GitHub |
| An index the user adds | `user:<host>/<id>` | never | wherever its URL templates point (https only) |
| An index the build's host gives | `host:<id>` | never | wherever its URL templates point (https only) |
| A family an app makes | `own:<app>` | not in an index | bytes the app gives (see Fonts an app makes) |

The built-in sources are the indexes `sources.json` lists. `PINNED_INDEX` names a commit of the index repository and the sha256 of its `sources.json`; each index must have the size and sha256 `sources.json` gives it.

A source the user adds is an index file at an https URL (`.json` or `.json.gz`). It is checked by the same rules as a built-in one, but:

- it is never curated, whatever its file says, so the interface can mark its families "not curated";
- its ID is prefixed with `user:<host>/`, so it can't stand in for a built-in source;
- the sha256 of the file first fetched is kept, and a different file later shows as `FontSource::changed`;
- only an app's own interface can add one (`add_user_source`), change its address (`replace_user_source`) or remove it (`remove_user_source`); an agent gets `Error::NotAllowed`;
- `is_source_address(url)` checks whether an already trimmed address can be added. The add and replace calls trim the new address first;
- adding a listed address or replacing an address with one another source has returns `Error::SourceListed`. Two addresses are the same when they send the same request (`same_source_address(a, b)`), so one that differs only in its `#fragment` is already listed;
- after checking the caller and any new address, adding, changing and removing a source return `Error::Io` if `settings.json` can't be read and leave the file as it is;
- replacing a listed address with itself after trimming the new address changes nothing and returns `Ok(())`. An exact match for an unlisted address returns `Error::SourceNotListed`. A different spelling of the same request, such as a different `#fragment`, is accepted for a listed address and treated as a newly added source. The old `last_sha256` is dropped;
- replacing or removing a source removes its cached index file. If the file can't be removed, the call returns `Error::Io` and the list stays as it was;
- adding one more than the list holds (64) returns `Error::TooManySources`.

A source the build's host gives is for a build that has no font store folder of its own, a web build in a browser tab or a headless engine on a server, whose host page or service has the fonts its users' documents need ([RFC-0034](https://github.com/storytold/craft-libs/issues/2331)). `Index::from_host_bytes(bytes, id)` reads it (JSON or gzipped JSON) by the rules a user's source is read by, with one exception, and:

- `id` is the host's own name for the index: 1 to 64 of `[A-Za-z0-9._-]`, not starting with `.`; anything else is `IndexError::Invalid`;
- its source ID is `host:<id>`, never the ID its file declares, so it can't stand in for a built-in or a `user:` source;
- it is never curated, whatever its file says;
- after the whole index has passed the rules below, a file whose path ends in `.ttc` or `.otc`, ignoring case, is left out with a warning naming the first three by file name and counting the rest, and a family with no other file with it, since `verify_face` refuses every collection (the check is of the name: a single-face font named `.ttc` or `.otc` is left out too, and a collection named `.ttf` is refused when it is fetched); a user's source keeps them;
- an index with an `http` URL template, an unsafe path, a bad sha256 or any other entry the rules refuse is refused whole and adds nothing (a family under a licence that doesn't allow redistribution is not an error: it is left out with a warning, as in a user's source). A list of indexes is all or nothing as RFC-0034 §1.3 says: the build refuses the whole list when one is refused, so the caller reads each with `from_host_bytes` and stops at the first error.

An index may list a single file, so a host that hands over one face at a time needs no catalogue. The build lists the families at once and fetches a face only when type in a document uses it, from the URLs `index.file_urls(family, file)` gives, then checks it with `verify_face` (see Verifying a fetched file). Each host index needs an `id` of its own, since the ID is the source's; two indexes given the same one are one source: `Index::merge` keeps the first and records a `SourceProblem` for the second. `Index::merge` keeps same-named families of different sources apart (a family of the same name in a built-in source and a host's index are two families): look one up by source with `family_from`, or take them all with `families_named` and `Family::face` (or `Index::find_face`, which takes the first source that has the style) on the family you mean, rather than assuming one family per name.

## Network access

| Rule | How |
|---|---|
| Off until the user turns it on | `FontStore::network()` is `Network::Off` until `enable_network()`. The setting is `settings.json` in the store folder, so it holds for every app. A host may give its own default for a user who hasn't chosen (`FontStore::with_default_network`); it is never saved, and the user's `enable_network()` or `disable_network()` beats it. A `settings.json` that exists but can't be read, is too large or doesn't parse reads as `Network::Off`, whatever the host's default, and the next saved setting starts from that. |
| Only the user turns it on | `FontStore::for_user` is for the app's own interface; call `enable_network()` from a setting or from the user's Install click. `FontStore::for_agent` (MCP, CLI, scripting) gets `Error::NotAllowed`. An agent can install while the user has the network on. |
| No requests at startup | Nothing in the crate makes a request on its own. Only `fetch_indexes` and the installs do, and they return `Error::NetworkOff` without one while the network is off. |
| Optional preview service | Off unless set: craft-libs has no default address. `CRAFT_FONT_PREVIEW_URL`, else the `preview_service` field of `settings.json` (`FontStore::set_preview_service`, user only, `Error::NotAllowed` for an agent), else the host's default (`FontStore::with_default_preview_service`), which is never saved, so clearing the setting brings it back and other apps sharing the store don't see it. `FontStore::preview_service()` returns the one in effect and `preview_service_source()` says whether it is `Env`, `Saved`, `Default` or `None`; the variable's name is `PREVIEW_SERVICE_ENV`. A `settings.json` that exists but can't be read or parsed means no saved service and no host default. Installs and `legal_text` try the service's mirror only for curated families (the built-in sources, `Family::is_curated`), so the hashes of files from sources the user added are never sent to it. https only; http is accepted only for the addresses `127.0.0.1` and `::1`, never for a host name, which a resolver can point off the machine. A trailing slash is dropped. Example: `CRAFT_FONT_PREVIEW_URL=https://fonts.example.com`. |
| Previews setting | `previews` in `settings.json`, on by default: `FontStore::previews_enabled()`, `set_previews_enabled(bool)` (user only, `Error::NotAllowed` for an agent). The app fetches previews from a set service only while it is on; installs ignore it. |
| Preview client | `preview`: subset keys and URLs (`PreviewKey`, `Codepoints`, `SampleHash`), the disk cache (`DiskCache`, least recently used out past 50 MB) and the pool that fetches and decodes WOFF2 subsets on threads of its own (`Previews`). The pool reads the service, the previews setting, the client and the cache folder through `PreviewStore`, which the font manager's `Installer` builds on. It requests nothing without a service or with previews off; cached subsets still load. |
| Web font decoding | `decode_woff` and `decode_woff2` convert web font bytes to OpenType data; `decode_woff2_bounded` takes the size limit from the caller. All three functions are available on native and wasm32 targets. |
| Craft apps only setting | `craft_apps_only` in `settings.json`, off by default: `FontStore::craft_apps_only()`, `set_craft_apps_only(bool)` (user only, `Error::NotAllowed` for an agent). It is the default for families with no choice of their own (`available_to_all` below): while it is off, craft-font-manager copies each family it installs into the OS user font folder. The setting only records the choice; installed families keep theirs. |
| Mirror first | With a service set, an install requests `<service>/v1/files/<sha256>` for each font file and `<service>/v1/licences/<sha256>` for a licence (when the index gives its sha256) before the index's URLs. The size and sha256 checks are the same, and a response that fails them moves on to the next URL. |
| One HTTP client | `Client`: ureq with rustls and the webpki roots, HTTPS only (plain http only to `127.0.0.1` or `::1`, following no redirects, for a preview service run locally), no cookies, `User-Agent: craft-font-store/<version>`. Timeouts: 15 s to connect, 30 s to the response headers, 10 minutes per file. |

A file's URLs come from URL templates, best first: the file's own `file_urls`, else its family's, else its source's (entry and family templates are format 1.3). A template names `{path}`, `{repo}` and `{ref}`, or `{sha256}` (format 1.3), filled with the file's sha256, so a source can list a mirror by hash first (`https://fonts.artcraft.build/v1/files/{sha256}`). Google Fonts and Noto use `https://cdn.jsdelivr.net/gh/{repo}@{ref}/{path}`, then `https://raw.githubusercontent.com/{repo}/{ref}/{path}`. The store tries the next URL after any failure: a network error, an HTTP error (jsDelivr answers 403 for files over 20 MB, such as the Noto Serif CJK fonts), or bytes that don't verify.

## The index

`Index` holds the families of one or more sources. Families are sorted by name. Two sources can have a family of the same name (Google Fonts and Noto both have `Noto Serif Myanmar`, Noto's with more styles); lookups by name prefer the first source: the built-in ones in `sources.json` order, then the user's and the host's, in the order merged.

| Call | What it does |
|---|---|
| `Index::bundled()` (feature `bundled-index`) | The pinned built-in indexes compiled in: about 2 MB gzipped, no request. |
| `FontStore::offline_indexes()` (feature `bundled-index`) | The bundled indexes and the user's sources as last fetched. |
| `FontStore::cached_indexes(&PINNED_INDEX)` | The indexes the last `fetch_indexes` saved, when its `sources.json` is the pin's and every built-in index matches it, with the user's sources. |
| `FontStore::fetch_indexes(&PINNED_INDEX, &cancel)` | Downloads `sources.json`, every gzipped index it lists and every user source, checks them and saves them. An index that fails is reported in `Index::problems()`; the others load. Needs the network on. |
| `Index::from_bytes(bytes)`, `Index::from_user_bytes(bytes, url)`, `Index::from_host_bytes(bytes, id)` | One index file, JSON or gzipped JSON. |
| `Index::merge(indexes)` | One index of several. |

Reading checks every entry: the version (a major version other than 1 is refused; unknown fields are ignored), https URL templates that name `{path}` or `{sha256}` and no placeholder in the host, https archive URLs with a relative member, safe relative paths (no empty, `.` or `..` segment, no `\`), safe and unique file names, `owner/name` repositories and refs, sha256s, sizes, weights and widths. A format 1.0 index is Google Fonts, with URLs from its `base_url` and `fallback_base_url`.

| Call | What it gives |
|---|---|
| `index.sources()`, `index.source_of(family)` | Each source's name, homepage, curated flag, commit, and families or files left out with why (a licence, or in a host's index a font collection). |
| `family.source`, `family.is_curated()` | The family's source ID, and whether that source is curated. |
| `index.file_urls(family, file)`, `index.license_urls(family)`, `index.notice_urls(family)`, `index.text_file_urls(family, file)` | The URLs to try, best first. |
| `family.license_spdx`, `family.extra_files`, `file.archive` | Format 1.3: the licence as an SPDX expression, other text files that come with the fonts (`kind` `fontlog`, `authors`), located like the licence, and the archive a file is in (`url`, `sha256`, optional `size`, `member`). A file in an archive has only the URLs of templates without `{path}`; in a host's index it needs at least one, since a host's consumers fetch by URL only. `FontStore::download_files` gets files without installing them, from their archive too. |
| `family.tags`, `family.copyright`, `family.reserved_names`, `family.notice_file`, `family.upstream` | Format 1.2: design traits, the copyright notice, the Reserved Font Names (a client that modifies a font renames it when there are any), an Apache family's `NOTICE` file and where the family is developed. Absent in a 1.1 index: empty or `None`. |
| `file.instances`, `file.list_instance` | Format 1.2: a variable font's named instances, and the position of the one a font list shows (`None`: the default instance). |
| `index.samples()`, `index.sample(script)` | Format 1.2: the default preview text of each script. When sources have one for the same script, the first source's wins. |
| `index.sample_text(family, file)` | The file's preview text: its own `sample_text`, else the sample of its `sample_script`, else of the family's `sample_script`. |

## Signed index records

The index repository publishes a signed record for each change: `index-pin.json` names a commit and the sha256 of its `sources.json`, with `issued` (Unix seconds at signing) as its serial and `reader`, the index format a client needs. Its signature envelope `index-pin.json.sig` holds raw SLH-DSA-SHA2-128s (FIPS 205) signatures over the exact bytes, verified with RustCrypto `slh-dsa`. Formats: `docs/signing.md` in storytold/craft-font-index.

| Call | What it does |
|---|---|
| `Trust::compiled()` | The compiled-in public keys (`assets/`): the CI key that signs routine records and the root key, held offline by the maintainers, that signs key lists and emergency records. |
| `trust.verify_record(bytes, sig, keys, now)` | Checks the signature, then the record: this repository, 40-hex commit, 64-hex sha256, a `reader` with major 1 and minor at most `READER_MINOR`, and `issued` at most `MAX_AHEAD` (1 day) ahead of `now`. |
| `trust.verify_key_list(bytes, sig)` | Checks a root-signed `index-keys.json`: its `serial`, `pin_floor` and the CI signers that replace the compiled-in ones. |
| `SignedIndex::accept_record`, `accept_key_list` | The rollback rules: a record needs an `issued` above the floor (the bundled record's, the key list's `pin_floor` and the accepted record's); a key list needs a higher `serial`, and drops an accepted record its signers no longer cover. |
| `FontStore::signed_index(&trust)`, `save_record`, `save_key_list` | The accepted record and key list in `indexes/`, each saved with its signature in one file (`index-pin.json.saved`, `index-keys.json.saved`) so a crash leaves the old pair or the new one, and verified again on every read; a saved file that can't be read is reported. Only a newer file replaces a saved one, under the store lock, so every app on the store folder shares them. |

A signer is a set of keys; a file is signed by it when every one of its keys has a valid signature. The required keys come from the compiled-in keys or the accepted key list, never from the envelope, so taking a signature out can't weaken the check; signatures by an unknown algorithm or key are ignored. Every failure is a `SignedError` with a reason. `SignedIndex` and `Trust` fetch nothing: the records are passed in. The store fetches them as below.

### Following the latest record

| Call | Does |
|---|---|
| `store.current_indexes(&trust)` | The built-in font list without a request: the accepted record's indexes from the cache, else the bundled ones (feature `bundled-index`), with the user's sources as last fetched. `Index::issued()` is the record's date. |
| `store.refresh_indexes(&trust, &cancel)` | The user's Refresh: asks now, and fetches the user's sources. |
| `store.update_indexes(&trust, &cancel)` | The same, but only when the last successful check is `CHECK_INTERVAL` (24 h) old; else `current_indexes`. |

Both need downloads on (`Error::NetworkOff`) and ask nothing otherwise. They ask the preview service (`<service>/v1/index-pin.json` and `.sig`, and `index-keys.json`) first, then the index repository's latest GitHub release; a record and signature that don't match are fetched once more. The first record that verifies and is newer than the one in use wins; its `sources.json` and indexes are downloaded at its commit only when the cache lacks them, checked down the sha chain, and the record is saved last. Nothing is replaced unless everything checks out. Each failure is a `SourceProblem` in `Index::problems()` with a `ProblemKind` a host words in its own language: `Unreachable` (the list in use is dated `Index::issued()`), `NotVerified`, `Rollback`, `NeedsNewerApp`, `Incomplete`. `fetch_indexes(&IndexPin)` stays for a service that mirrors one pinned commit.

## Exact matches only

| Call | Matches |
|---|---|
| `index.family(name)` | The whole family name, ignoring case, from the first source that has it. `families_named(name)` gives every source's; `family_from(source, name)` one source's. |
| `index.find_face(family, style)` | A style name (`Bold Italic`, `SemiBold`), a CSS weight (`700`) or a PostScript style (`BoldItalic`, `CondensedBold`). A variable file has every weight its `wght` axis reaches. A file of normal width is preferred. |
| `index.find_postscript(name)` | The PostScript name, case included. A name that families of different names share is `Unavailable::Ambiguous`; look it up in the document's family with `Family::face_by_postscript`. |

A family without the style asked for is `Unavailable::NoStyle`: the store never offers a nearer weight or a similar family. Substitution stays a separate choice in each app.

## Listing collection faces

`list_collection_faces(bytes)` lists the physical faces of a TTC or OTC in file order. Each entry gives its zero-based face index, readable family and style names with typographic names preferred, a flag for incomplete names, and the indicated TrueType or OpenType CFF outline format when present. The result describes the file's faces without installing them or expanding named variable instances.

The reader rejects malformed face directories and collections beyond its byte, face-count or record-work limits. Apps can use the returned index to open a selected face. The listing does not perform a structural preflight of every glyph.

## Installing

```rust
use craft_font_catalog::{Catalog, FontEnv};
use craft_font_store::{Cancel, FontStore, Index};

let store = FontStore::for_user(&FontEnv::from_process()).unwrap().with_catalog(Catalog::global().clone());
let index = store.offline_indexes();
let face = index.find_face("Lato", "Bold Italic")?;
store.enable_network()?; // the user clicked Install
let cancel = Cancel::new(); // cancel.cancel() from the UI thread stops the download
store.install_face(&index, face, &cancel, &mut |p| println!("{} of {} bytes", p.done, p.total))?;
```

`install_family` installs every file of a family; `install_face` one file and the licence. Each file is:

1. downloaded (at most its index size), with progress and cancellation. A file in an archive (format 1.3) that no URL gives comes from the archive: it is downloaded once per install (at most its `size`, else 512 MiB), checked against its sha256 (and every file's declared `size` for it), and the member unpacked through `craft-zip`, refused when the archive has two entries of one name or entries sharing their bytes, or when the member is a folder, a link, outside the archive or over the file's size. The archives an install keeps stay within 512 MiB together: one that would pass it drops the others, which are downloaded again if a later file needs them;
2. checked: its size, its sha256, then that every face in it parses and has outlines (`verify_font`);
3. saved under `.staging/` as `<name>.part`, which no font scan picks up.

The licence file (`OFL.txt`, `LICENSE`) is checked against its size and sha256, from its archive when it has one, and goes beside the fonts. For a format 1.0 index, which has no sha256 for it, only its size is checked (1 MiB at most).

When every file has passed, the store takes `.lock`, moves the files into the family's folder and writes `manifest.json` (written atomically through `craft-atomic`). If a move or the manifest fails, the files moved so far are taken back out and replaced files are restored. A failed or cancelled install leaves nothing behind. Files already installed with the same sha256 aren't downloaded again.

## Fonts an app makes

```rust
use craft_font_store::own_source;

let family = store.install_own_family("my-app", &[&regular, &bold])?; // the bytes of each TTF or OTF
store.install_own_family("my-app", &[&regular_v2, &bold])?;           // the next build replaces it
store.remove_family(&own_source("my-app")?, &family.family)?;
```

`install_own_family(app, files)` puts a family the app made in the store, for every Craft app, and replaces the build of it that the app installed before. It uses no network, so the network setting doesn't matter. `app` is 1 to 32 lowercase ASCII letters, digits and hyphens; the family's source is `own:<app>`, which `own_source(app)` gives.

`files` are the whole family: a style they leave out goes. The family name is the one in the fonts, so a family the user renamed is a new family, and the app removes the old one. A name that differs only in case is the same family. Nothing changes, and the error is `OwnInstallError::Refused` with an `OwnFontError` the app can show, when:

- a file fails `preflight_font`, or is a collection, a WOFF or a WOFF2;
- a file is over `MAX_FILE_BYTES`, or the family is over `MAX_OWN_FILES` files (256) or `MAX_OWN_FAMILY_BYTES` (512 MiB);
- the files have no family name or two different ones, or two of them have the same PostScript name (a font without one goes by its style name);
- a family of that name, ignoring case, is installed from another source, another app's included. The check goes by the names in `manifest.json`. An index install doesn't make this check: it adds its family beside the app's;
- a folder, or a file the manifest doesn't list, with other bytes, is where one of the fonts goes;
- a link is in the place of the family's folder. Removing the family takes only the link out, and removing one of its styles fails.

`install_own_family_with_cancel(app, files, &cancel)` is the same call for an install the user can cancel. `cancel` stops it while it waits for another program to release `.lock`, and before each file it reads, compares with the installed one or writes to the temporary folder. The error is then `OwnInstallError::Store(Error::Cancelled)`: the build installed before stays whole, and nothing of the new one is left. Once files begin to move into the family's folder, or all of them are already there, the call goes on to its end. A flag made with `Cancel::with_commit_notification` reports that moment, so the app can take its Cancel button away.

`replace_own_family(&installed, files, &cancel)` is for an update the user didn't ask for right then. `installed` is the `InstalledFamily` the app read with `installed_family`, and `files` are the whole new build under the same family name:

```rust
use craft_font_store::{Cancel, Error, OwnFontError, OwnInstallError};

match store.replace_own_family(&installed, &[&regular_v2, &bold], &Cancel::new()) {
    Ok(family) => updated(family),
    Err(OwnInstallError::Refused(OwnFontError::Gone(_))) => {}    // the family was removed and stays removed
    Err(OwnInstallError::Refused(OwnFontError::Changed(_))) => {} // another build was installed and stays
    Err(OwnInstallError::Store(Error::Cancelled)) => {}
    Err(error) => report(error),
}
```

It compares the files that the manifest lists with those of `installed` after taking `.lock`, and keeps the lock until the new build is in. A removal by another program therefore comes before the check, and the font stays removed, or after the install, and the new build is removed. When that second removal comes before the call ends, the call also gives `Gone`. Otherwise the call writes no font with `Gone`, `Changed` or `Cancelled`. It doesn't make a store folder that doesn't exist. A `manifest.json` that can't be read is an `OwnInstallError::Store` error and stays as it is. When it becomes unreadable after the new build is in, the call doesn't give `Gone`: it gives `OwnInstallError::Copies` when the family has copies in the OS user font folder to update, and the installed family otherwise. A family that already has the new files counts as the build to replace, so the same call can try again after `OwnInstallError::Copies`. Everything else is as for `install_own_family`.

The store holds the family's folder open while it installs or removes files. When another program puts a link or another folder in its place meanwhile, nothing there is read, written, moved or deleted, and an install is refused. When a file or a folder takes the place of a link that a removal is taking out, the removal fails and puts it back. It can't always go back: a file, a link or a folder that isn't empty may be there by then, and that stays, or the system may refuse the move. The removal then leaves what it took under `.removing/` and names the path in the error.

An install that fails takes its new files out and puts back what they replaced. A file that another program put in a new file's place, or a new file that another program changed, stays where it is. The file that was installed before then can't go back: it is kept under `.removing/`, and the error names the path. When it can't move there, as when a link is in the place of `.removing/`, it stays under `.staging/`, the error names that path, and no later install deletes it. Only when the store can't record that there either does the error say to move it soon. Neither an install nor a removal that fails puts a file back over another program's. The check and the move are separate steps, so a file that another program puts there between them can still be lost, for example one with the same bytes and modification time as the new file.

`.staging/` and `.removing/` are folders of the store itself. An install that has something to change fails with `Error::Io` when a link is in the place of `.staging/`, and a removal does when one is in the place of `.removing/`. An install also uses `.staging/` to clear away the files of an earlier build. When a link is in its place then, the install still succeeds, and those files stay.

A removal can end before it is through, as when the app is closed. The next call that locks the store, such as an install or a removal, settles it. Until the removal was saved in `manifest.json`, the files go back, never over a file that took their place: such a file stays, and a later call tries again. Only the folder's name in `removed` in `manifest.json`, or a mark in the removal's own record, shows that it was saved. A manifest that was lost and started again, or an older copy of it, has no such name, so the files go back also when it doesn't list the family. A family folder that is gone is made again, with the folder above it. A style that another call removed in the meantime stays removed, with its earlier builds. An agent's removal can have taken references to system files out of `os-fonts.json`: these are listed again, unless the user withdrew the family since. Once the removal was saved, the family's copies that are still in the OS user font folder are withdrawn, except those of a file that is installed again, and then the files are deleted from `.removing/`. The copies are the user's: a call by an agent, or by an app that can't change the OS folder, leaves such a removal as it is for a later call. After any removal, files that can't be deleted yet stay there, and a later call tries again. Until they are gone, `manifest.json` names their folder in `removed`, so they don't go back when the family is installed again. Nothing happens while `manifest.json` is missing or can't be read. Files that a failed removal or install kept there are not touched, unless its record there could be neither deleted nor emptied.

An install that replaces a file moves the old one to `.staging/` before the new one goes in. When it ends between the two, the next call that locks the store puts the old file back. Once the new file is in, it stays. When something else took the place, the old file stays in `.staging/`, and a later call tries again. Old folders in `.staging/` are deleted after an hour, but not one that holds such a file, or one that can't be opened or read. A removal of the font deletes the waiting file too once it is saved, and so does a later install of the font. Until a removal that ended early is settled, the waiting file stays where it is. While the record of a removal can't be read, only files that `manifest.json` lists go back.

The font catalog is scanned again only once the store is unlocked, so a callback of `Catalog::notify_when_ready` can lock the store.

`withdraw` also makes sure that such a removal doesn't list the family's references again. When it can't, because `.removing/` can't be read for example, the copies are gone and it gives `Error::Io`. Withdraw the family again once the folder can be changed.

The files go in `own-<app>-<family>-<hash of both>/` (shortened to 64 characters), each named `<face>-<hash of the face>-<first 16 digits of its sha256>.<ttf or otf>`. The face is the PostScript name or, if absent, the style name, cut to 64 ASCII letters, digits, hyphens and underscores (`font` when none is left). An update moves the new files in, writes `manifest.json`, then takes out the older files. The manifest lists the old build or the new one, and every file it lists is in place throughout (a damaged one is out of place for a moment while it is repaired). A font scan that runs between the first step and the last can find files of both builds; `craft-font-catalog` prefers the ones the manifest lists.

A crash between the steps, or a file that another program keeps Windows from moving, leaves a file the manifest doesn't list. The next `install_own_family` of the family (with the same build too), the removal of the family, or the removal of a newer build of that style, deletes it. Only files the app's last build listed, and files whose name holds the start of their own sha256, are deleted; any other file in the folder stays. Removing the family fails, and keeps it whole with its copies in the OS user font folder, while one of these files can't be moved or read.

The user's update also replaces copies in the OS user font folder. If those copies can't be updated, or an agent (`for_agent`) installs the build, the store keeps the new build, the earlier copies stay (those of a style the new build leaves out too), and `pending_files` lists the new files. The user's call then returns `OwnInstallError::Copies` with the cause; the same call again, or `make_available`, retries the copies.

## Verifying a fetched file

`verify_font(file, bytes)` checks a file against its entry: its size, its sha256, then that every face in it parses and has outlines. A file with the index's sha256 is the file the index lists, so it can only be the wrong font if the index itself is wrong.

`verify_face(family, file, bytes)` is for a build that takes a host's index (RFC-0034 §3): it checks that the file is what the entry says. The host supplies the index and the sha256 together, so this catches an index that describes the wrong file by its family, axes or PostScript name, and, when the entry lists no PostScript names, by its weight, width or italic flag; with PostScript names listed, the PostScript name is the style's identity and those three are not compared. It is not a security boundary. It passes exactly when the bytes are the entry's size and sha256 and one font with a `name` table and outlines, and:

| Attribute | The file passes when |
|---|---|
| File | it is not a collection: an entry can't name a face of one, so a collection is refused (`VerifyError::Collection`), and a host's index leaves out a `.ttc` or `.otc` file. |
| Family | the entry's family, squashed (case, spaces and punctuation ignored), equals the squashed text of any non-empty name ID 16 or ID 1 record (a family with no letters or digits must match exactly) (`VerifyError::Family`). |
| Axes | it is variable exactly when the entry lists axes, each range at least the entry's (`VerifyError::Axis`, `VerifyError::Style`). |
| PostScript | when the entry lists any names, the font's ID 6 is one of them, exactly (`VerifyError::PostScript`); the PostScript name is then the style's identity (generators, `craft-font-index` among them, write the font's own ID 6 as the `postscript` name), and weight, width and italic are not compared. |
| Weight (no PostScript names) | skipped with a `wght` axis; otherwise the entry's weight is the `OS/2` weight class clamped to 1 to 1000, or 100 when the class is 250, or 200 when it is 275; with no `OS/2` table, 700 when `head`'s macStyle is bold, else 400. |
| Width (no PostScript names) | skipped with a `wdth` axis; otherwise within 0.5 of the percentage of the width class (50, 62.5, 75, 87.5, 100, 112.5, 125, 150, 200 for 1 to 9; a class outside 1 to 9 is clamped, and 100 is also accepted for it); with no `OS/2` table, 100. |
| Italic (no PostScript names) | skipped with an `ital` axis; otherwise the entry equals either reading of the raw fields: `fsSelection` bit 0 or bit 9 (oblique), or `fsSelection` bit 0 or `head`'s macStyle italic bit; with no `OS/2` table, the macStyle italic bit. |

These are our own readings of the raw `OS/2` and `head` fields, not `skrifa`'s `font.attributes()`, because generators read those fields differently. The work is bounded: one sha256 pass, one table directory and one face; for each of the name IDs 16, 1 and 6 at most 65,535 record headers are scanned, at most 64 non-empty records kept and at most 1,025 characters of each decoded. A record longer than 1,024 characters is not a match (it is skipped, never cut short and compared).

A file that names itself another family is refused even when its PostScript name is listed, because a build registers a face by the file's own names: accepting it would add the other family's face, never the entry's. A few google/fonts files do this.

`Size`, `Family`, `Style` and `Axis` errors say what they expected and what they found. A file that fails a check is refused and nothing in it is used; the rest of its index is unaffected. The store's installs from an index check with `verify_font` only: the store folder is native only, and the indexes it installs from are the built-in ones and those the user added, whom the user chose to trust. `FontStore::install_family` and `install_face` refuse a family of a host's index (`host:`) with `Error::HostFamily`, before anything is read or downloaded.

## The store folder

```text
settings.json        the network setting and the sources the user added
manifest.json        what is installed
os-fonts.json        the ledger of copies in the OS user font folder
indexes/             the last indexes fetched: sources.json, <source>.json.gz, user-<hash>
previews/            preview subsets (WOFF2) the preview pool caches, at most 50 MB
<family folder>/     the font files and the licence
language-packs/      installed Language packs, one folder per locale
language-packs.json  which Language packs are installed
.staging/            downloads being installed
.removing/           files on their way out, and what a failed removal or install couldn't put back
.lock                held while the store changes
```

A Google Fonts family's folder is google/fonts' own folder name (`lato/`); another source's is `<source>/<family>` (`notofonts/noto-sans-cjk-jp/`, `user-fonts-example-org-myfonts-bfeb06e2/some-family/`), and a family an app makes is in `own-<app>-<family>-<hash>` (see Fonts an app makes).

`manifest.json` lists each installed family: its name, source, folder, licence and licence file, per file its name, path in its repository, size, sha256, the index commit it came from, and its PostScript names, and `available_to_all`: the user's choice to copy the family into the OS user font folder (`true`) or keep it in Craft apps only (`false`), absent when none is recorded. A new family an agent installs starts with `false`. A family an app makes has no licence or commit, and its files' paths are their names. `set_available_to_all_choice(source, name, on)` records it (user only); it doesn't copy or withdraw. An entry is one family of one source, so the same name from two sources is two entries. `removed`, absent when empty, names the folders in `.removing/` of removals that were saved; a write leaves out those that are gone. `dropped`, absent when empty, lists for the folders in `.removing/` of removals that stopped the files of theirs that another removal or an app's update took out of the manifest since. A manifest that can't be read is moved aside to `manifest.json.bad` and counts as empty. `replace_own_family` and `make_available` give an error instead and leave it in place.

| Call | What it does |
|---|---|
| `installed()`, `installed_family(source, name)`, `is_installed(family, file)` | Read the manifest. |
| `remove_family(source, name)` | Moves the family folder out at once (for a family an app makes, the store's files in it), updates the manifest, withdraws the family's copies from the OS user font folder (user only when it has some), then deletes the files and the licence. When a step fails, the family goes back; files that can't go back stay under `.removing/`, which the error names. After a crash before the copies were withdrawn, the user's next call that locks the store withdraws them. `remove_files` withdraws the copies of the files it removes; when one can't be moved out, the others go back. |
| `verify()` | Reads every installed file and reports the missing, damaged and unparseable ones. |
| `user_sources()`, `add_user_source(url)`, `replace_user_source(url, new_url)`, `remove_user_source(url)` | The sources the user added. A source with a new address keeps its place in the list, and is otherwise a source just added. Changing or removing one leaves its installed families installed. |

## Telling the catalog

The catalog scans the store folder. With `with_catalog(catalog)`, every install and removal ends with `catalog.rescan()`, which reads only new and changed files, so the app sees the fonts at once. Other running apps notice through `Catalog::rescan_if_changed` (when their window is activated) or `Catalog::watch`.

## Language packs

The store's second item kind, `language-pack`: a language's spelling dictionary, hyphenation patterns and licence texts, published by [storytold/craft-i18n](https://github.com/storytold/craft-i18n) as `<locale>.tar.zst` release assets listed in an `index.json`, and read at runtime by `craft-proof` (`craft_proof::packs`). It reuses the store's folder, consent, HTTP client, staging and sha256 checks; there is no second downloader.

```rust
const PACKS: PackIndexPin = PackIndexPin { url: "https://github.com/storytold/craft-i18n/releases/download/language-packs-1/index.json", sha256: "<hex>" };
let index = store.fetch_language_pack_index(&PACKS, &Cancel::new())?;   // or cached_language_pack_index(&PACKS)
let nl = index.pack("nl").unwrap();
store.install_language_pack(&index, nl, &Cancel::new(), &mut |p| ())?;  // network on, like fonts
craft_proof::packs::set_packs_dir(Some(store.language_packs_dir()));      // then packs::reload() after each change
store.remove_language_pack("nl")?;
let installed = store.installed_language_packs();
```

| Call | What it does |
|---|---|
| `fetch_language_pack_index(pin, cancel)` | Downloads the index, checks it against the pin's sha256, saves it as `indexes/language-packs.json`. Needs the network on. |
| `cached_language_pack_index(pin)` | The saved index, when it is the pinned one. |
| `install_language_pack(index, pack, cancel, progress)` | Downloads the archive (at most 128 MiB), checks size and sha256, unpacks it into `.staging/` and moves it into `language-packs/<locale>/` with one rename (an older pack is replaced the same way). Records it in `language-packs.json`. |
| `remove_language_pack(locale)` | Moves the folder out at once, updates the record, deletes the files. No network needed. |
| `installed_language_packs()` | The recorded packs whose folder is there. |
| `language_packs_dir()` | `<store>/language-packs`, for `craft_proof::packs::set_packs_dir`. |

Removal restores the original folder if the installed-record update fails. If restoration also
fails, the error names a preserved backup under `language-packs/.removing/`. That recovery
folder is outside the ordinary download staging sweep; cleanup does not delete the backup.
Committed removals record their backup IDs in the same atomic record update. When the system could not
flush that update to the disk, the backup stays: an operation that takes the store's lock flushes the
record's folder first, and deletes no backup when that fails. Where the system has no such flush (Windows,
and some file systems), the update counts as flushed, as in every atomic write. On lock acquisition,
the cleanup sweep attempts at most four previously recorded backups, completing finite rounds through
the receipts within a live store so failed entries are revisited even as new receipts arrive.
This bounds the number of
deletion attempts, not the work to delete one backup. Recreating the store resets the cursor;
backups and receipts remain available for later retries, and the next lock need not finish all
pending cleanup. Failed rollback backups have no receipt and remain available for recovery.
Receipts stay until cleanup succeeds and a later record write prunes them; their IDs cannot be
reused for a new removal while they remain recorded.
An installed record rebuilt after corruption has no cleanup receipts; unreceipted backups are
retained for manual recovery.
Invalid receipt names are discarded without losing readable pack metadata or other valid receipts.
Cleanup retains open store, Language pack, and recovery-directory handles; it rejects symlinked
recovery ancestors. Unix cleanup resolves receipt names relative to the open recovery directory;
Windows retains ancestor handles that prevent their replacement during cleanup, and uses the names
with the folder's whole path, which also works on a network share.

**Unpacking is hostile-input safe:** pure-Rust zstd (`ruzstd`, MIT; every frame is read, and nothing but tar padding may follow the archive) and `tar` (MIT OR Apache-2.0); regular files and the `LICENCES` folder only (no links or devices). Only the contract's names are allowed: `pack.toml`, `spelling.aff`, `spelling.dic`, `hyphenation.pat` at the root and `LICENCES/<name>` (`[A-Za-z0-9._-]`, no leading or trailing dot, no Windows device names such as `CON` or `nul.txt`). Each file at most 64 MiB, 256 MiB and 256 entries per pack. `pack.toml` is required and must name the entry's locale; the files the index promises (`spelling`, `hyphenation`) must be there. Index entries need a lowercase BCP 47 locale (listed once, not a Windows device name), a sha256 and an `https://` URL; names, licences, versions, classes and the release lose control and bidi/format characters before they are stored or listed; an optional `source` must be an `https://` URL. At most 4096 zstd frames per archive. An unreadable `language-packs.json` is copied to `language-packs.json.bad` and rebuilt from the pack folders (each `pack.toml`) atomically in place, as is a missing one when pack folders are there, so no installed pack drops out of the list. Only an install or removal (under the store lock) rewrites it; listing reads the folders meanwhile and writes nothing.

**Developer override (testing only — bypasses the pin):** `CRAFT_LANGUAGE_PACK_INDEX=<url or path>` replaces the pinned index URL with an `http://` URL on a loopback host (`127.0.0.1`, `localhost`, `[::1]`), an `https://` URL or a local file path (`file://` URLs are not taken), and **skips the index's sha256 pin**. Archives are still checked against the sha256 and size in that index, and may then also be loopback `http://` URLs or local paths. Off unless the variable is set; it works in release builds too (for end-to-end tests of a real build), a warning is logged whenever it is used, and `language_pack_index_overridden() -> Option<String>` returns the value so apps can show that the pin is bypassed. Never set it for users.

## Copies in the OS font folder

Fonts in the store are for the Craft apps only. A family can also be copied into the OS user font folder, for every other program of the current user (the API calls this making it available to all apps). The calls below work per family; whether an app copies every family the user installs or lets the user choose per family is the app's decision. Only the user's store (`for_user`) changes the OS folder.

| Call | What it does |
|---|---|
| `available_to_all_supported()`, `available_to_all_unsupported()` | Whether the action works here, and why not. The interface hides it when it doesn't. |
| `make_available(source, name)` | Checks for conflicts, copies the family's font files into the OS user font folder and records them in the ledger. Calling it again copies styles installed since and brings the copies up to date. Returns the copies. |
| `withdraw(source, name)` | Deletes the copies the ledger lists, each only if its sha256 is unchanged. Returns the copies left in place because they changed. A copy that can't be read or deleted gives `Error::Io`, and the copies still in place stay listed. |
| `is_available(source, name)`, `available_family_holding(name, files)`, `available_files(source, name)` | Read the ledger. They read the file again only when it changed, so a list can ask for every row. `available_family_holding` goes by the store files when it has them, so a family of the same name from another source doesn't count. |
| `copies_out_of_reach(source, name)` | The family's listed copies when this build can't change the OS folder (a Flatpak whose access to it was revoked). Removing the family leaves them. |
| `pending_files(source, name)` | Files of an available family not available yet: styles installed since by an agent, or whose copy is older than the store's file. |

An update deletes the earlier copies only after every new one is in place, registered where the system needs that, and listed in the ledger. When a step before that fails, the call takes the new copies out, and the earlier ones stay, registered and loaded. A withdrawal moves the copies aside, marks them in the ledger, deletes them, then takes them out of the ledger; when they can't be marked, they go back.

`make_available`, `withdraw`, the installs and removals block (hashing, copying, a catalog rescan): call them off the UI thread.

### Who may change the OS folder

Only the user. An agent (`for_agent`) never changes what is in the OS font folder:

- `make_available` and `withdraw` give it `Error::NotAllowed`.
- Its install into an available family stays in the store; the new files show in `pending_files`, and the interface offers to copy them. The user's install copies them at once.
- Its `remove_family` of a family with copies, and its `remove_files` of files with copies, give `Error::NotAllowed` before anything changes.

The user's `remove_family` and `remove_files` withdraw the copies once the manifest no longer lists the fonts. When a copy can't be withdrawn, the call fails and the fonts go back in the store. After a crash between the two, the user's next call that locks the store withdraws the copies, and so does the same call. Where this build can't change the OS folder (a Flatpak whose `xdg-data/fonts` access was revoked, a Snap build) but the ledger lists copies, removing the family removes its store files and leaves the copies, still listed in the ledger: a build that has the folder withdraws them, and a reinstall finds them the store's. `copies_out_of_reach` names them beforehand.

### Folders

| System | Folder (`OsFontFolder::for_env`) | Copies |
|---|---|---|
| macOS | `~/Library/Fonts` | `Craft-<family folder>-<file>`, side by side. macOS activates them for every app of the user. |
| Linux and the BSDs | `$XDG_DATA_HOME/fonts/Craft` (`~/.local/share/fonts/Craft`) | `<store family folder>/<file>`. fontconfig reads the folder with its subfolders; `fc-cache` refreshes the cache afterwards when it is on `PATH`, off the calling thread. |
| Flatpak | the host's `$HOST_XDG_DATA_HOME/fonts/Craft`, else `~/.local/share/fonts/Craft` | Only when `/.flatpak-info` grants write access to that folder (`--filesystem=xdg-data/fonts:create`; its entries apply in order, `!name` revokes and `:ro` grants no write). No `fc-cache`: it would refresh the sandbox's cache. |
| Windows 10 1809 and later | `%LOCALAPPDATA%\Microsoft\Windows\Fonts\Craft` | `<store family folder>/<file>`, each listed as `<full name> (TrueType)` (or `(OpenType)` for CFF outlines) under `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts`, loaded into the running session with `AddFontResourceW`, then `WM_FONTCHANGE` is broadcast off the calling thread. A registry value that already names another file is a conflict. Withdrawing unloads the font, deletes the value, then deletes the file; a file another program still holds can't be deleted, so the withdrawal fails, and the copies it was taking out go back, listed and loaded again, for the next try. The Win32 calls are in `craft-font-os-windows`. |
| Snap, a sandboxed macOS build (Mac App Store), a packaged (MSIX) Windows build, older Windows, Haiku, the web | none | `Error::Unsupported`. |

`FontStore::new` has no folder; `with_os_fonts(OsFontFolder::at(dir, layout))` sets one, for tests and setups the rules above don't cover.

Only font files are copied. Licences stay in the store, which remains the record: copying a font into the same user's font folder isn't redistribution under the OFL, the Apache 2.0 licence or the UFL, and macOS doesn't expect text files in `~/Library/Fonts`.

Running apps see a new font at once or only after a restart, depending on the app (GTK under GNOME and Firefox at once, Chromium, Electron and Qt apps after a restart), so the interface tells the user that open apps may need a restart.

### Conflicts

`make_available` reads the catalog given to `with_catalog` (rescanned first if the font folders changed), else a fresh catalog of the process's environment, with the store locked. It refuses with `Error::Conflict`, changing nothing and naming each file with the PostScript name it has (`None` for a file in the way), when:

- a system font has a PostScript name of one of the family's faces or named instances (ignoring ASCII case). Names come from a catalog scan of each store file and from the index. fontconfig would otherwise pick the newer version system-wide, and macOS can't activate two fonts of one PostScript name;
- another store family's copy has one of those names (Roboto from Google Fonts and from a user's source, say);
- a file the store didn't add, another family's copy or a symbolic link sits where a copy would go.

The store's own copies are told apart by file identity (device and inode on Unix), so a copy the catalog reaches by another path (Flatpak shows the user's fonts again at `/run/host/user-fonts`) is still the store's. A system file identical to the store's (same sha256) is no conflict: the file isn't copied, and the ledger notes it as `present`, never to be deleted. A file at a copy's own place with the store's sha256 is taken into the ledger as a copy. Fonts of the same family name with other PostScript names (soft conflicts) are not checked yet.

### The ledger

`os-fonts.json` (version 1) lists, per family (name, source and store folder), every file: its store file name, its path, the store file's sha256, its PostScript names, how it is there (`copy`, or `present` for a system file) and its state (`adding` or `active`).

The store deletes a file only when the ledger lists it as a copy, at the very path the store puts that file (`path_for` of the family's folder and file name), with no symbolic link on the way, and with the sha256 the ledger gives. Any other listed path is left alone and reported. A ledger that can't be read or understood (damaged, an unknown value, another version) is kept as it is: queries treat the family as not available, and everything that would change the ledger, removals of the family from the store included, gives `Error::Ledger`. A ledger is read up to 16 MiB, and a change that would save a larger one gives `Error::Ledger` too. `make_available` also keeps 128 bytes free per listed file, for what a withdrawal adds.

A crash leaves nothing the store loses track of:

- A copy is listed as `adding` before it is made, written to `.craft-<name>.part` (a dot-file, which fontconfig and macOS skip), checked against its sha256, and renamed into place; then the ledger lists it as `active`.
- The next change settles every `adding` entry: the temporary file goes, a file with the new sha256 (or, while replacing a copy, the old one) stays listed as `active`, one that can't be read stays listed as `adding`, and any other is dropped from the ledger and left alone.
- A copy being deleted is renamed to `.craft-<name>.removing`, checked there and then deleted, or renamed back if it changed. One a crash leaves aside goes back at the next change.
- A copy being replaced in place is kept as `.craft-<name>.removing` until the update is through. After an update that stopped, it goes back at the next change, unless another program changed the file in its place since: that file stays, and the earlier copy is deleted. When the earlier copy can't be deleted, the ledger keeps its sha256 in `replacing`, and each change tries again.
- A withdrawal moves the copies aside and lists its files with `withdrawing: true`, deletes the copies, then takes the files out of the ledger. When that last save fails, or a crash comes before it, the entries stay until the next change drops them, and an update makes no copies for the family. When a crash leaves a copy that wasn't deleted, that copy goes back at the next change that can put it back, and the family stays available. When something else has taken its place, the copy is deleted instead, if its sha256 is unchanged; while it can't be read or deleted, it stays listed, each change tries again, and withdrawing or removing the family fails. The same goes for the copy left aside when the same file is back in its place, but then the family stays available.
- A copy counts as gone only when the system says that nothing is at its path. While its folder can't be opened, it stays listed, each change tries again, and withdrawing or removing the family fails with `Error::Io`. A system file listed as `present` also stays listed while its folder can't be opened, but withdrawing or removing the family takes it off the ledger without looking at the file.

### Limits

- The copies stay when the suite is uninstalled, unless the user withdraws them first.
- The catalog lists a copy as a system face beside the store's face. Both have the same family, style and PostScript name, so `Catalog::faces` keeps one: the store's, wherever the folders sort.
- Copies take disk space beside the store's files; there are no hard links, so a font editor saving over a copy can't change the store's file.

### Testing a build that takes a host's fonts

The feature `test-support` has the inputs of RFC-0034's acceptance tests 1 to 3 in `craft_font_store::test_support`, so every app runs the same cases (the `craft` facade's feature is `font-store-test-support`). Turn it on under `[dev-dependencies]`. Nothing in it is fetched: a test hands the app the bytes a host would serve.

| Acceptance test | Give the app | It passes when |
|---|---|---|
| 1. A bad index is refused whole | each of `refused_indexes()` | the app refuses it, and lists none of `REFUSED_FAMILIES` |
| 2. Only the faces that type uses are fetched | `index(family, postscript)` | listing `family` asks for nothing, then type in `UNLISTED_STYLE` asks for nothing, then type in `STYLE` asks for that one face. In this order, a build that fetches the nearest style is caught |
| 3. A face that isn't what its index says is refused | each of `face_cases()`: its `index`, then type set in its `family`, then `served` as the answer for `url` | the face is used exactly when `accepted` |

For test 5 (a failed face is retried), have the app refuse "other bytes of the same size" or "a file cut short", then serve that case's `font(family, postscript)`. In the other refused cases the index lists the wrong font itself, so no file is right. Each case has a family of its own, so the cases can share a font database.

## Web

The index (`from_host_bytes` included), the lookups, `verify_font`, `verify_face`, `IndexPin` and the signed record checks build for `wasm32-unknown-unknown`. The store folder and the HTTP client are native only; the web keeps fonts elsewhere.

## Tests

`cargo test -p craft-font-store --all-features`. The store tests run a small HTTP server on 127.0.0.1 that stands in for jsDelivr, raw GitHub and a user's host; no test uses the network. The follow tests (`src/store/follow/tests.rs`) serve signed fixture records (`tests/it/signed/follow/`) from that server. The signed-record tests (`tests/it/signed.rs`) verify signatures OpenSSL made: fixtures from `tests/it/signed/make-fixtures.sh` (signing in a debug build takes seconds per signature) and the cross-verification vector of storytold/craft-font-index in `tests/it/vectors/`. Two tests are ignored. `real_hungarian_archive_preserves_upstream_bytes_and_install_contract` reads a verified pack build that `CRAFT_TEST_HU_ARTIFACTS` and `CRAFT_TEST_HU_ORIGINAL` name. The one in `src/store/own/tests/windows.rs`, on Windows, installs, updates and removes a family in the user's own font folder and font registry key. It fails before changing anything unless `CRAFT_FONT_STORE_REAL_INSTALL=1` and `GITHUB_ACTIONS=true` are set; the Workspace workflow's `Windows font install` job sets the first on a runner of its own.
