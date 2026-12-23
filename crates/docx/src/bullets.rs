//! Picture bullets (`w:numPicBullet`, ECMA-376 Part 1 §17.9.20), which the model doesn't hold:
//! a level shows its text's glyph instead. So that a save doesn't lose them, the reader keeps each
//! bullet's markup and the parts it needs (as for an embedded object, see `read::embed`) and which
//! list levels name it, in `Document::passthrough` under [`PICTURE_BULLETS`]. A level keeps its
//! picture while its number format, text and font are as read: one given another bullet or a
//! number since then is written without it.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_wordmodel::Document;
use craft_wordmodel::graphic::{Embedded, EmbeddedRef};
use craft_wordmodel::numbering::Level;

use crate::package::{MAX_EMBEDDED_RELS, fingerprint, manifest_field_ok};

/// `Document::passthrough` key for the picture bullets (see [`PictureBullets::parse`]). Not a
/// package part: WordCraft's own bookkeeping.
pub(crate) const PICTURE_BULLETS: &str = "wordcraft:numbering.pictures";
/// Most picture bullets kept from one file.
pub(crate) const MAX_PICTURE_BULLETS: usize = 1024;

/// The list a level belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ListId {
    Abstract(u32),
    /// A level a `w:num` defines itself (`w:lvlOverride/w:lvl`).
    Num(u32),
}

/// The picture bullets of a file and the levels that show them.
#[derive(Default)]
pub(crate) struct PictureBullets {
    /// `w:numPicBulletId` → the bullet's markup and relationships.
    pub bullets: BTreeMap<u32, Embedded>,
    /// List and level index → the bullet's id and the level's [`print`] when read.
    levels: BTreeMap<(ListId, usize), (u32, String)>,
}

/// What a level must still have for its picture to be the one read.
fn print(l: &Level) -> String {
    fingerprint(format_args!("{:?} {:?} {:?}", l.format, l.text, l.chr.font))
}

impl PictureBullets {
    /// Level `i` of `list` shows bullet `id`. Ignored when that bullet wasn't kept.
    pub fn link(&mut self, list: ListId, i: usize, level: &Level, id: u32) {
        if self.bullets.contains_key(&id) {
            self.levels.insert((list, i), (id, print(level)));
        }
    }

    /// The bullet level `i` of `list` shows, while it is as read.
    pub fn of(&self, list: ListId, i: usize, level: &Level) -> Option<u32> {
        self.levels.get(&(list, i)).filter(|(_, p)| *p == print(level)).map(|(id, _)| *id)
    }

    /// The picture bullets kept in `doc`: `B\tid\tmarkup` per bullet, then `R\tid\trelationship
    /// id\ttype\ttarget\tI|E` per relationship of its markup (`E`: an external URL), then
    /// `A|N\tlist id\tlevel\tbullet id\tprint` per level (`A`: of an abstract list, `N`: of a
    /// `w:num`).
    pub fn parse(doc: &Document) -> PictureBullets {
        let mut out = PictureBullets::default();
        let Some(kept) = doc.passthrough.get(PICTURE_BULLETS) else { return out };
        for line in String::from_utf8_lossy(kept).lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let num = |s: &str| s.parse::<u32>().ok();
            match f.as_slice() {
                ["B", id, xml] if out.bullets.len() < MAX_PICTURE_BULLETS => {
                    if let Some(id) = num(id) {
                        out.bullets.insert(id, Embedded { xml: (*xml).to_string(), refs: Vec::new() });
                    }
                }
                ["R", id, rid, kind, target, mode] => {
                    if let Some(b) = num(id).and_then(|id| out.bullets.get_mut(&id))
                        && b.refs.len() < MAX_EMBEDDED_RELS
                    {
                        b.refs.push(EmbeddedRef {
                            id: (*rid).to_string(),
                            kind: (*kind).to_string(),
                            target: (*target).to_string(),
                            external: *mode == "E",
                        });
                    }
                }
                [list @ ("A" | "N"), id, level, bullet, print] => {
                    if let (Some(id), Some(level), Some(bullet)) = (num(id), num(level), num(bullet)) {
                        let list = if *list == "A" { ListId::Abstract(id) } else { ListId::Num(id) };
                        out.levels.insert((list, level as usize), (bullet, (*print).to_string()));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Keep these bullets in `doc` for [`PictureBullets::parse`].
    pub fn keep(&self, doc: &mut Document) {
        if self.bullets.is_empty() {
            return;
        }
        let mut s = String::new();
        for (id, b) in &self.bullets {
            // One line per bullet: the same characters, as references.
            let xml = b.xml.replace('\t', "&#9;").replace('\n', "&#10;").replace('\r', "&#13;");
            s.push_str(&format!("B\t{id}\t{xml}\n"));
            for r in b.refs.iter().filter(|r| [&r.id, &r.kind, &r.target].iter().all(|f| manifest_field_ok(f))) {
                s.push_str(&format!("R\t{id}\t{}\t{}\t{}\t{}\n", r.id, r.kind, r.target, if r.external { "E" } else { "I" }));
            }
        }
        for ((list, level), (bullet, print)) in &self.levels {
            let (kind, id) = match list {
                ListId::Abstract(id) => ("A", id),
                ListId::Num(id) => ("N", id),
            };
            s.push_str(&format!("{kind}\t{id}\t{level}\t{bullet}\t{print}\n"));
        }
        doc.passthrough.insert(PICTURE_BULLETS.into(), Arc::new(s.into_bytes()));
    }
}
