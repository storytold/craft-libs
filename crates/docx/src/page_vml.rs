//! The VML attributes a page background's fill (`v:background/v:fill`) carries that this crate
//! models: its reader consumes them and its writer writes them (ECMA-376 Part 4 §6.1.2.5).
//! Every other attribute is kept verbatim on the document's [`craft_wordmodel::PageFillExtra`],
//! so a file's Office extensions ([MS-ODRAWXML] §2.2) survive a save.

/// `v:fill` attributes the page fill model holds: its type and colours, its gradient's angle,
/// focus and stops, its picture, and its transparency. `method` is not among them: a save writes
/// the file's own value back from the fill's extras (or this crate's for a stop list), so a
/// gradient keeps the blend method it had.
pub(crate) const MODELED_FILL_ATTRS: &[&str] = &[
    "type",
    "color",
    "color2",
    "opacity",
    "o:opacity2",
    "angle",
    "colors",
    // Marks the crate's `colors` list as holding every stop, not only VML's intermediate stops;
    // the bare alias is consumed too so it is not retained and duplicated.
    "wc:stops",
    "stops",
    "focus",
    "focusposition",
    "focussize",
    "rotate",
    // VML's own spelling; the reader takes it as `o:opacity2` and the writer writes that.
    "opacity2",
    "r:id",
    "r:embed",
    "o:relid",
    "o:title",
];
