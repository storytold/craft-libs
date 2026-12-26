//! Slide transitions: [MS-PPT]'s `SlideShowSlideInfoAtom`, 16 bytes: slideTime (ms), soundIdRef,
//! effectDirection, effectType, the flags, speed.
//!
//! The effect types are PowerPoint 97's; they map onto the model's transition kinds and options
//! (named as in PresentationML). Kinds and options without a PowerPoint 97 effect aren't written.

use craft_pptx::{MediaId, Transition};

/// Flag bits (the u16 at +10).
const MANUAL_ADVANCE: u16 = 0x1;
pub(crate) const HIDDEN: u16 = 0x4;
const SOUND: u16 = 0x10;
const LOOP_SOUND: u16 = 0x40;
const STOP_SOUND: u16 = 0x100;
const AUTO_ADVANCE: u16 = 0x400;

/// The slow, medium and fast speeds' lengths, in ms.
const SPEEDS: [u32; 3] = [750, 500, 250];

/// Longest wait before advancing that the atom allows (23:59:59).
const MAX_SLIDE_TIME: u32 = 86_399_000;

/// Cover, Uncover's eight directions, by effectDirection.
const EIGHT: [&str; 8] = ["l", "u", "r", "d", "lu", "ru", "ld", "rd"];
/// Wipe and Push's four.
const FOUR: [&str; 4] = ["l", "u", "r", "d"];
const SPLIT: [&str; 4] = ["horzOut", "horzIn", "vertOut", "vertIn"];

/// The model's kind and option for an effect type and direction, `None` for no effect.
fn from_effect(ty: u8, dir: u8) -> Option<(&'static str, &'static str)> {
    let pick = |names: &[&'static str], at: u8| names.get(at as usize).copied();
    Some(match ty {
        0 if dir == 1 => ("cut", "throughBlack"),
        0 => return None,
        1 => ("random", ""),
        2 => ("blinds", if dir == 1 { "horz" } else { "vert" }),
        3 => ("checker", if dir == 1 { "vert" } else { "horz" }),
        4 => ("cover", pick(&EIGHT, dir).unwrap_or("l")),
        5 => ("dissolve", ""),
        6 => ("fade", "throughBlack"),
        7 => ("uncover", pick(&EIGHT, dir).unwrap_or("l")),
        8 => ("randomBar", if dir == 1 { "vert" } else { "horz" }),
        // Strips are the diagonal wipes.
        9 => ("wipe", pick(&EIGHT, dir).filter(|d| d.len() == 2).unwrap_or("lu")),
        10 => ("wipe", pick(&FOUR, dir).unwrap_or("l")),
        11 => ("shape", if dir == 1 { "in" } else { "out" }),
        13 => ("split", pick(&SPLIT, dir).unwrap_or("horzOut")),
        17 => ("shape", "diamond"),
        18 => ("shape", "plus"),
        19 => ("clock", "wedge"),
        20 => ("push", pick(&FOUR, dir).unwrap_or("l")),
        21 => ("comb", if dir == 1 { "vert" } else { "horz" }),
        22 => ("zoom", "rotate"),
        23 => ("fade", "smoothly"),
        26 => ("clock", "clockwise"),
        27 => ("shape", "circle"),
        _ => return None,
    })
}

/// The effect type and direction for a kind and option, `None` when PowerPoint 97 has no such effect.
fn to_effect(kind: &str, option: &str) -> Option<(u8, u8)> {
    // No option: the direction the .pptx writer gives the kind.
    let option = match (kind, option) {
        ("push", "") => "u",
        ("wipe", "") => "r",
        ("split", "") => "horzOut",
        ("cover" | "uncover", "") => "l",
        ("randomBar", "") => "vert",
        ("blinds" | "checker" | "comb", "") => "horz",
        ("shape", "") => "circle",
        ("clock", "") => "clockwise",
        _ => option,
    };
    let at = |names: &[&str]| names.iter().position(|n| *n == option).map(|i| i as u8);
    Some(match (kind, option) {
        ("none", _) | ("cut", "") => (0, 0),
        ("cut", "throughBlack") => (0, 1),
        ("random", "") => (1, 0),
        ("blinds", "horz") => (2, 1),
        ("blinds", "vert") => (2, 0),
        ("checker", "vert") => (3, 1),
        ("checker", "horz") => (3, 0),
        ("cover", _) => (4, at(&EIGHT)?),
        ("dissolve", "") => (5, 0),
        ("fade", "throughBlack") => (6, 0),
        ("fade", "smoothly" | "") => (23, 0),
        ("uncover", _) => (7, at(&EIGHT)?),
        ("randomBar", "vert") => (8, 1),
        ("randomBar", "horz") => (8, 0),
        ("wipe", _) => match at(&FOUR) {
            Some(d) => (10, d),
            None => (9, at(&EIGHT)?),
        },
        ("shape", "in") => (11, 1),
        ("shape", "out") => (11, 0),
        ("split", _) => (13, at(&SPLIT)?),
        ("shape", "diamond") => (17, 0),
        ("shape", "plus") => (18, 0),
        ("clock", "wedge") => (19, 0),
        ("push", _) => (20, at(&FOUR)?),
        ("comb", "vert") => (21, 1),
        ("comb", "horz") => (21, 0),
        ("zoom", "rotate") => (22, 0),
        // One spoke: the clock hand sweeping round.
        ("clock", "clockwise") => (26, 1),
        ("shape", "circle") => (27, 0),
        _ => return None,
    })
}

/// Whether a transition kind and option can be saved in a .ppt file: the effects PowerPoint 97 has.
pub fn writable_transition(kind: &str, option: &str) -> bool {
    to_effect(kind, option).is_some()
}

/// The transition an atom's body describes, its sound through `sound`; `None` when it has no
/// effect and advances on a click.
pub(crate) fn read(data: &[u8], sound: impl FnOnce(u32) -> Option<MediaId>) -> Option<Transition> {
    let u32_at = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (dir, ty) = (*data.get(8)?, *data.get(9)?);
    let flags = u16::from_le_bytes([*data.get(10)?, *data.get(11)?]);
    let (kind, option) = from_effect(ty, dir).unwrap_or(("none", ""));
    let duration_ms = SPEEDS[usize::from(data.get(12).copied().unwrap_or(1).min(2))];
    let advance_after_ms = (flags & AUTO_ADVANCE != 0).then(|| u32_at(0).unwrap_or(0).min(MAX_SLIDE_TIME));
    let sound = if flags & SOUND != 0 { u32_at(4).filter(|&id| id != 0).and_then(sound) } else { None };
    let t = Transition {
        kind: kind.into(),
        option: option.into(),
        duration_ms,
        advance_on_click: flags & MANUAL_ADVANCE != 0,
        advance_after_ms,
        stop_sound: flags & STOP_SOUND != 0,
        sound_loop: sound.is_some() && flags & LOOP_SOUND != 0,
        sound,
        ..Default::default()
    };
    (kind != "none" || !t.advance_on_click || advance_after_ms.is_some() || t.stop_sound || t.sound.is_some()).then_some(t)
}

/// The atom's body for a slide's transition, hidden flag and sound id (from the document's sound
/// collection), and whether the effect had to be left out (no PowerPoint 97 form) and whether its
/// sound was.
pub(crate) fn write(t: Option<&Transition>, hidden: bool, sound: Option<u32>) -> Written {
    let mut b = vec![0u8; 16];
    let mut flags = if hidden { HIDDEN } else { 0 };
    let (mut dropped, mut sound_dropped, mut rounded, mut shortened, mut cut) = (false, false, false, false, false);
    match t {
        None => flags |= MANUAL_ADVANCE,
        Some(t) => {
            let (ty, dir) = to_effect(&t.kind, &t.option).unwrap_or_else(|| {
                dropped = true;
                (0, 0)
            });
            // A plain cut has the effect of no transition, so it reads back as none.
            cut = t.kind == "cut" && (ty, dir) == (0, 0);
            b[8] = dir;
            b[9] = ty;
            if t.advance_on_click {
                flags |= MANUAL_ADVANCE;
            }
            if let Some(ms) = t.advance_after_ms {
                flags |= AUTO_ADVANCE;
                shortened = ms > MAX_SLIDE_TIME;
                b[0..4].copy_from_slice(&ms.min(MAX_SLIDE_TIME).to_le_bytes());
            }
            if t.stop_sound {
                flags |= STOP_SOUND;
            }
            if let Some(id) = sound.filter(|_| t.sound.is_some()) {
                flags |= SOUND;
                if t.sound_loop {
                    flags |= LOOP_SOUND;
                }
                b[4..8].copy_from_slice(&id.to_le_bytes());
            } else {
                sound_dropped = t.sound.is_some();
            }
            b[12] = match t.duration_ms {
                625.. => 0,
                375..625 => 1,
                _ => 2,
            };
            // Only the three speeds' lengths survive.
            if SPEEDS[usize::from(b[12])] != t.duration_ms {
                rounded = true;
            }
        }
    }
    b[10..12].copy_from_slice(&flags.to_le_bytes());
    Written { info: b, dropped, sound: sound_dropped, rounded, shortened, cut }
}

/// A slide show info atom's body, and what of the transition it could not hold: the effect, the
/// sound, the exact length, a wait past a day, a plain cut.
pub(crate) struct Written {
    pub info: Vec<u8>,
    pub dropped: bool,
    pub sound: bool,
    pub rounded: bool,
    pub shortened: bool,
    pub cut: bool,
}
