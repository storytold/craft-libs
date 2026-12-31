# craft-font-source

Reads editable [UFO 3](https://unifiedfontobject.org/versions/ufo3/) sources, as package-relative files or a UFOZ archive. The caller supplies input and resource limits. The reader does not extract archives, install fonts or compile OpenType features.

`FontSource` holds the default layer's glyphs, including their source names, Unicode mappings, horizontal and vertical advances, points, ordered contours and component transforms. It also contains anchors, font metadata, groups, kerning pairs, feature source text and property-list library data. Component references are checked without recursively expanding them.

The default layer is read independently of the enclosing ZIP directory's name. Extra layer names, and optional glyph image or guideline elements omitted from the result, are reported so an editor can present a faithful import warning. GLIF 2.0 is supported.

For a package directory, `read_package` receives a caller-provided callback for each validated relative filename and the remaining byte allowance. File-system callers must confine reads to regular files inside the selected directory. The same interface supports a browser directory upload. `read_ufoz` handles compressed input using the bounded `craft-zip` reader.

```no_run
let bytes = std::fs::read("My Font.ufoz")?;
let source = craft_font_source::read_ufoz(&bytes, Default::default())?;
for (name, glyph) in &source.glyphs {
    println!("{name}: {} font units", glyph.width);
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

Format references: [UFO 3](https://unifiedfontobject.org/versions/ufo3/), [GLIF](https://unifiedfontobject.org/versions/ufo3/glyphs/glif/), and [kerning](https://unifiedfontobject.org/versions/ufo3/kerning.plist/).

The tests create synthetic XML and ZIP packages directly from the format specification. They contain no third-party font assets.
