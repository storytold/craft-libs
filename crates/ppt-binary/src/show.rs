//! Slide show settings: the document's `SlideShowDocInfoAtom` ([MS-PPT] §2.6.1) and its named
//! shows (`NamedShowsContainer`, §2.6.2).

use std::collections::HashMap;

use craft_pptx::{CustomShow, Presentation, Rgba, ShowSettings, SlideId};

use crate::doc::{self, rt};
use crate::record::Rec;

pub const SLIDE_SHOW_DOC_INFO: u16 = 0x0401;
pub const NAMED_SHOWS: u16 = 0x0410;
pub const NAMED_SHOW: u16 = 0x0411;
pub const NAMED_SHOW_SLIDES: u16 = 0x0412;

const AUTO_ADVANCE: u16 = 1 << 0;
const SKIP_BUILDS: u16 = 1 << 1;
const USE_RANGE: u16 = 1 << 2;
const USE_NAMED_SHOW: u16 = 1 << 3;
const BROWSE: u16 = 1 << 4;
const KIOSK: u16 = 1 << 5;
const SKIP_NARRATION: u16 = 1 << 6;
const LOOP: u16 = 1 << 7;
/// Named shows and their slides read from a file, against a hostile one.
const MAX_SHOWS: usize = 1000;
const MAX_SHOW_SLIDES: usize = 10_000;

/// The show settings and named shows of `document`; `slides` maps the file's slide ids to the
/// presentation's.
pub fn read(document: &Rec, slides: &HashMap<u32, SlideId>) -> (ShowSettings, Vec<CustomShow>) {
    let text = |r: &Rec| String::from_utf16_lossy(&doc::cstring_units(r.data).collect::<Vec<u16>>());
    let shows: Vec<CustomShow> = document
        .child(NAMED_SHOWS)
        .map(|l| {
            l.children_of(NAMED_SHOW)
                .take(MAX_SHOWS)
                .map(|s| CustomShow {
                    name: s.child(rt::CSTRING).map(|n| text(&n)).unwrap_or_default(),
                    slides: s
                        .child(NAMED_SHOW_SLIDES)
                        .map(|a| {
                            a.data
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .take(MAX_SHOW_SLIDES)
                                .filter_map(|c| slides.get(&u32::from_le_bytes(*c)).copied())
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut s = ShowSettings::default();
    let Some(a) = document.child(SLIDE_SHOW_DOC_INFO) else { return (s, shows) };
    let flags = a.u16(76).unwrap_or(AUTO_ADVANCE);
    // An RGB pen colour (index 0xFE); a scheme colour keeps the default.
    if a.u8(3) == Some(0xFE) {
        s.pen_color = Rgba::rgb(a.u8(0).unwrap_or(0), a.u8(1).unwrap_or(0), a.u8(2).unwrap_or(0));
    }
    s.show_type = if flags & KIOSK != 0 {
        "kiosk"
    } else if flags & BROWSE != 0 {
        "browsed"
    } else {
        "speaker"
    }
    .into();
    s.loop_until_esc = flags & LOOP != 0;
    s.without_narration = flags & SKIP_NARRATION != 0;
    s.without_animation = flags & SKIP_BUILDS != 0;
    s.use_timings = flags & AUTO_ADVANCE != 0;
    if flags & USE_RANGE != 0 {
        let (from, to) = (a.i16(8).unwrap_or(0), a.i16(10).unwrap_or(0));
        if from > 0 && to >= from {
            s.range = Some((from as u32, to as u32));
        }
    } else if flags & USE_NAMED_SHOW != 0 {
        let name = String::from_utf16_lossy(&doc::cstring_units(a.data.get(12..76).unwrap_or_default()).collect::<Vec<u16>>());
        s.custom_show = shows.iter().any(|c| c.name == name).then_some(name);
    }
    (s, shows)
}

/// The document's `SlideShowDocInfoAtom` and, when there are named shows, their container.
/// `slide_id` gives a slide's id in the file; `lose` names what the file can't hold.
pub fn write(p: &Presentation, slide_id: &dyn Fn(SlideId) -> Option<u32>, lose: &mut dyn FnMut(&'static str)) -> Vec<Vec<u8>> {
    use crate::write::{atom, atom_ver, container};
    let s = &p.show;
    let d = ShowSettings::default();
    if s.laser_color != d.laser_color {
        lose("the laser pointer colour");
    }
    if s.show_media_controls != d.show_media_controls {
        lose("hiding media controls in the slide show");
    }
    let mut flags = 0u16;
    for (on, bit) in [
        (s.use_timings, AUTO_ADVANCE),
        (s.without_animation, SKIP_BUILDS),
        (s.show_type == "browsed", BROWSE),
        (s.show_type == "kiosk", KIOSK),
        (s.without_narration, SKIP_NARRATION),
        (s.loop_until_esc, LOOP),
    ] {
        if on {
            flags |= bit;
        }
    }
    let shows: Vec<&CustomShow> = p.custom_shows.iter().take(MAX_SHOWS).collect();
    if p.custom_shows.len() > MAX_SHOWS {
        lose("custom shows past 1000");
    }
    // A chosen custom show comes before a range, as in .pptx.
    let mut name = [0u8; 64];
    if let Some(n) = &s.custom_show {
        let units: Vec<u16> = n.encode_utf16().collect();
        if !p.custom_shows.iter().any(|c| &c.name == n) {
            lose("a slide show set to a custom show the presentation lacks (written without it)");
        } else if !shows.iter().any(|c| &c.name == n) {
            lose("a custom show past 1000 as the slide show (the whole show is written)");
        } else if units.len() > 31 {
            lose("a custom show past 31 characters as the slide show (the whole show is written)");
        } else {
            for (k, u) in units.iter().enumerate() {
                name[k * 2..k * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            flags |= USE_NAMED_SHOW;
        }
    }
    let (mut from, mut to) = (0i16, 0i16);
    if let Some((a, b)) = s.range
        && flags & USE_NAMED_SHOW == 0
    {
        match (i16::try_from(a), i16::try_from(b)) {
            (Ok(a), Ok(b)) if a > 0 && b >= a => {
                (from, to) = (a, b);
                flags |= USE_RANGE;
            }
            _ => lose("a slide show range past slide 32767 (the whole show is written)"),
        }
    }
    let mut b = vec![s.pen_color.r, s.pen_color.g, s.pen_color.b, 0xFE];
    // How long a kiosk show waits before it starts again: PowerPoint's own value.
    b.extend_from_slice(&i32::MAX.to_le_bytes());
    b.extend_from_slice(&from.to_le_bytes());
    b.extend_from_slice(&to.to_le_bytes());
    b.extend_from_slice(&name);
    b.extend_from_slice(&flags.to_le_bytes());
    b.extend_from_slice(&[0; 2]);
    let mut out = vec![atom_ver(1, SLIDE_SHOW_DOC_INFO, 0, &b)];
    if !shows.is_empty() {
        let list: Vec<Vec<u8>> = shows
            .iter()
            .map(|c| {
                let name: Vec<u8> = c.name.encode_utf16().flat_map(u16::to_le_bytes).collect();
                let mut ids: Vec<u8> = vec![];
                for id in &c.slides {
                    match slide_id(*id) {
                        Some(n) => ids.extend_from_slice(&n.to_le_bytes()),
                        None => lose("custom show slides that are not in the presentation"),
                    }
                }
                container(NAMED_SHOW, 0, &[atom(rt::CSTRING, 0, &name), atom(NAMED_SHOW_SLIDES, 0, &ids)])
            })
            .collect();
        out.push(container(NAMED_SHOWS, 0, &list));
    }
    out
}
