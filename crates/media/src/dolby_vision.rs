//! What a Dolby Vision decoder configuration record says about a stream: its profile, level and
//! layers, and what its base layer shows as without the Dolby Vision metadata.
//!
//! Every container that carries Dolby Vision stores the same record (ISO BMFF in a `dvcC`, `dvvC`
//! or `dvwC` box, Matroska in a block addition mapping), so this module needs no container
//! feature. [`DolbyVisionSummary`] is the one place the record's fields are decoded and its base
//! layer classified; `isobmff::DolbyVisionConfig`, which keeps an ISO BMFF record byte for byte,
//! reads its fields through it.

#![warn(missing_docs)]

/// The four-character code under which each container marks the configuration record: `dvcC`,
/// `dvvC` and `dvwC`. ISO BMFF keeps the record in a box of each name and Matroska registers the
/// same codes as Block Additional Mappings, so both readers match one list. Only those readers use
/// it, so it is built only with one of them.
#[cfg(any(feature = "isobmff", feature = "matroska"))]
pub(crate) const RECORD_TYPES: [[u8; 4]; 3] = [*b"dvcC", *b"dvvC", *b"dvwC"];

/// The fields of a Dolby Vision decoder configuration record that say what the stream is: the
/// record's first five bytes, after its version. It is `Copy` and small, so stream information
/// can carry it without the record.
///
/// `#[non_exhaustive]`: read one from a record with [`from_record`](Self::from_record).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DolbyVisionSummary {
    /// The Dolby Vision profile (5, 7, 8, 9, 10, 20, …), 7 bits.
    pub profile: u8,
    /// The level, 6 bits.
    pub level: u8,
    /// The stream carries reference processing unit (RPU) metadata.
    pub rpu_present: bool,
    /// The stream carries an enhancement layer.
    pub el_present: bool,
    /// The stream carries a base layer.
    pub bl_present: bool,
    /// The base layer's signal compatibility ID as the record states it, 4 bits;
    /// [`base_layer`](Self::base_layer) says what it means.
    pub bl_signal_compatibility_id: u8,
}

impl DolbyVisionSummary {
    /// The shortest record read: the bytes up to and including the compatibility ID.
    pub const MIN_RECORD_LEN: usize = 5;
    /// The longest record read: 24 bytes, the record's size in every file observed.
    pub const MAX_RECORD_LEN: usize = 24;

    /// The fields of `record`, a configuration record as a container stores it. `None` when it is
    /// shorter than [`MIN_RECORD_LEN`](Self::MIN_RECORD_LEN) or longer than
    /// [`MAX_RECORD_LEN`](Self::MAX_RECORD_LEN). The bytes after the compatibility ID are not read.
    pub fn from_record(record: &[u8]) -> Option<Self> {
        (Self::MIN_RECORD_LEN..=Self::MAX_RECORD_LEN).contains(&record.len()).then(|| Self::read_head(record))
    }

    /// The fields of a record already known to hold at least
    /// [`MIN_RECORD_LEN`](Self::MIN_RECORD_LEN) bytes. A byte past the end reads as 0 rather than
    /// panicking, which only a shorter record would reach.
    pub(crate) fn read_head(record: &[u8]) -> Self {
        let byte = |i: usize| record.get(i).copied().unwrap_or(0);
        // Bytes 2 and 3: profile (7 bits), level (6 bits), then the RPU, EL and BL present flags.
        let fields = u16::from_be_bytes([byte(2), byte(3)]);
        DolbyVisionSummary {
            profile: (fields >> 9) as u8,
            level: ((fields >> 3) & 0x3F) as u8,
            rpu_present: fields & 4 != 0,
            el_present: fields & 2 != 0,
            bl_present: fields & 1 != 0,
            bl_signal_compatibility_id: byte(4) >> 4,
        }
    }

    /// What the base layer shows as without the Dolby Vision metadata, from its compatibility ID
    /// (Dolby's "Dolby Vision Profiles and Levels"). A stream without a base layer is
    /// [`BaseLayer::None`], whatever ID it states.
    pub fn base_layer(&self) -> BaseLayer {
        if !self.bl_present {
            return BaseLayer::None;
        }
        match self.bl_signal_compatibility_id {
            0 => BaseLayer::None,
            1 => BaseLayer::Hdr10,
            2 => BaseLayer::Sdr,
            4 => BaseLayer::Hlg,
            6 => BaseLayer::UltraHdBlurayHdr,
            id @ (3 | 5 | 7 | 15) => BaseLayer::Reserved(id),
            id => BaseLayer::Unlisted(id),
        }
    }

    /// True only for a base layer known to display without the Dolby Vision metadata: HDR10, SDR,
    /// HLG or Ultra HD Blu-ray HDR. False for none (profile 5's compatibility ID 0, or no base
    /// layer) and for a reserved or unlisted ID, whose meaning Dolby hasn't published, so there
    /// false means unknown rather than incompatible. craft-media only reports this; refusing a
    /// stream is the application's decision.
    pub fn base_layer_compatible(&self) -> bool {
        matches!(self.base_layer(), BaseLayer::Hdr10 | BaseLayer::Sdr | BaseLayer::Hlg | BaseLayer::UltraHdBlurayHdr)
    }

    /// "8.4 (HLG base layer)": the profile and the base layer signal compatibility ID, the way
    /// Dolby numbers a configuration (8.1, 8.2, 8.4), then the [`name`](BaseLayer::name) of its
    /// [`base_layer`](Self::base_layer) in brackets, as `translate` gives it. An app uses that
    /// name as its translation key; `String::from` keeps it English. The caption an app shows the
    /// label under, such as "Dolby Vision", is the app's.
    pub fn label(&self, translate: impl FnOnce(&'static str) -> String) -> String {
        format!("{}.{} ({})", self.profile, self.bl_signal_compatibility_id, translate(self.base_layer().name()))
    }
}

/// What a Dolby Vision stream's base layer shows as without the Dolby Vision metadata: the meaning
/// of its signal compatibility ID.
///
/// `#[non_exhaustive]`: Dolby may assign the reserved and unlisted IDs, so a `match` needs a `_`
/// arm.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BaseLayer {
    /// No base layer that shows on its own: compatibility ID 0 (profile 5, whose base layer needs
    /// the metadata to show), or a stream with no base layer at all.
    None,
    /// HDR10 (compatibility ID 1).
    Hdr10,
    /// SDR (compatibility ID 2).
    Sdr,
    /// HLG (compatibility ID 4).
    Hlg,
    /// Ultra HD Blu-ray HDR (compatibility ID 6).
    UltraHdBlurayHdr,
    /// An ID Dolby reserves (3, 5, 7 and 15).
    Reserved(u8),
    /// An ID Dolby does not list: 8 to 14, or one wider than the record's 4 bits, which only a
    /// deserialized summary can hold.
    Unlisted(u8),
}

impl BaseLayer {
    /// Every [`name`](Self::name), one per kind of base layer: the keys
    /// [`DolbyVisionSummary::label`] can ask an app to translate, for its catalogue. A reserved
    /// or unlisted ID's name leaves the ID out, so any one stands for its kind.
    pub const NAMES: [&'static str; 7] = [
        Self::None.name(),
        Self::Hdr10.name(),
        Self::Sdr.name(),
        Self::Hlg.name(),
        Self::UltraHdBlurayHdr.name(),
        Self::Reserved(3).name(),
        Self::Unlisted(8).name(),
    ];

    /// The base layer's English name, such as "HLG base layer", which an app uses as its
    /// translation key; `String::from` keeps it English. Each kind has its own name; a reserved
    /// or unlisted base layer's name leaves out its ID, which
    /// [`DolbyVisionSummary::label`] shows beside it.
    pub const fn name(self) -> &'static str {
        // Every variant is named, with no `_` arm, so a variant added later doesn't compile
        // without a name, and no app has to show it as unlisted until it adds one.
        match self {
            BaseLayer::None => "no compatible base layer",
            BaseLayer::Hdr10 => "HDR10 base layer",
            BaseLayer::Sdr => "SDR base layer",
            BaseLayer::Hlg => "HLG base layer",
            BaseLayer::UltraHdBlurayHdr => "Ultra HD Blu-ray HDR base layer",
            BaseLayer::Reserved(_) => "reserved base layer",
            BaseLayer::Unlisted(_) => "unlisted base layer",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(profile: u8, level: u8, rpu_present: bool, el_present: bool, bl_present: bool, bl_signal_compatibility_id: u8) -> DolbyVisionSummary {
        DolbyVisionSummary { profile, level, rpu_present, el_present, bl_present, bl_signal_compatibility_id }
    }

    /// Each field comes from its own bits of bytes 2 to 4, whatever the neighbouring bits hold.
    /// The records are those of real files and of the ISO BMFF reader's tests.
    #[test]
    fn a_record_reads_its_profile_level_layers_and_compatibility_id() {
        let iphone = [1, 0, 0x10, 0x25, 0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let unread_bits = [&[1, 0, 0x10, 0x25, 0x4F][..], &[0xA5; 19]].concat();
        let rows: [(&[u8], DolbyVisionSummary); 9] = [
            (&iphone, fields(8, 4, true, false, true, 4)),
            (&[1, 0, 0x10, 0x0D, 0x10], fields(8, 1, true, false, true, 1)),
            (&[1, 0, 0x0A, 0x25, 0x00], fields(5, 4, true, false, true, 0)),
            (&[1, 0, 0x28, 0x25, 0x40], fields(20, 4, true, false, true, 4)),
            (&[1, 0, 0x0E, 0x37, 0x60], fields(7, 6, true, true, true, 6)),
            (&[1, 0, 0x12, 0x25, 0x20], fields(9, 4, true, false, true, 2)),
            (&[1, 0, 0x14, 0x25, 0x10], fields(10, 4, true, false, true, 1)),
            // Every field at its widest, beside flags that differ from it.
            (&[1, 0, 0xFF, 0xFA, 0xF0], fields(127, 63, false, true, false, 15)),
            (&unread_bits, fields(8, 4, true, false, true, 4)),
        ];
        for (record, want) in rows {
            assert_eq!(DolbyVisionSummary::from_record(record), Some(want), "{record:02X?}");
        }
    }

    /// The compatibility IDs Dolby lists name their base layer, the others keep their number as
    /// reserved or unlisted, and only HDR10, SDR, HLG and Ultra HD Blu-ray HDR base layers display
    /// without the metadata. A stream without a base layer has none, whatever ID it states.
    #[test]
    fn the_base_layer_follows_the_compatibility_id_and_needs_a_base_layer() {
        let rows = [
            (0, BaseLayer::None),
            (1, BaseLayer::Hdr10),
            (2, BaseLayer::Sdr),
            (3, BaseLayer::Reserved(3)),
            (4, BaseLayer::Hlg),
            (5, BaseLayer::Reserved(5)),
            (6, BaseLayer::UltraHdBlurayHdr),
            (7, BaseLayer::Reserved(7)),
            (8, BaseLayer::Unlisted(8)),
            (9, BaseLayer::Unlisted(9)),
            (10, BaseLayer::Unlisted(10)),
            (11, BaseLayer::Unlisted(11)),
            (12, BaseLayer::Unlisted(12)),
            (13, BaseLayer::Unlisted(13)),
            (14, BaseLayer::Unlisted(14)),
            (15, BaseLayer::Reserved(15)),
        ];
        for (id, want) in rows {
            let dv = fields(8, 4, true, false, true, id);
            assert_eq!(dv.base_layer(), want, "id {id}");
            assert_eq!(dv.base_layer_compatible(), matches!(id, 1 | 2 | 4 | 6), "id {id}");
            let no_bl = DolbyVisionSummary { bl_present: false, ..dv };
            assert_eq!((no_bl.base_layer(), no_bl.base_layer_compatible()), (BaseLayer::None, false), "id {id} without a base layer");
        }
    }

    /// An app shows the name and translates it with the name as the key, so two kinds of base
    /// layer sharing a name would show, and translate, as one. Reserved and unlisted IDs of one
    /// kind share their kind's name.
    #[test]
    fn each_kind_of_base_layer_has_its_own_name() {
        let layers: Vec<BaseLayer> = (0..=15).map(|id| fields(8, 4, true, false, true, id).base_layer()).collect();
        for a in &layers {
            assert!(!a.name().is_empty(), "{a:?}");
            for b in &layers {
                let same_kind = std::mem::discriminant(a) == std::mem::discriminant(b);
                assert_eq!(a.name() == b.name(), same_kind, "{a:?} and {b:?}");
            }
        }
    }

    /// An app lists [`BaseLayer::NAMES`] as its translation keys, so a name a label can ask for
    /// that the list leaves out would show untranslated, and one the list has that no label asks
    /// for would sit unused in every catalogue.
    #[test]
    fn the_names_are_exactly_those_a_label_asks_to_translate() {
        let mut asked = std::collections::BTreeSet::new();
        for (bl_present, id) in (0..=15).map(|id| (true, id)).chain([(false, 1)]) {
            fields(8, 4, true, false, bl_present, id).label(|name| {
                asked.insert(name);
                String::new()
            });
        }
        assert_eq!(asked, BaseLayer::NAMES.into_iter().collect());
    }

    /// The label is the profile, a dot, the stated compatibility ID and, in brackets, what
    /// `translate` gave for the base layer's name, asked once. A stream without a base layer is
    /// named as one, while the label keeps the ID it states.
    #[test]
    fn a_label_is_the_configuration_number_and_the_translated_base_layer_name() {
        for profile in [5, 8, 20] {
            for id in 0..=15 {
                for bl_present in [true, false] {
                    let dv = fields(profile, 4, true, false, bl_present, id);
                    let asked = std::cell::RefCell::new(Vec::new());
                    let label = dv.label(|key| {
                        asked.borrow_mut().push(key);
                        format!("translated {key}")
                    });
                    let name = dv.base_layer().name();
                    assert_eq!(asked.into_inner(), [name], "profile {profile}, id {id}, base layer {bl_present}");
                    assert_eq!(label, format!("{profile}.{id} (translated {name})"), "base layer {bl_present}");
                }
            }
        }
    }

    /// An iPhone's HLG recording, profile 8 with compatibility ID 4, gets the English label
    /// FilmCraft and EffectCraft show their users for it, which this label must match.
    #[test]
    fn an_iphone_hlg_recording_is_labelled_8_4_hlg_base_layer_in_english() {
        let iphone = DolbyVisionSummary::from_record(&[1, 0, 0x10, 0x25, 0x40]).expect("a 5-byte record");
        assert_eq!(iphone.label(String::from), "8.4 (HLG base layer)");
    }
}
