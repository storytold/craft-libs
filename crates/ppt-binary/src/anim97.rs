//! PowerPoint 97 animations: [MS-PPT] `AnimationInfoAtom` in a shape's client data. Each effect
//! and direction maps onto the model's nearest entrance effect and option.

use craft_pptx::anim::TextBuild;
use craft_pptx::{AnimClass, AnimStart, Animation, ShapeId};

/// Flag bits (the u16 at +4).
const AUTOMATIC: u16 = 0x4;

/// `animBuildType`: no build, and following the master's placeholder.
const NO_BUILD: u8 = 0x00;
const ONE_BUILD: u8 = 0x01;
pub(crate) const FOLLOW_MASTER: u8 = 0xFE;
/// Paragraph builds by level: 0x02 builds first-level paragraphs, up to 0x06 for the fifth.
const BY_LEVEL: std::ops::RangeInclusive<u8> = 0x02..=0x06;

/// Longest delay kept (a day).
const MAX_DELAY_MS: i32 = 86_400_000;

/// Directions by `animEffectDirection` for cover and wipe-like effects: the side the effect
/// comes from (right to left comes from the right).
const FROM4: [&str; 4] = ["r", "b", "l", "t"];
/// Strips' diagonals: the direction they move toward.
const DIAGONAL: [&str; 4] = ["lu", "ru", "ld", "rd"];
/// Fly's eight sides and corners of the slide.
const FLY: [&str; 8] = ["l", "t", "r", "b", "lt", "rt", "lb", "rb"];

/// The entrance effect and option for an effect type and direction.
fn effect(ty: u8, dir: u8) -> (&'static str, &'static str) {
    let pick = |names: &[&'static str], at: usize, or: &'static str| names.get(at).copied().unwrap_or(or);
    let d = usize::from(dir);
    match ty {
        2 => ("blinds", if dir == 1 { "horz" } else { "vert" }),
        3 => ("checkerboard", if dir == 1 { "down" } else { "across" }),
        // Cover and pull have no entrance of their own: the shape peeks in from that side, or
        // strips in along a diagonal.
        4 | 7 if d < 4 => ("peek", pick(&FROM4, d, "b")),
        4 | 7 | 9 => ("strips", pick(&DIAGONAL, d.saturating_sub(4), "rd")),
        5 => ("dissolve", ""),
        6 => ("fade", ""),
        8 => ("randomBars", if dir == 1 { "vert" } else { "horz" }),
        10 => ("wipe", pick(&FROM4, d, "l")),
        11 => ("box", if dir == 1 { "in" } else { "out" }),
        12 => match dir {
            0..=7 => ("fly", pick(&FLY, d, "b")),
            // Short flights from the shape's own edge, and crawls from the slide's sides.
            8..=11 => ("peek", ["l", "b", "r", "t"][d - 8]),
            12..=15 => ("fly", ["l", "t", "r", "b"][d - 12]),
            16 | 17 | 20 => ("zoom", "in"),
            18 | 19 | 21 => ("zoom", "out"),
            22..=26 => ("expand", ""),
            27 => ("swivel", "vert"),
            _ => ("grow", ""),
        },
        13 => ("split", ["horzOut", "horzIn", "vertOut", "vertIn"].get(d).copied().unwrap_or("horzOut")),
        17 => ("diamond", "out"),
        18 => ("shape", "plusOut"),
        19 => ("wheel", "1"),
        26 => ("wheel", ["1", "2", "3", "4", "8"].into_iter().find(|s| *s == dir.to_string()).unwrap_or("1")),
        27 => ("circle", "out"),
        // Cut, random, flash and anything newer appear at once.
        _ => ("appear", ""),
    }
}

/// An atom body's build type (`animBuildType`).
pub(crate) fn build_type(data: &[u8]) -> Option<u8> {
    data.get(20).copied()
}

/// The animation an atom's body gives shape `shape`, with its place in the slide's order and the
/// paragraph levels built one by one (0: no paragraph build); `None` when the shape isn't built. `master` is the build
/// type of the master placeholder a placeholder follows (`None` for other shapes).
pub(crate) fn read(data: &[u8], shape: ShapeId, scheme: &crate::convert::Scheme, master: Option<Option<u8>>) -> Option<(i16, Animation, u8)> {
    let flags = u16::from_le_bytes([*data.get(4)?, *data.get(5)?]);
    let delay = i32::from_le_bytes(data.get(12..16)?.try_into().ok()?);
    let order = i16::from_le_bytes([*data.get(16)?, *data.get(17)?]);
    let (mut build, ty, dir, after, sub) = (*data.get(20)?, *data.get(21)?, *data.get(22)?, *data.get(23)?, *data.get(24)?);
    // A placeholder following its master builds as the master's does: not at all when that has none.
    if build == FOLLOW_MASTER
        && let Some(m) = master
    {
        build = m.filter(|b| *b != FOLLOW_MASTER).unwrap_or(NO_BUILD);
    }
    if build == NO_BUILD || build > 0x0A && build != FOLLOW_MASTER {
        return None;
    }
    let (effect, option) = effect(ty, dir);
    let preset = craft_pptx::anim::ANIMATIONS.iter().find(|a| a.0 == effect && a.2 == AnimClass::Entrance);
    let automatic = flags & AUTOMATIC != 0;
    // Paragraph builds (by level) animate paragraph by paragraph; the sub-effect splits further.
    let text_build = match (build, sub) {
        (_, 1) => TextBuild::ByWord,
        (_, 2) => TextBuild::ByLetter,
        (ONE_BUILD | FOLLOW_MASTER, _) => TextBuild::AsOne,
        _ => TextBuild::ByParagraph,
    };
    let anim = Animation {
        shape,
        class: AnimClass::Entrance,
        effect: effect.into(),
        option: option.into(),
        start: if automatic { AnimStart::AfterPrevious } else { AnimStart::OnClick },
        duration_ms: preset.map_or(500, |p| p.4),
        delay_ms: if automatic { delay.clamp(0, MAX_DELAY_MS) as u32 } else { 0 },
        text_build,
        preset_id: preset.map(|p| p.3),
        after: match after {
            // Dimmed to an RGB colour, or to the slide's scheme colour at an index.
            1 => match *data.get(..4)? {
                [r, g, b, 0xFE] => Some(format!("{r:02X}{g:02X}{b:02X}")),
                [_, _, _, i @ 0..=7] => scheme.get(usize::from(i)).map(|c| format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b)),
                _ => None,
            },
            2 => Some("hideOnNextClick".into()),
            3 => Some("hide".into()),
            _ => None,
        },
        ..Default::default()
    };
    let depth = if BY_LEVEL.contains(&build) { build - 1 } else { 0 };
    Some((order, anim, depth))
}

/// A by-paragraph build over `depth` levels as one animation per paragraph: each filled
/// paragraph above that depth on its own step, deeper ones with the paragraph before, each step
/// by word or letter when the build is. `None` when a plain by-paragraph build does that anyway.
pub(crate) fn split_levels(a: &Animation, depth: u8, text: &craft_pptx::text::TextBody) -> Option<Vec<Animation>> {
    use craft_pptx::anim::build_filled;
    let filled: Vec<(usize, u8)> = text.paragraphs.iter().enumerate().filter(|(_, p)| build_filled(p)).map(|(i, p)| (i, p.level)).collect();
    let top = filled.iter().map(|(_, l)| *l).min()?;
    let sub = matches!(a.text_build, TextBuild::ByWord | TextBuild::ByLetter);
    let differs = sub || depth > 1 && filled.iter().any(|(_, l)| *l > top && *l < depth);
    if depth == 0 || !differs || text.paragraphs.len() > craft_pptx::anim::MAX_BUILD_PARAGRAPHS {
        return None;
    }
    let mut out: Vec<Animation> = vec![];
    for (i, level) in filled {
        let own = level < depth || out.is_empty();
        let text_build = if sub { a.text_build } else { TextBuild::AsOne };
        let mut step = Animation { paragraph: Some(i as u32), text_build, ..a.clone() };
        if !own {
            // With the paragraph it belongs to, after the same delay.
            step.start = AnimStart::WithPrevious;
        }
        out.push(step);
    }
    Some(out)
}

// The write side.

/// An `AnimationInfoAtom`'s body length.
pub(crate) const ATOM_LEN: usize = 28;

/// [MS-PPT] `HashCode10Atom`'s table: 256 by 256 words from its generator.
fn hash_table() -> &'static [[u32; 256]; 256] {
    static TABLE: std::sync::OnceLock<Box<[[u32; 256]; 256]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = Box::new([[0u32; 256]; 256]);
        let next = |r: u32| (r.wrapping_mul(0x343FD).wrapping_add(0x0026_9EC3) >> 16) & 0x7FFF;
        let mut seed = 1u32;
        for row in t.iter_mut() {
            for cell in row.iter_mut() {
                let r1 = next(seed);
                let r2 = next(r1);
                let r3 = next(r2);
                let r4 = next(r3);
                seed = r4;
                *cell = (r4 % 256) << 24 | (r3 % 256) << 16 | (r2 % 256) << 8 | (r1 % 256);
            }
        }
        t
    })
}

/// The slide's `HashCode10Atom` value over its built shapes' ids and `AnimationInfoAtom` bodies,
/// which tells PowerPoint 2002 the builds still match its timeline. Files PowerPoint wrote hash
/// only the shapes that have the atom, with its two unused bytes as zeros.
pub(crate) fn hash(shapes: &[(u32, [u8; ATOM_LEN])]) -> u32 {
    let t = hash_table();
    let mut h = 0u32;
    for (id, atom) in shapes {
        for (i, b) in atom.iter().enumerate() {
            let row = (u64::from(*id) * (i as u64 + 1) % 256) as usize;
            h ^= t[row][usize::from(*b)];
        }
    }
    h
}

/// The effect type and direction that read as `effect` and `option`, else Appear's.
fn effect_code(effect: &str, option: &str) -> (u8, u8) {
    (1..=27u8).flat_map(|ty| (0..=27u8).map(move |dir| (ty, dir))).find(|&(ty, dir)| self::effect(ty, dir) == (effect, option)).unwrap_or((0, 0))
}

/// The `AnimationInfoAtom` bodies for a slide's animations: for each shape in the main sequence
/// whose first effect is an entrance, in their order, that effect's nearest PowerPoint 97 build.
/// A build hides its shape until it plays, so a shape shown first (then spun, say) gets none.
pub(crate) fn atoms(anims: &[Animation]) -> Vec<(ShapeId, [u8; ATOM_LEN])> {
    let mut out: Vec<(ShapeId, [u8; ATOM_LEN])> = vec![];
    let mut seen = std::collections::HashSet::new();
    for a in anims.iter().filter(|a| a.trigger.is_none()) {
        // A shape's later effects, and one whose first effect isn't an entrance, have no build.
        if !seen.insert(a.shape) || a.class != AnimClass::Entrance {
            continue;
        }
        let Ok(order) = i16::try_from(out.len() + 1) else { break };
        let mut b = [0u8; ATOM_LEN];
        b[..4].copy_from_slice(&[0, 0, 0, 7]);
        let automatic = a.start != AnimStart::OnClick;
        if automatic {
            b[4] = AUTOMATIC as u8;
            b[12..16].copy_from_slice(&(a.delay_ms.min(MAX_DELAY_MS as u32) as i32).to_le_bytes());
        }
        b[16..18].copy_from_slice(&order.to_le_bytes());
        b[18..20].copy_from_slice(&1u16.to_le_bytes());
        let by_paragraph = a.text_build == TextBuild::ByParagraph || a.paragraph.is_some();
        b[20] = if by_paragraph { *BY_LEVEL.start() } else { ONE_BUILD };
        (b[21], b[22]) = effect_code(&a.effect, &a.option);
        b[23] = match a.after.as_deref() {
            Some("hide") => 3,
            Some("hideOnNextClick") => 2,
            Some(hex) => match u32::from_str_radix(hex, 16) {
                Ok(v) if hex.len() == 6 => {
                    b[..4].copy_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8, 0xFE]);
                    1
                }
                _ => 0,
            },
            None => 0,
        };
        b[24] = match a.text_build {
            TextBuild::ByWord => 1,
            TextBuild::ByLetter => 2,
            _ => 0,
        };
        out.push((a.shape, b));
    }
    out
}
