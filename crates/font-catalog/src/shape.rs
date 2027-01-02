//! Shape a run with its source clusters and surrounding text context.

use std::collections::HashSet;
use std::ops::Range;
use std::str::FromStr;

use harfrust::{Buffer, ClusterLevel, Direction, Feature, Font, Language, ShapeOptions, ShaperFont, Tag, shape};

use crate::FaceData;
use crate::plan_cache::ShapePlanCache;

/// The direction a run is shaped in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunDirection {
    LeftToRight,
    RightToLeft,
    TopToBottom,
    BottomToTop,
}

impl RunDirection {
    fn to_shaper(self) -> Direction {
        match self {
            Self::LeftToRight => Direction::LeftToRight,
            Self::RightToLeft => Direction::RightToLeft,
            Self::TopToBottom => Direction::TopToBottom,
            Self::BottomToTop => Direction::BottomToTop,
        }
    }
}

/// The language of a run, parsed from a tag such as `sr-Latn`. Case does not matter, and `_` counts as `-`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RunLanguage(Language);

/// The text is empty or has a character that no language tag has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a language tag can't be empty and has only ASCII letters, digits, hyphens and underscores")]
pub struct RunLanguageError;

impl FromStr for RunLanguage {
    type Err = RunLanguageError;

    fn from_str(tag: &str) -> Result<Self, Self::Err> {
        if !tag.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
            return Err(RunLanguageError);
        }
        Language::new(tag).map(Self).ok_or(RunLanguageError)
    }
}

/// An OpenType feature set to a value over some of the source text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RunFeature {
    /// The feature's tag, for example `*b"liga"`.
    pub tag: [u8; 4],
    /// 0 turns the feature off and 1 turns it on. A larger value picks an alternate.
    pub value: u32,
    /// The source bytes that the feature applies to, without the end. A grapheme cluster, such as a letter with its
    /// marks, has the feature when its first character starts in the range. In a run with
    /// [`RunInput::character_clusters`] each character has it on its own.
    pub range: Range<usize>,
}

impl RunFeature {
    /// The feature `tag` at `value` over the whole run.
    pub fn new(tag: [u8; 4], value: u32) -> Self {
        Self { tag, value, range: 0..usize::MAX }
    }

    /// The same feature over the source bytes `range` only.
    pub fn over(self, range: Range<usize>) -> Self {
        Self { range, ..self }
    }

    /// The feature as the shaper takes it. Its clusters are 32-bit, and its end is left out too.
    fn to_shaper(&self) -> Feature {
        let cluster = |offset: usize| u32::try_from(offset).unwrap_or(u32::MAX);
        Feature { tag: Tag::new(&self.tag), value: self.value, start: cluster(self.range.start), end: cluster(self.range.end) }
    }
}

/// The features as the shaper takes them. It applies a feature over the whole run before those with a range, so the
/// earlier settings of the same feature are left out.
fn features_to_shaper(features: &[RunFeature]) -> Vec<Feature> {
    let mut whole_run = HashSet::new();
    let mut kept: Vec<Feature> = Vec::with_capacity(features.len());
    for feature in features.iter().rev().map(RunFeature::to_shaper) {
        if whole_run.contains(&feature.tag) {
            continue;
        }
        if (feature.start, feature.end) == (Feature::GLOBAL_START, Feature::GLOBAL_END) {
            whole_run.insert(feature.tag);
        }
        kept.push(feature);
    }
    kept.reverse();
    kept
}

/// Parameters for a single directional run. Text is in logical order and `source_start` is its
/// byte offset in the complete source. Context influences joining but emits no glyphs.
pub struct RunInput<'a> {
    /// Text in this run.
    pub text: &'a str,
    /// Its byte offset in the complete source.
    pub source_start: usize,
    /// Text before the run, within the same shaping context.
    pub pre_context: &'a str,
    /// Text after the run, within the same shaping context.
    pub post_context: &'a str,
    /// Direction of shaping.
    pub direction: RunDirection,
    /// Language used for language-specific forms.
    pub language: Option<&'a RunLanguage>,
    /// OpenType features with ranges in source byte coordinates. Of two that set one character, the later wins.
    pub features: &'a [RunFeature],
    /// Use character-level instead of monotone grapheme clusters.
    pub character_clusters: bool,
    /// Uppercase each mapped character without losing its source cluster.
    pub uppercase: bool,
}

/// A glyph in design units, with its source-byte cluster and directional advances and offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunGlyph {
    pub glyph_id: u32,
    pub cluster: u32,
    pub x_advance: i32,
    pub y_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
}

/// Why a run has no glyphs.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ShapeRunError {
    /// A source offset of the run does not fit the shaper's 32-bit clusters.
    #[error("shaping cluster exceeds the 32-bit source offset range")]
    SourceOffset,
    /// The run with its features needs more room or more steps than the shaper allows.
    #[error("the run needs more room or more steps than the shaper allows")]
    Limit,
    /// The shaper did not take the run, for the reason given.
    #[error("the run could not be shaped: {0}")]
    Shaper(String),
}

/// A font face at one variation setting, ready to shape text. It shares the bytes of its
/// [`FaceData`], reads the layout tables once, and keeps its latest shaping plans for the next runs.
/// Several threads can shape with one at the same time.
pub struct ShapingFace {
    font: Font,
    plans: ShapePlanCache,
}

impl ShapingFace {
    /// The face at the axis settings `variations`, in the units of the font's axes. An axis without a
    /// setting has its default, and an axis that the font lacks is ignored. `None` when the face
    /// can't be read or a setting is not a finite number.
    pub fn new(face: &FaceData, variations: impl IntoIterator<Item = ([u8; 4], f32)>) -> Option<Self> {
        // The shaper also opens bare CFF data, which the catalog does not count as a font file.
        face.skrifa()?;
        let font = Font::new(face.blob(), face.index())?;
        let variations: Option<Vec<_>> = variations.into_iter().map(|(tag, value)| value.is_finite().then(|| (Tag::new(&tag), value))).collect();
        let variations = variations?;
        let font = font.instance_builder().variations(variations).build();
        Some(Self { font, plans: ShapePlanCache::default() })
    }

    /// Shape a run. `map_character` applies digit or other character mapping before case conversion;
    /// expansions retain the original byte cluster. The script is the one of the run's first
    /// character that has one.
    pub fn shape_run(&self, input: &RunInput<'_>, mut map_character: impl FnMut(char) -> char) -> Result<Vec<RunGlyph>, ShapeRunError> {
        let mut buffer = Buffer::new();
        // The largest 32-bit number is the end of a feature without an end, so no character can start there.
        let cluster_at = |offset| input.source_start.checked_add(offset).and_then(|n| u32::try_from(n).ok()).filter(|&n| n < u32::MAX);
        for (offset, character) in input.text.char_indices() {
            let cluster = cluster_at(offset).ok_or(ShapeRunError::SourceOffset)?;
            let character = map_character(character);
            if input.uppercase {
                for upper in character.to_uppercase() {
                    buffer.push(upper.into(), cluster);
                }
            } else {
                buffer.push(character.into(), cluster);
            }
        }
        buffer.set_direction(input.direction.to_shaper());
        buffer.guess_segment_properties();
        if input.character_clusters {
            buffer.set_cluster_level(ClusterLevel::Characters);
        }
        let language = input.language.map(|language| &language.0);
        buffer.set_language(language.cloned());
        buffer.set_pre_context(input.pre_context);
        buffer.set_post_context(input.post_context);
        let features = features_to_shaper(input.features);
        let plan = self.plans.get_or_create(&self.font, buffer.direction(), buffer.script(), language, &features);
        let options = ShapeOptions::new().features(&features).plan(Some(&plan));
        shape(&ShaperFont::new(&self.font), &mut buffer, options).map_err(|e| ShapeRunError::Shaper(e.to_string()))?;
        if !buffer.allocation_successful() {
            return Err(ShapeRunError::Limit);
        }
        Ok(buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, pos)| RunGlyph {
                glyph_id: info.glyph_id,
                cluster: info.cluster,
                x_advance: pos.x_advance,
                y_advance: pos.y_advance,
                x_offset: pos.x_offset,
                y_offset: pos.y_offset,
            })
            .collect())
    }

    /// How many shaping plans the face keeps: one for each direction, script, language and set of
    /// features of its latest runs, up to a limit.
    pub fn kept_plans(&self) -> usize {
        self.plans.len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use harfrust::ShapePlan;

    use super::*;
    use crate::composition::tests::font_with;

    fn face(bytes: &[u8], variations: &[([u8; 4], f32)]) -> ShapingFace {
        ShapingFace::new(&FaceData::from_owned(Arc::new(bytes.to_vec()), 0), variations.iter().copied()).unwrap()
    }

    /// The run `text` from byte 10 of its source, left to right and without features.
    fn run(text: &str) -> RunInput<'_> {
        RunInput {
            text,
            source_start: 10,
            pre_context: "",
            post_context: "",
            direction: RunDirection::LeftToRight,
            language: None,
            features: &[],
            character_clusters: false,
            uppercase: false,
        }
    }

    /// A font with `a` and `b` as glyphs 1 and 2, whose `smcp` feature replaces `a` with `b`.
    fn small_caps_font() -> Vec<u8> {
        substituting_font("ab", *b"smcp")
    }

    /// A font with `characters` as the glyphs 1, 2 and so on in the order of their code points, whose feature `tag`
    /// replaces glyph 1 with glyph 2.
    fn substituting_font(characters: &str, tag: [u8; 4]) -> Vec<u8> {
        let mut gsub = vec![0, 1, 0, 0, 0, 10, 0, 30, 0, 44];
        // The script DFLT, whose default language has the first feature.
        gsub.extend([0, 1, b'D', b'F', b'L', b'T', 0, 8, 0, 4, 0, 0, 0, 0, 0xFF, 0xFF, 0, 1, 0, 0]);
        // The feature, with the first lookup.
        gsub.extend([0, 1, tag[0], tag[1], tag[2], tag[3], 0, 8, 0, 0, 0, 1, 0, 0]);
        // The lookup, a single substitution that adds 1 to glyph 1.
        gsub.extend([0, 1, 0, 4, 0, 1, 0, 0, 0, 1, 0, 8, 0, 1, 0, 6, 0, 1, 0, 1, 0, 1, 0, 1]);
        font_with(characters, vec![(b"GSUB", gsub)])
    }

    #[test]
    fn a_letter_joins_the_context_of_its_run() {
        // Beh is glyph 1 and meem is glyph 2, which stands for the joined form of beh.
        for (feature, pre_context, post_context, glyph) in
            [(b"init", "", "م", 2), (b"init", "", "", 1), (b"init", "م", "", 1), (b"fina", "م", "", 2), (b"fina", "", "", 1), (b"fina", "", "م", 1)]
        {
            let face = face(&substituting_font("بم", *feature), &[]);
            let input = RunInput { pre_context, post_context, direction: RunDirection::RightToLeft, ..run("ب") };
            let shaped: Vec<_> = face.shape_run(&input, |c| c).unwrap().iter().map(|g| g.glyph_id).collect();
            assert_eq!(shaped, [glyph], "{:?} between {pre_context:?} and {post_context:?}", feature.escape_ascii().to_string());
        }
    }

    /// The acute is glyph 1, which the feature replaces, and the letter before it is glyph 3.
    #[test]
    fn a_mark_has_the_features_of_its_letter_unless_characters_are_clusters() {
        let face = face(&substituting_font("\u{301}\u{302}\u{430}", *b"smcp"), &[]);
        for (range, character_clusters, mark) in [(10..11, false, 2), (12..14, false, 1), (10..11, true, 1), (12..14, true, 2)] {
            let features = [RunFeature::new(*b"smcp", 1).over(range.clone())];
            let input = RunInput { features: &features, character_clusters, ..run("\u{430}\u{301}") };
            let shaped: Vec<_> = face.shape_run(&input, |c| c).unwrap().iter().map(|g| g.glyph_id).collect();
            assert_eq!(shaped, [3, mark], "{range:?}, character clusters: {character_clusters}");
        }
    }

    #[test]
    fn a_run_past_the_limit_of_the_shaper_is_an_error() {
        let face = face(&small_caps_font(), &[]);
        // Each feature with a range takes a step for each of the 8 characters, and a short run has 524,288 steps.
        let features = vec![RunFeature::new(*b"smcp", 1).over(10..11); 65_537];
        let shaped = face.shape_run(&RunInput { features: &features, ..run("aaaaaaaa") }, |c| c);
        assert_eq!(shaped, Err(ShapeRunError::Limit));
    }

    #[test]
    fn a_run_ends_before_the_last_32_bit_offset() {
        let face = face(&small_caps_font(), &[]);
        let last = u32::MAX as usize - 1;
        let features = [RunFeature::new(*b"smcp", 1).over(last..usize::MAX)];
        let shape = |source_start| face.shape_run(&RunInput { source_start, features: &features, ..run("a") }, |c| c);
        assert_eq!(shape(last).unwrap()[0].glyph_id, 2);
        assert_eq!(shape(last + 1), Err(ShapeRunError::SourceOffset));
    }

    #[test]
    fn a_feature_applies_to_the_characters_that_start_in_its_range() {
        let face = face(&small_caps_font(), &[]);
        let on = RunFeature::new(*b"smcp", 1);
        let off = RunFeature::new(*b"smcp", 0);
        for (features, glyphs) in [
            (vec![], [1, 1, 1]),
            (vec![on.clone()], [2, 2, 2]),
            (vec![off.clone()], [1, 1, 1]),
            (vec![on.clone().over(10..13)], [2, 2, 2]),
            (vec![on.clone().over(11..12)], [1, 2, 1]),
            (vec![on.clone().over(12..usize::MAX)], [1, 1, 2]),
            (vec![on.clone().over(11..11)], [1, 1, 1]),
            (vec![on.clone().over(13..20)], [1, 1, 1]),
            (vec![on.clone(), off.clone().over(11..12)], [2, 1, 2]),
            (vec![on.clone().over(10..11), off, on.over(12..13)], [1, 1, 2]),
        ] {
            let shaped = face.shape_run(&RunInput { features: &features, ..run("aaa") }, |c| c).unwrap();
            let shaped: Vec<_> = shaped.iter().map(|g| (g.cluster, g.glyph_id)).collect();
            assert_eq!(shaped, (10..).zip(glyphs).collect::<Vec<_>>(), "{features:?}");
        }
    }

    #[test]
    fn a_face_keeps_one_plan_for_runs_that_differ_only_in_text_and_ranges() {
        let face = face(&small_caps_font(), &[]);
        let plans_after = |input: RunInput<'_>| {
            face.shape_run(&input, |c| c).unwrap();
            face.kept_plans()
        };
        let over = |range| [RunFeature::new(*b"smcp", 1).over(range)];
        assert_eq!(face.kept_plans(), 0);
        assert_eq!(plans_after(run("a")), 1);
        assert_eq!(plans_after(run("ab")), 1);
        assert_eq!(plans_after(RunInput { features: &over(10..11), ..run("ab") }), 2);
        assert_eq!(plans_after(RunInput { features: &over(11..12), ..run("ab") }), 2);
        assert_eq!(plans_after(RunInput { direction: RunDirection::RightToLeft, ..run("a") }), 3);
        assert_eq!(plans_after(RunInput { language: Some(&"tr".parse().unwrap()), ..run("a") }), 4);
    }

    /// The `wght` axis from 100 to 900 with the default 400 makes `a` 50 units wider at its maximum.
    #[test]
    fn a_face_shapes_at_its_axis_settings() {
        let mut fvar = vec![0, 1, 0, 0, 0, 16, 0, 2, 0, 1, 0, 20, 0, 0, 0, 8];
        fvar.extend(*b"wght");
        fvar.extend([100i32, 400, 900].map(|value| (value << 16).to_be_bytes()).concat());
        fvar.extend([0, 0, 1, 0]);
        let mut hvar = vec![0, 1, 0, 0, 0, 0, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // The variation store, its region from the default to the maximum, and the deltas of two glyphs.
        hvar.extend([0, 1, 0, 0, 0, 12, 0, 1, 0, 0, 0, 22]);
        hvar.extend([0, 1, 0, 1, 0, 0, 0x40, 0, 0x40, 0]);
        hvar.extend([0, 2, 0, 0, 0, 1, 0, 0, 0, 50]);
        let bytes = font_with("a", vec![(b"fvar", fvar), (b"HVAR", hvar)]);
        for (variations, advance) in [
            (vec![], 100),
            (vec![(*b"wght", 400.0)], 100),
            (vec![(*b"wght", 650.0)], 125),
            (vec![(*b"wght", 900.0)], 150),
            (vec![(*b"wght", 5000.0)], 150),
            (vec![(*b"wght", 100.0)], 100),
            (vec![(*b"wdth", 900.0)], 100),
        ] {
            let shaped = face(&bytes, &variations).shape_run(&run("a"), |c| c).unwrap();
            assert_eq!(shaped.iter().map(|g| (g.glyph_id, g.x_advance)).collect::<Vec<_>>(), [(1, advance)], "{variations:?}");
        }
        let data = FaceData::from_owned(Arc::new(bytes), 0);
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(ShapingFace::new(&data, [(*b"wght", value)]).is_none(), "{value}");
        }
    }

    #[test]
    fn a_shaping_face_shares_the_bytes_of_its_file() {
        fn shared_between_threads<T: Send + Sync>(_: &T) {}
        let bytes = small_caps_font();
        let (owned, shared) = (Arc::new(bytes.clone()), Arc::<[u8]>::from(bytes));
        let faces =
            [FaceData::from_owned(owned.clone(), 0), FaceData::from_shared(shared.clone(), 0)].map(|data| ShapingFace::new(&data, []).unwrap());
        shared_between_threads(&faces);
        assert!(Arc::strong_count(&owned) > 1 && Arc::strong_count(&shared) > 1);
        for face in &faces {
            assert_eq!(face.shape_run(&run("b"), |c| c).unwrap()[0].glyph_id, 2);
        }
        drop(faces);
        assert_eq!((Arc::strong_count(&owned), Arc::strong_count(&shared)), (1, 1));
        assert!(ShapingFace::new(&FaceData::from_owned(owned, 1), []).is_none(), "a file with one face has no second");
    }

    #[test]
    fn each_face_of_a_collection_shapes_with_its_own_glyphs() {
        let mut file = [*b"ttcf", [0, 1, 0, 0], [0, 0, 0, 2], [0; 4], [0; 4]].concat();
        for (slot, mut font) in [(12, font_with("a", vec![])), (16, font_with("ab", vec![]))] {
            let start = file.len() as u32;
            file[slot..slot + 4].copy_from_slice(&start.to_be_bytes());
            // The offsets of a font's tables count from the start of the collection.
            for table in 0..usize::from(font[5]) {
                let field = &mut font[12 + 16 * table + 8..][..4];
                let offset = u32::from_be_bytes([field[0], field[1], field[2], field[3]]) + start;
                field.copy_from_slice(&offset.to_be_bytes());
            }
            file.extend(font);
        }
        let file = Arc::new(file);
        let read = |index| ShapingFace::new(&FaceData::from_owned(file.clone(), index), []);
        for (index, glyph) in [(0, 0), (1, 2)] {
            assert_eq!(read(index).unwrap().shape_run(&run("b"), |c| c).unwrap()[0].glyph_id, glyph, "face {index}");
        }
        assert!(read(2).is_none());
    }

    #[test]
    fn a_font_file_cut_short_shapes_or_is_refused() {
        let bytes = small_caps_font();
        let read = |len: usize| ShapingFace::new(&FaceData::from_owned(Arc::new(bytes[..len].to_vec()), 0), []);
        assert!(read(0).is_none());
        for face in (1..bytes.len()).filter_map(read) {
            assert_eq!(face.shape_run(&run("ab"), |c| c).unwrap().len(), 2);
        }
    }

    #[test]
    fn a_language_is_a_tag_of_letters_digits_and_hyphens() {
        let parse = |tag: &str| tag.parse::<RunLanguage>();
        assert_ne!(parse("sr-Latn").unwrap(), parse("sr").unwrap());
        assert_eq!(parse("zh_Hant").unwrap(), parse("zh-hant").unwrap());
        for tag in ["", "e n", "日本", "en;"] {
            assert_eq!(parse(tag), Err(RunLanguageError), "{tag:?}");
        }
    }

    #[test]
    fn synthetic_face_runs_without_installed_fonts() {
        // A tiny face with a single .notdef glyph. The shaper still processes source
        // clusters, direction, mapping, features and context without external font files.
        let mut builder = write_fonts::FontBuilder::new();
        let mut head = vec![0; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let mut hhea = vec![0; 36];
        hhea[34..36].copy_from_slice(&1u16.to_be_bytes());
        for (tag, bytes) in [(b"head", head), (b"hhea", hhea), (b"hmtx", vec![0, 100, 0, 0]), (b"maxp", vec![0, 0, 0x50, 0, 0, 1])] {
            builder.add_raw(write_fonts::types::Tag::new(tag), bytes);
        }
        check_run(&builder.build());
    }

    #[test]
    fn run_matches_direct_shaping_with_source_clusters_and_context() {
        let Ok(dir) = std::env::var("CRAFT_FONTS_DIR") else {
            eprintln!("SKIPPED: set CRAFT_FONTS_DIR to the craft-fonts folder");
            return;
        };
        let bytes = std::fs::read(std::path::Path::new(&dir).join("fonts/noto-sans-arabic/NotoSansArabic.ttf")).unwrap();
        check_run(&bytes);
    }

    fn check_run(bytes: &[u8]) {
        let font = Font::new(bytes.to_vec(), 0).unwrap();
        let face = face(bytes, &[]);
        for source_start in [usize::MAX, u32::MAX as usize] {
            assert_eq!(face.shape_run(&RunInput { source_start, ..run("ab") }, |c| c), Err(ShapeRunError::SourceOffset));
        }
        let (run_language, run_features) = ("ar".parse().unwrap(), [RunFeature::new(*b"kern", 0).over(19..25)]);
        let language = Language::new("ar").unwrap();
        let features = [Feature { tag: Tag::new(b"kern"), value: 0, start: 19, end: 25 }];
        for (run_direction, direction) in [
            (RunDirection::LeftToRight, Direction::LeftToRight),
            (RunDirection::RightToLeft, Direction::RightToLeft),
            (RunDirection::TopToBottom, Direction::TopToBottom),
            (RunDirection::BottomToTop, Direction::BottomToTop),
        ] {
            let input = RunInput {
                text: "بaß1",
                source_start: 19,
                pre_context: "س",
                post_context: "م",
                direction: run_direction,
                language: Some(&run_language),
                features: &run_features,
                character_clusters: true,
                uppercase: true,
            };
            let map = |c| if c == '1' { '٢' } else { c };
            let actual = face.shape_run(&input, map).unwrap();
            let mut buffer = Buffer::new();
            for (i, c) in input.text.char_indices() {
                for upper in map(c).to_uppercase() {
                    buffer.push(upper.into(), 19 + i as u32);
                }
            }
            buffer.set_direction(direction);
            buffer.guess_segment_properties();
            buffer.set_cluster_level(ClusterLevel::Characters);
            buffer.set_language(Some(language.clone()));
            buffer.set_pre_context(input.pre_context);
            buffer.set_post_context(input.post_context);
            let plan = ShapePlan::new(&font, direction, buffer.script(), Some(&language), &features);
            shape(&ShaperFont::new(&font), &mut buffer, ShapeOptions::new().features(&features).plan(Some(&plan))).unwrap();
            let tuples: Vec<_> = buffer
                .glyph_infos()
                .iter()
                .zip(buffer.glyph_positions())
                .map(|(i, p)| (i.glyph_id, i.cluster, p.x_advance, p.y_advance, p.x_offset, p.y_offset))
                .collect();
            assert_eq!(actual.iter().map(|g| (g.glyph_id, g.cluster, g.x_advance, g.y_advance, g.x_offset, g.y_offset)).collect::<Vec<_>>(), tuples);
            assert!(!actual.is_empty());
        }
    }
}
