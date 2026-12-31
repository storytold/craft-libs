//! What a host's fonts are tested with (feature `test-support`): the inputs of acceptance tests 1 to 3 of
//! storytold/craft-contrib RFC-0034, for this crate's tests and those of every app that takes a
//! host's font indexes. Made in memory from one small font of this repository, the same every
//! time; nothing here is fetched.
//!
//! An app runs [`refused_indexes`], [`index`] and [`face_cases`] through its own code: the call that takes the
//! host's indexes, the text that asks for a face, and the call that settles the fetched bytes.
//! Every case has families of its own, so one case's face can't stand in for another's in a font
//! database that a whole test process shares.

use serde_json::{Value, json};

use crate::sha256_hex;

/// The style to set type in: every family here has it.
pub const STYLE: &str = "Regular";
/// A style no index here lists: type set in it fetches nothing.
pub const UNLISTED_STYLE: &str = "Bold";
/// The families [`refused_indexes`] list, none of which a build may list afterwards: the one with the bad
/// entry, and a valid one beside it.
pub const REFUSED_FAMILIES: [&str; 2] = ["Craft Fixture Refused", "Craft Fixture Beside"];

/// The outlines of [`font`]: `craft-fonts-build`'s 11-glyph test font.
const TINY: &[u8] = include_bytes!("../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");

/// An index a build must refuse whole ([`refused_indexes`]).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RefusedIndex {
    /// What is wrong with it, for a test's message.
    pub what: &'static str,
    /// The index, JSON.
    pub index: Vec<u8>,
}

/// A face a host lists and the file it serves for it ([`face_cases`]).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FaceCase {
    /// What the case is, for a test's message.
    pub what: &'static str,
    /// The host's index, JSON: valid, and it lists `family` alone, in [`STYLE`].
    pub index: Vec<u8>,
    /// The family to set type in.
    pub family: String,
    /// The PostScript name the index gives the face.
    pub postscript: String,
    /// The one URL the index gives for the file.
    pub url: String,
    /// What the host serves at `url`.
    pub served: Vec<u8>,
    /// Whether the build uses the face. When not, nothing in `served` is used.
    pub accepted: bool,
}

/// Acceptance test 2: a valid index of `family` in [`STYLE`], its file [`font`]`(family, postscript)`. It also
/// lists a Light of the family and a second family, `family` with " Beside" after it, each with a URL
/// of its own, so a build that fetches more than the face type uses asks for more than one.
pub fn index(family: &str, postscript: &str) -> Vec<u8> {
    let mut v = index_of(family, postscript, &font(family, postscript));
    let light = format!("{postscript}Light");
    let mut more = index_of(family, &light, &font(family, &light));
    more["families"][0]["files"][0]["weight"] = json!(300);
    let beside = format!("{postscript}Beside");
    let second = index_of(&format!("{family} Beside"), &beside, &font(&format!("{family} Beside"), &beside));
    push(&mut v["families"][0]["files"], &more["families"][0]["files"]);
    push(&mut v["families"], &second["families"]);
    v.to_string().into_bytes()
}

/// Adds the items of the array `more` to the array `to`.
fn push(to: &mut Value, more: &Value) {
    if let (Some(to), Some(more)) = (to.as_array_mut(), more.as_array()) {
        to.extend(more.iter().cloned());
    }
}

/// Acceptance test 1: each of these is refused, and adds none of [`REFUSED_FAMILIES`]. Each is a
/// valid index but for one thing, and lists a second, valid family, so a build that only leaves
/// the bad entry out fails.
///
/// The sha256 here is a file's in the index. That an index given by URL has the sha256 the host
/// gave with it is for the build that fetches it to test.
pub fn refused_indexes() -> Vec<RefusedIndex> {
    let [bad, beside] = REFUSED_FAMILIES;
    let bytes = font(bad, "CraftFixtureRefused-Regular");
    let with = |what, edit: &dyn Fn(&mut Value)| {
        let mut v = index_of(bad, "CraftFixtureRefused-Regular", &bytes);
        push(&mut v["families"], &index_of(beside, "CraftFixtureBeside-Regular", &bytes)["families"]);
        edit(&mut v);
        RefusedIndex { what, index: v.to_string().into_bytes() }
    };
    let file = |v: &mut Value, key: &str, to: Value| v["families"][0]["files"][0][key] = to;
    vec![
        with("a sha256 that is too short", &|v| file(v, "sha256", json!("0".repeat(63)))),
        with("a sha256 that is not hex", &|v| file(v, "sha256", json!("z".repeat(64)))),
        with("a sha256 in capitals", &|v| file(v, "sha256", json!("A".repeat(64)))),
        with("an http URL", &|v| v["source_info"]["file_urls"] = json!(["http://fonts.example/{path}"])),
        with("a path that leaves its folder", &|v| file(v, "path", json!("../Refused.ttf"))),
        with("an absolute path", &|v| file(v, "path", json!("/Refused.ttf"))),
        with("a path with a backslash", &|v| file(v, "path", json!("a\\Refused.ttf"))),
    ]
}

/// Acceptance test 3: a face that is what its index says is used, and one that is not is refused, by its
/// bytes or, when they have the index's sha256, by the family or PostScript name in the file.
pub fn face_cases() -> Vec<FaceCase> {
    // The index says `listed`; `served` is made from the file it lists.
    let case = |what, name: &str, inside: Option<(&str, &str)>, serve: &dyn Fn(Vec<u8>) -> Vec<u8>, accepted| {
        let family = format!("Craft Fixture {name}");
        let postscript = format!("CraftFixture{name}-Regular");
        let (inner_family, inner_postscript) = inside.unwrap_or((&family, &postscript));
        let listed = font(inner_family, inner_postscript);
        let index = index_of(&family, &postscript, &listed).to_string().into_bytes();
        FaceCase { what, index, url: format!("https://fonts.example/{}", path(&postscript)), served: serve(listed), family, postscript, accepted }
    };
    let as_listed = |bytes: Vec<u8>| bytes;
    vec![
        case("the file the index lists", "Right", None, &as_listed, true),
        case(
            "other bytes of the same size",
            "Changed",
            None,
            &|mut b| {
                if let Some(last) = b.last_mut() {
                    *last ^= 1;
                }
                b
            },
            false,
        ),
        case(
            "a file cut short",
            "Cut",
            None,
            &|mut b| {
                b.pop();
                b
            },
            false,
        ),
        case("a font of another family", "Family", Some(("Craft Fixture Lookalike", "CraftFixtureFamily-Regular")), &as_listed, false),
        case(
            "a font of another PostScript name",
            "Postscript",
            Some(("Craft Fixture Postscript", "CraftFixtureLookalike-Regular")),
            &as_listed,
            false,
        ),
    ]
}

fn path(postscript: &str) -> String {
    format!("fixture/{postscript}.ttf")
}

fn index_of(family: &str, postscript: &str, bytes: &[u8]) -> Value {
    json!({
        "schema": 1, "version": "1.2", "source": "fixture", "commit": "0".repeat(40),
        "source_info": {"id": "fixture", "name": "RFC-0034 fixtures", "file_urls": ["https://fonts.example/{path}"]},
        "families": [{"family": family, "license": "OFL", "files": [{
            "path": path(postscript), "size": bytes.len(), "sha256": sha256_hex(bytes),
            "style": "normal", "weight": 400, "width": 100.0, "axes": [], "postscript": [postscript],
        }]}],
    })
}

/// A static font, upright and of weight 400, that names itself `family`, [`STYLE`] and `postscript`: the glyphs of a
/// small test font under a new `name` table.
pub fn font(family: &str, postscript: &str) -> Vec<u8> {
    let u32_at = |at: usize| TINY.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(0, u32::from_be_bytes) as usize;
    let count = TINY.get(4..6).and_then(|b| b.try_into().ok()).map_or(0, u16::from_be_bytes);
    let names = name_table(&[(1, family), (2, STYLE), (4, family), (6, postscript)]);
    // The directory keeps its order, which is by tag.
    let mut out = TINY.get(..12).unwrap_or_default().to_vec();
    let mut body = Vec::new();
    for entry in (0..usize::from(count)).map(|i| 12 + 16 * i) {
        let tag = TINY.get(entry..entry + 4).unwrap_or_default();
        let start = u32_at(entry + 8);
        let table = if tag == b"name" { &names[..] } else { TINY.get(start..start + u32_at(entry + 12)).unwrap_or_default() };
        out.extend_from_slice(tag);
        out.extend(checksum(table).to_be_bytes());
        out.extend(((12 + 16 * usize::from(count) + body.len()) as u32).to_be_bytes());
        out.extend((table.len() as u32).to_be_bytes());
        body.extend_from_slice(table);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    out.extend(body);
    out
}

/// A format 0 `name` table of `names` (ID, text), in ID order, for Windows in US English.
fn name_table(names: &[(u16, &str)]) -> Vec<u8> {
    let mut records = Vec::new();
    let mut text = Vec::new();
    for (id, name) in names {
        let encoded: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, *id, encoded.len() as u16, text.len() as u16] {
            records.extend(n.to_be_bytes());
        }
        text.extend(encoded);
    }
    let mut table: Vec<u8> = [0, names.len() as u16, 6 + records.len() as u16].into_iter().flat_map(u16::to_be_bytes).collect();
    table.extend(records);
    table.extend(text);
    table
}

/// An sfnt table's checksum: its big-endian 32-bit words added up, the last one padded with zeros.
fn checksum(table: &[u8]) -> u32 {
    table.chunks(4).fold(0, |sum, word| {
        let mut padded = [0; 4];
        padded.iter_mut().zip(word).for_each(|(to, from)| *to = *from);
        sum.wrapping_add(u32::from_be_bytes(padded))
    })
}
