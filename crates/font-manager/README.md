# craft-font-manager

Craft Font Manager as a library: every font the suite's apps can use, and the font collections to
add to them: Google Fonts, Noto, Craft Fonts, and index URLs the user adds. ArtCraft Launcher shows it as its
Fonts tab; the standalone app
([aiongg/craft-font-manager](https://github.com/aiongg/craft-font-manager)) shows it as its window.

| Part | Feature | What it does |
|---|---|---|
| `filter` | always | Search over the index: family names ignoring case and accents, category, language (English name, autonym or id) and script |
| `index` | always | The pinned built-in indexes (Google Fonts, Noto and Craft Fonts) compiled into [`craft-font-store`](../font-store/README.md) (`bundled`), each family's source (`source_label`: its name and whether it is curated), and the categories |
| `installed` | always | The installed fonts [`craft-font-catalog`](../font-catalog/README.md) sees, grouped by family and source |
| `store` | always | `Installer`, what the interface needs from the font store: the download consent, install, remove, downloads for a preview, the indexes (`indexes`, `fetch_indexes`), the sources the user added (`user_sources`, `add_user_source`, `replace_user_source`, `remove_user_source`), and a family's copies in the OS user font folder (`available_to_all_supported`, `is_available_to_all`, `not_yet_available`, `make_available`, `withdraw`) with its recorded choice (`available_to_all_choice`, `set_available_to_all_choice`, the default `craft_apps_only`, and `shares` for the two together). `SuiteStore` is craft-font-store's store (native only), `FakeStore` a stand-in for tests, `NoStore` one for when the store folder is unknown. What the preview pool (craft-font-store's `preview`) reads is the `PreviewStore` part |
| `FontsPanel` | `ui` | The whole interface as one egui panel |
| `glyphs` | `ui` | `GlyphsPanel`: the character grid of a face with categories, zoom and Recently Used; the app supplies the glyphs through `GlyphSource`, which also reports when it is ready, when its faces change, which glyphs have their own colors and what their names are. An app that gives the panel a search text (`GlyphsPanel::search`) gets a search field that finds a glyph by character, code point, glyph ID or name. Sizes are the `glyphs.*` tokens |
| `missing` | `ui` | `document_fonts`, `missing_font_warnings` and `MissingFontsDialog`: which fonts a document names are not installed, and a replacement for each |
| `axes` | always | `read_axes` and `read_named_instances` use [`craft-font-info`](../font-info/README.md) to read variable faces without inspecting layout features. `ui` adds `AxisSliders` and its Style list. |
| `picker` | `ui` | `FontPicker`: the family field with its list (stars, recents, an opt-in emoji section, class, feature and Appearance filters, similar fonts, previews, style rows, the served families and the banner) |
| cut faces | `subset` | The picker and the panel draw a face whose file is larger than 8 MiB from a cut of the face that holds the sample's characters, made with `craft-font-subset` (HarfBuzz, compiled from C++; native only). Without it, such a face is drawn whole up to 48 MiB and is not drawn above that. Implies `ui` |

The stories (`patterns/font-picker/*`, `patterns/glyphs-panel/panel`, `patterns/missing-fonts-dialog/dialog`, `composites/axis-sliders/sliders`) use the two faces egui ships.

## The panel

- **Across the top**: Browse and Installed, with their counts, and one search field.
- **Filters**: category, language (searchable by its English name or its own, "Japanese · 日本語"),
  script and source, each option with its count, "Hide installed fonts", and Clear Filters while a
  filter is on. The switches for downloads and for Craft apps only follow, unless the host has them
  in a menu of its own (`settings_in_menu`).
- **Family cards**, one per row: a large sample in the face over the name, category and style count.
  A sample longer than the card fades out at its cut edge. The end of the name's line has one
  action: a download icon at rest, an Install button under the pointer or the focus, a filled one on
  the selected card, "Installed", Cancel over a progress bar while downloading, or Retry with the
  reason after a failure. The card's menu has the rest: Show Details, Preview, installing for all
  apps or for Craft apps only, and Remove, which asks first. A card whose sample can't load, as when
  the computer is offline, is a short row with the name alone.
- **Samples**: the list is virtual, so only the cards on screen are laid out, and their faces load
  as they come into view. With a preview service set, families that aren't installed draw from
  small subsets of their face: the sample for the cards on screen, then one screen above and two
  below, then ASCII for the Latin cards on screen; typed text outside those asks for its own
  characters once typing pauses. A family the service draws offers no Preview; one whose subset
  failed does.
- **Sample text**: a preset (a sentence in the language filtered by, else the family's own sample
  from the index, by its `sample_script`; the alphabet; numerals), text of the user's own, and the
  size.
- **Details** of the selected family: large letters, its name and designer, Install All with the
  size of the download, and every style in its own face with an icon that installs or removes it.
  Then the license, scripts, source and copyright, and closed sections for the axis sliders and the
  languages, the upstream link, and the license and NOTICE texts, read through the store. With a
  preview service, styles not installed draw with its subsets: a static file's sample, and one
  subset of each variable file with every axis kept, drawn at each named instance and at the values
  of its axis sliders.
- **The first download** asks for permission on a card under the list: Allow Downloads or Not Now.
- **Installed**: system and font store fonts as the same cards, filtered by source. Only font
  store families can be removed; system fonts are removed with the system's own tools.
- **States**: placeholders while the fonts load, what no search matched with Clear Filters and Clear
  Search, a note while the computer is offline, and Try Again on a font list that can't be read.
- **Sources** (`sources_ui`, for a host's settings page): the built-in sources, the index URLs the
  user added, marked not curated and flagged when the file at their address changed since it was
  added, adding one, and Update sources. A click on the address of a source the user added opens it in a
  field: Enter or leaving the field saves it, and Escape puts the old address back.

A panel narrower than 560 points, such as one in a dock, opens the filters in a popover under its Filters button, which
has a dot while a filter is on. A wider one has them in a pane at the reading start. The sample text is in the toolbar
where it fits, else in a popover. From 860 points the details stand in a pane at the reading end; a narrower panel opens
them in a dialog with a double click, Enter or Show Details.

The panel pads its own parts and draws its rules to its edges, so a host shows it without a margin of its own.

The arrow keys step through the cards, Right goes to a card's controls, and Left or Escape comes back. Down in the search
field goes to the list. A right click or the Menu key opens a card's menu; the card of an installed family has a button
for it too.

`FontsPanel` fills the `Ui` it is given and has no window, menu or interface fonts of its own; the
craft-ui's theme gives it the colours and interface fonts. The faces it draws samples in come from
craft-ui's document-face registry, which loads them on the host's jobs, keeps the ones drawn lately
up to a budget of font file bytes, and never touches the host's fonts. Right-to-left interfaces mirror through the layout; sample text
keeps its own direction.

The panel follows the `craft_host::Host` installed in the egui context (`Host::builder(..).install(ctx)`):
its strings and numbers are in `host.lang()` each frame (English without a Host, or when the panel
has no catalog for the language), its settings section is `fonts_panel`, and installs, removals and
previews run through `host.jobs()`, one at a time in request order (without a Host, on craft-host's default job service: a thread per runner, inline on wasm32).
Cancel is available for cancelable installs until the store begins committing the installation.

Native code (`SuiteStore` is not built for wasm32):

```rust
let catalog = Arc::clone(Catalog::global());
catalog.scan_in_background();
let installer: Arc<dyn Installer> = match SuiteStore::for_user(Arc::clone(&catalog)) {
    Some(store) => Arc::new(store),
    None => Arc::new(NoStore),
};
let index = installer.indexes().map_err(|e| e.to_string());
// once, at startup: settings, jobs and language of the app
Host::builder(AppInfo { id: "myapp", name: "My App", version: env!("CARGO_PKG_VERSION") })
    .settings(sections)
    .install(ctx);
let options = Options { catalog, installer, index };
let mut panel = FontsPanel::new(options);
// each frame
panel.ui(ui);
```

| Call | Use |
|---|---|
| `set_look(look)` | The host's palettes (dark and light) and font families, and whether labels are set in capitals |
| `settings()` | The panel's `FontsPanelSettings`: the sample text, preset and size, whether the panel still picks the size for its width (`auto_size`), and whether the downloads note was closed. The panel reads them from the Host's `fonts_panel` section on its first frame and writes the section when they change; without a Host they stay in memory |
| `downloads_allowed()`, `set_downloads_allowed(on)` | The download consent, for a host's settings page. It is the font store's own setting, shared by every Craft app |
| `use_default_filters(language)` | Starts the catalogue on sans-serif families in the host's interface language (English when the index has none for it). Called once, after building the panel |
| `source_counts()` | Every source of the catalogue (`SourceCount`: ID, name, families, installed families), whatever the filters, for a host that lists the sources |
| `set_source(id)`, `set_show_filter(filter)` | The Source filter (a source ID, or `None` for every source) and the Show filter (`ShowFilter::All`, `Installed`, `NotInstalled`), for a host that opens the catalogue on one source. "Hide installed fonts" is on for `NotInstalled`, and Clear Filters turns either choice off; `source()` and `show_filter()` read it |
| `with_previews(previews)` | The preview service's client (craft-font-store's `preview::Previews`), for a host that builds its own (native only) |
| `reload_preview_settings()` | Reads the preview service and the previews setting again, after a host's settings page changed them. The panel also reads them when it first shows and when its window regains focus |
| `loading_previews()` | Whether previews are being fetched |
| `poll_sources()` | Takes the end of a read or an update of the sources. Returns true when it applied a new list or a new reason for having none. The panel and `sources_ui` call it when they show. A host that shows neither calls it while `is_busy()` is true, so the list follows an update that ends after both were closed |
| `is_busy()` | Whether installs, removals, whole-font downloads, reads or downloads of the sources' indexes, or user-requested changes in system font availability are queued, running, or awaiting their next panel pass. Keep the panel while this is true so it can show the result when reopened. Subset previews and startup sharing do not count |
| `offer_apply(true)` | For a host with a document: an Apply button on installed families' cards and installed styles in the details. Faces covered by a queued or running removal are unavailable for Apply. `FontsPanelOutput::apply`, what `FontsPanelView::show` returns, has the pressed one's `FaceInfo`, which the host sets on its document. Off by default |
| `set_selected_text(text)` | Uses the host's selected document text for installed and whole-font previews. Subset previews use the selection when a stock subset covers it and otherwise show the typed sample or preset. Preview requests never derive codepoints from the selection. Pass `None` to restore the typed sample or preset for all faces. Line breaks show as spaces, and at most 200 characters show |
| `allow_injected_installs(false)` | Disables font downloads, installs, removals, and source updates triggered by injected input. On by default. Injected input never adds, changes or removes a source. Setting this to false also prevents the startup copy of shared families to the OS user font folder. Injected installs skip the OS user font folder. Stores that save sharing choices record Craft apps only for new families so they stay private after a restart, and preserve existing choices. Previews are fetched and cached according to the user's settings. License and NOTICE texts are read once the user has allowed downloads. Reading them creates no saved copy |
| `show_downloads_switch(false)` | For a host with the switch in its own settings |
| `settings_in_menu(true)` | For a host with a menu for the panel: the switches for downloads and for Craft apps only leave the filters, and the host's menu runs `FontsCommand::AllowDownloads` and `FontsCommand::CraftAppsOnly`, which are checked while they are on |
| `FontsPanelView::show_loading(ui)` | The panel's place with "Loading fonts…" and placeholders, while the host still reads the index |
| `reload_index()` | Reads the font lists again from this computer, on the calling thread |
| `sources_ui(ui)` | The font sources, for a host's settings page |
| `set_index(index)` | The indexes, after the host fetched them |
| `install_interface_fonts(ctx, craft_faces)` | For a host without interface fonts of its own (the standalone app): craft-ui's font stack for the language of the Host installed in `ctx`, craft-fonts' faces the app embeds with craft-fonts-build, and the interface direction |

## Network use

No font is installed or downloaded whole until the user allows it. Downloads are off by default; the
first Install or Preview asks first. Injected input cannot grant download permission, change font
sources, or change an existing sharing choice. With a preview service set and previews on (a user setting, on by
default), the panel fetches the small preview subsets of the fonts it shows without asking; with
previews off it uses only those in the disk cache. Files come from each source's repositories at the commit or tag its index
records, through jsDelivr (raw GitHub as the fallback), and each is checked against the index's
size and sha256 before use. Previews stay in memory and are never installed. A source the user
adds is an index at an https URL; its families are never curated.

## Font picker filters

With `properties` on, a bound `filters` value and a kind other than `Plain`, the font picker offers the Appearance dropdowns (weight, width, height,
contrast, case and figures): under the toggle row in the `Toolbar` layout, and behind an Appearance
chip after Font Technology in the `Chips` layout. The font picker reads outline properties and script coverage through the host's jobs. While those
reads are pending, the list shows "Font information is loading." Matching families appear as their
reads finish. The headless `family_rows` function reads these properties synchronously.
The default native job service runs these reads on background threads. On WebAssembly each picker
runs at most one queued family read per frame on the UI thread.
Closed-field arrow and wheel inputs wait for the complete filtered order before changing the family.
Moving focus away cancels steps that wait for that order, and opening the list cancels every queued
step. Either one commits a wheel gesture that an earlier replay began. Every font picker queues its closed-field
steps: an arrow or a new wheel gesture that arrives while a wheel gesture is open commits that gesture,
and the remaining steps replay in the next frame, so each gesture and each arrow is a separate edit.
The wheel steps one family a whole notch, and the smaller turns of a trackpad or a fine wheel add up until they make one.
A wheel gesture that the device cancels drops its queued notches, and a picker that becomes read-only
or disabled drops its queued steps.

Steps that follow one another are one run, and the recent families keep the last family it picks. A run that ends on a
host row adds no family. When something else changes the recent families between two steps, the family of the earlier step
stays. A run goes on while the field keeps the focus, or while the pointer stays over a field without the focus. A family
or a host row that the host sets, a pick from the list and a typed name end it. `FontPickerOutput::picked_by` tells a step
from a pick in the list and from a typed name.

## Strings

Every interface string is a word of the Host's `I18n` (`craft_ui::words!`), so the panel is in the Host's
language when the app's catalogs have its rows and in English where they have none. `CATALOGS` holds the
Japanese and Arabic rows, until they are part of craft-i18n's shared catalog, as data the app passes to
its Host's `I18n`:

```rust
// An app with no shared catalog of its own; one with a shared catalog joins the rows to it for
// `I18n::from_owned`.
let (i18n, problems) = craft_i18n::I18n::new(craft_font_manager::CATALOGS, &["ja", "ar"]);
let lang = i18n.match_tag(language).unwrap_or(craft_i18n::Lang::EN);
Host::builder(app).i18n(Arc::new(i18n)).lang(lang).install(ctx);
```

Style and weight names, licence names and product names stay in English.

## Testing

```sh
cargo test -p craft-font-manager --features screen-testing --test it
```

`tests/it` runs the panel's trials against a small index, a font folder made per test and `FakeStore`. They install egui's Hack and Ubuntu Light faces into temporary folders.
