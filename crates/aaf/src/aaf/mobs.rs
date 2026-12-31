//! What the clips and sources of a file ask of the mobs they lead to, looked up once for each mob. Many
//! clips can lead to one mob, and a mob can have many slots and its objects many properties.

use std::cell::OnceCell;
use std::collections::HashMap;

use super::ids::{cls, pid};
use super::read::{DataKind, MobId, data_kind, find_class, first_clip, len_of, rate_of, summary_rate};
use super::store::Obj;

/// The mobs of a file by id. A mob is looked into when a clip or source first leads to it.
pub(super) struct Mobs<'a>(HashMap<MobId, (&'a Obj, OnceCell<Box<Mob<'a>>>)>);

impl<'a> Mobs<'a> {
    /// When mobs share an id, the last one counts.
    pub fn new(mobs: &'a [Obj]) -> Mobs<'a> {
        Mobs(mobs.iter().filter_map(|mob| Some((mob.mob_id(pid::MOB_ID)?, (mob, OnceCell::new())))).collect())
    }

    pub fn get(&self, id: &MobId) -> Option<&Mob<'a>> {
        let (obj, mob) = self.0.get(id)?;
        Some(mob.get_or_init(|| Box::new(Mob::new(obj))))
    }
}

pub(super) struct Mob<'a> {
    pub obj: &'a Obj,
    /// The stored name.
    pub name: Option<&'a [u8]>,
    /// The slots by id; the first one of each id.
    pub slots: HashMap<u32, Slot<'a>>,
    /// How many slots have sound, counting every slot.
    pub sound_slots: usize,
    /// The first timecode in the slots.
    pub timecode: Option<Timecode>,
    pub descriptor: Option<Descriptor<'a>>,
}

impl<'a> Mob<'a> {
    fn new(obj: &'a Obj) -> Mob<'a> {
        let slots = obj.objs(pid::SLOTS);
        Mob {
            obj,
            name: obj.data(pid::MOB_NAME),
            slots: slots_by_id(obj).into_iter().map(|(id, slot)| (id, Slot::new(slot))).collect(),
            sound_slots: slots.iter().filter(|s| s.strong(pid::SEGMENT).is_some_and(|g| data_kind(g) == DataKind::Sound)).count(),
            timecode: slots.iter().find_map(Timecode::of),
            descriptor: obj.strong(pid::ESSENCE_DESCRIPTION).map(Descriptor::new),
        }
    }

    /// The edit rate of the slot `id`.
    pub fn rate_of_slot(&self, id: u32) -> Option<(i64, i64)> {
        self.slots.get(&id)?.rate
    }
}

/// The slots of `mob` by id. When slots share an id, the first one counts.
pub(super) fn slots_by_id(mob: &Obj) -> HashMap<u32, &Obj> {
    let mut slots = HashMap::new();
    for slot in mob.objs(pid::SLOTS) {
        if let Some(id) = slot.u32(pid::SLOT_ID) {
            slots.entry(id).or_insert(slot);
        }
    }
    slots
}

pub(super) struct Slot<'a> {
    pub rate: Option<(i64, i64)>,
    /// The physical track number.
    pub track: Option<u32>,
    pub segment: Option<Segment<'a>>,
}

impl<'a> Slot<'a> {
    fn new(slot: &'a Obj) -> Slot<'a> {
        Slot {
            rate: rate_of(slot, pid::EDIT_RATE),
            track: slot.u32(pid::PHYSICAL_TRACK_NUMBER),
            segment: slot.strong(pid::SEGMENT).map(|segment| Segment {
                kind: data_kind(segment),
                length: len_of(segment),
                clip: first_clip(segment).map(Reference::new),
            }),
        }
    }
}

pub(super) struct Segment<'a> {
    pub kind: DataKind,
    pub length: i64,
    /// The first source clip in it.
    pub clip: Option<Reference<'a>>,
}

/// What a source clip points at.
pub(super) struct Reference<'a> {
    pub mob: Option<&'a MobId>,
    pub slot: Option<u32>,
    pub start: i64,
}

impl<'a> Reference<'a> {
    fn new(clip: &'a Obj) -> Reference<'a> {
        Reference {
            mob: clip.data(pid::SOURCE_ID).and_then(|id| id.try_into().ok()),
            slot: clip.u32(pid::SOURCE_MOB_SLOT_ID),
            start: clip.i64(pid::START_TIME).unwrap_or(0),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Timecode {
    pub start: i64,
    /// Whole frames a second.
    pub fps: i64,
    /// The edit rate of its slot.
    pub rate: Option<(i64, i64)>,
}

impl Timecode {
    fn of(slot: &Obj) -> Option<Timecode> {
        let timecode = find_class(slot.strong(pid::SEGMENT)?, cls::TIMECODE)?;
        Some(Timecode {
            start: timecode.i64(pid::TC_START).unwrap_or(0),
            fps: timecode.u16(pid::TC_FPS).unwrap_or(25).max(1).into(),
            rate: rate_of(slot, pid::EDIT_RATE),
        })
    }
}

pub(super) struct Descriptor<'a> {
    pub obj: &'a Obj,
    /// Whether it says that its mob is a file: it has a sample rate or a locator.
    pub of_file: bool,
    /// The first locator's URL, as stored.
    pub url: Option<&'a [u8]>,
    pub rate: Option<(i64, i64)>,
    pub length: Option<i64>,
    pub channels: Option<u32>,
    pub bits: Option<u32>,
    /// The audio sample rate, or the one in the summary.
    pub audio_rate: Option<u32>,
    pub layout: Option<u8>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl<'a> Descriptor<'a> {
    fn new(obj: &'a Obj) -> Descriptor<'a> {
        Descriptor {
            obj,
            of_file: obj.get(pid::SAMPLE_RATE).is_some() || obj.get(pid::LOCATOR).is_some(),
            url: obj.objs(pid::LOCATOR).iter().find_map(|locator| locator.data(pid::URL_STRING)),
            rate: rate_of(obj, pid::SAMPLE_RATE),
            length: obj.i64(pid::FILE_LENGTH),
            channels: obj.u32(pid::CHANNELS),
            bits: obj.u32(pid::QUANTIZATION_BITS),
            audio_rate: rate_of(obj, pid::AUDIO_SAMPLING_RATE).map(|(num, den)| (num / den) as u32).or_else(|| summary_rate(obj)),
            layout: obj.u8(pid::FRAME_LAYOUT),
            width: obj.u32(pid::STORED_WIDTH),
            height: obj.u32(pid::STORED_HEIGHT),
        }
    }
}
