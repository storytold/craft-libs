//! Picture bullets (`w:numPicBullet`, ECMA-376 Part 1 §17.9.20), which the model doesn't hold:
//! a level shows its text's glyph instead. So that a save doesn't lose them, the reader keeps each
//! bullet's markup and the parts it needs (as for an embedded object, see `read::embed`) and which
//! list levels name it, in `Document::passthrough` under [`PICTURE_BULLETS`]. A level keeps its
//! picture while its number format, text and font are as read: one given another bullet or a
//! number since then is written without it. A list restarted since then has copies of the levels of
//! the list it was made from, and shows their pictures.

use std::collections::{BTreeMap, BTreeSet};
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
    /// The `w:num`s of the file: any other was made since.
    pub nums: BTreeSet<u32>,
}

/// What a level must still have for its picture to be the one read.
fn print(l: &Level) -> String {
    let c = &l.chr;
    let themes = (&c.font_ascii_theme, &c.font_hansi_theme, &c.font_ea_theme, &c.font_cs_theme);
    fingerprint(format_args!("{:?} {:?} {:?} {themes:?}", l.format, l.text, (&c.font, &c.font_ea, &c.font_cs)))
}

impl PictureBullets {
    /// Level `i` of `list` shows bullet `id`, if any; none when that bullet wasn't kept. Said again
    /// of the same level (a file can define it twice), the last one counts, as for the level itself.
    pub fn link(&mut self, list: ListId, i: usize, level: &Level, id: Option<u32>) {
        match id.filter(|id| self.bullets.contains_key(id)) {
            Some(id) => self.levels.insert((list, i), (id, print(level))),
            None => self.levels.remove(&(list, i)),
        };
    }

    /// The bullet level `i` of `list` shows, while it is as read.
    pub fn of(&self, list: ListId, i: usize, level: &Level) -> Option<u32> {
        self.levels.get(&(list, i)).filter(|(_, p)| *p == print(level)).map(|(id, _)| *id)
    }

    /// [`PictureBullets::of`] for a level `num` defines itself. A `num` the file didn't have was made
    /// by restarting another one of its abstract list, `siblings`, and has copies of its levels.
    pub fn of_num(&self, num: u32, i: usize, level: &Level, mut siblings: impl Iterator<Item = u32>) -> Option<u32> {
        if self.nums.contains(&num) {
            return self.of(ListId::Num(num), i, level);
        }
        siblings.find_map(|n| self.of(ListId::Num(n), i, level))
    }

    /// The picture bullets kept in `doc`: `B\tid\tmarkup` per bullet, then `R\tid\trelationship
    /// id\ttype\ttarget\tI|E` per relationship of its markup (`E`: an external URL), then
    /// `A|N\tlist id\tlevel\tbullet id\tprint` per level (`A`: of an abstract list, `N`: of a
    /// `w:num`), and `L\tlist id` per `w:num` of the file.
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
                ["L", id] => out.nums.extend(num(id)),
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
        for id in &self.nums {
            s.push_str(&format!("L\t{id}\n"));
        }
        doc.passthrough.insert(PICTURE_BULLETS.into(), Arc::new(s.into_bytes()));
    }
}
