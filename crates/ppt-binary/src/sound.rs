//! Embedded sounds: [MS-PPT]'s `SoundCollectionContainer` in the document. Each `SoundContainer`
//! holds a name, an extension, an id that `SoundIdRef`s point at, and WAV or AIFF data.

use std::collections::HashMap;
use std::sync::Arc;

use craft_pptx::{MediaId, Presentation};

use crate::doc::{cstring_units, rt};
use crate::record::Rec;
use crate::write::{atom, container};

const SOUND_COLLECTION: u16 = 0x07E4;
const SOUND_COLLECTION_ATOM: u16 = 0x07E5;
const SOUND: u16 = 0x07E6;
const SOUND_DATA_BLOB: u16 = 0x07E7;

/// Sounds read from or written to one collection at most.
const MAX_SOUNDS: usize = 10_000;
/// Longest sound name written, in UTF-16 units.
const MAX_NAME: usize = 255;

/// The extension and content type of WAV or AIFF data, from its header.
fn format(data: &[u8]) -> Option<(&'static str, &'static str)> {
    match (data.get(0..4)?, data.get(8..12)?) {
        (b"RIFF", b"WAVE") => Some((".wav", "audio/wav")),
        (b"FORM", b"AIFF" | b"AIFC") => Some((".aif", "audio/aiff")),
        _ => None,
    }
}

fn text(r: &Rec) -> String {
    String::from_utf16_lossy(&cstring_units(r.data).collect::<Vec<u16>>())
}

/// The document's sounds by id, added to the presentation as media the first time one is used.
pub(crate) struct Library<'a> {
    by_id: HashMap<u32, Rec<'a>>,
    added: HashMap<u32, Option<MediaId>>,
}

impl<'a> Library<'a> {
    pub fn new(document: &Rec<'a>) -> Self {
        let mut by_id = HashMap::new();
        let sounds = document.child(SOUND_COLLECTION).into_iter().flat_map(|c| c.children_of(SOUND).take(MAX_SOUNDS).collect::<Vec<_>>());
        for s in sounds {
            let id = s.children().find(|r| r.kind == rt::CSTRING && r.instance == 2).and_then(|r| text(&r).trim().parse::<u32>().ok());
            // The first sound with an id wins.
            if let Some(id) = id.filter(|&id| id != 0) {
                by_id.entry(id).or_insert(s);
            }
        }
        Library { by_id, added: HashMap::new() }
    }

    /// The media for sound `id`, `None` when there is no such sound or it holds no data.
    pub fn media(&mut self, p: &mut Presentation, id: u32) -> Option<MediaId> {
        if let Some(m) = self.added.get(&id) {
            return *m;
        }
        let m = self.by_id.get(&id).and_then(|s| {
            let data = s.child(SOUND_DATA_BLOB).map(|b| b.data).filter(|d| !d.is_empty())?;
            let string = |instance: u16| s.children().find(|r| r.kind == rt::CSTRING && r.instance == instance).map(|r| text(&r));
            let ext = string(1).unwrap_or_default().to_ascii_lowercase();
            let (ext, content_type) = format(data).unwrap_or(if ext.contains("aif") { (".aif", "audio/aiff") } else { (".wav", "audio/wav") });
            let name = string(0).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("sound{id}"));
            p.add_media(&format!("{name}{ext}"), content_type, data.to_vec())
        });
        self.added.insert(id, m);
        m
    }
}

/// The sounds a written file holds, numbered from 1 in the order they are first used.
#[derive(Default)]
pub(crate) struct Collection {
    sounds: Vec<(MediaId, Arc<Vec<u8>>, &'static str, String)>,
}

impl Collection {
    /// The sound id for media `m`, `None` when it isn't embedded WAV or AIFF data or the
    /// collection is full.
    pub fn id(&mut self, p: &Presentation, m: MediaId) -> Option<u32> {
        if let Some(i) = self.sounds.iter().position(|s| s.0 == m) {
            return Some(i as u32 + 1);
        }
        let item = p.media(m).filter(|i| i.link.is_none())?;
        let (ext, _) = format(&item.data)?;
        if self.sounds.len() >= MAX_SOUNDS {
            return None;
        }
        let stem = item.name.rsplit_once('.').map_or(item.name.as_str(), |(s, _)| s);
        self.sounds.push((m, item.data.clone(), ext, stem.to_string()));
        Some(self.sounds.len() as u32)
    }

    /// The `SoundCollectionContainer`, `None` when no sound is used.
    pub fn container(&self) -> Option<Vec<u8>> {
        if self.sounds.is_empty() {
            return None;
        }
        // Cut by UTF-16 units, never inside a surrogate pair.
        let utf16 = |s: &str| crate::write::utf16_cut(s, MAX_NAME).0.into_iter().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let mut kids = vec![atom(SOUND_COLLECTION_ATOM, 0, &(self.sounds.len() as u32).to_le_bytes())];
        for (i, (_, data, ext, name)) in self.sounds.iter().enumerate() {
            kids.push(container(
                SOUND,
                0,
                &[
                    atom(rt::CSTRING, 0, &utf16(name)),
                    atom(rt::CSTRING, 1, &utf16(ext)),
                    atom(rt::CSTRING, 2, &utf16(&(i + 1).to_string())),
                    atom(SOUND_DATA_BLOB, 0, data),
                ],
            ));
        }
        Some(container(SOUND_COLLECTION, 5, &kids))
    }
}
