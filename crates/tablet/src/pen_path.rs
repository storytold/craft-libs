//! The pen's own path, for the WinTab reader. With Windows Ink off the tablet driver moves the normal cursor, and
//! Windows gives an app one `WM_MOUSEMOVE` for all the moves since it last took one: about one a frame, however often
//! the pen reports. A fast curve then turns into a polygon. The WinTab packets hold every place the pen was, finer than
//! a pixel; this keeps them with the window's moves, so a frame can put the pen's places in place of a merged move.
//!
//! The rules need no driver and no window, so they build and are tested on every platform.

/// Most moves or places kept between two frames: a stalled app drops the oldest rather than grow without bound.
const MOST: usize = 1024;

/// How far a pen place may be from the cursor position Windows gave for it, in screen pixels: the driver maps the pen
/// to the screen by its own settings and rounds to whole pixels, the context's mapping can differ by about one.
pub(crate) const SAME_PLACE: f64 = 2.0;

/// One mouse move the window got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Move {
    /// Where it went, in the window's client pixels.
    pub to: (i32, i32),
    /// Where the window's client area starts on the screen, in pixels.
    pub origin: (i32, i32),
}

/// One place the pen reported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    /// On the screen, in pixels.
    pub at: (f64, f64),
    /// Whether the pen touched the tablet (or held its tip button) there.
    pub contact: bool,
}

/// What a frame takes from a [`PenPath`].
#[derive(Debug, Default)]
pub(crate) struct Taken {
    pub moves: Vec<Move>,
    pub places: Vec<Place>,
    /// The client origin of the last move before them.
    pub origin: Option<(i32, i32)>,
    /// The pen was mapped to the screen another way since the last take: a place from before, kept by the frame,
    /// is not where the pen is in the new mapping.
    pub remapped: bool,
}

/// The window's moves and the pen's places since a frame last took them.
#[derive(Debug, Default)]
pub(crate) struct PenPath {
    moves: Vec<Move>,
    places: Vec<Place>,
    /// The client origin of the last move, for a frame with a release but no move.
    origin: Option<(i32, i32)>,
    /// [`Self::origin`] at the last [`Self::take`].
    taken_origin: Option<(i32, i32)>,
    /// See [`Taken::remapped`].
    remapped: bool,
}

fn bounded<T>(list: &mut Vec<T>, item: T) {
    if list.len() >= MOST {
        list.remove(0);
    }
    list.push(item);
}

impl PenPath {
    pub const fn new() -> Self {
        Self { moves: Vec::new(), places: Vec::new(), origin: None, taken_origin: None, remapped: false }
    }

    /// The pen is mapped to the screen another way: the moves and places so far are forgotten, and the next take says
    /// so.
    pub fn remap(&mut self) {
        *self = Self { remapped: true, ..Self::new() };
    }

    /// The window got a move.
    pub fn moved(&mut self, to: Move) {
        self.origin = Some(to.origin);
        bounded(&mut self.moves, to);
    }

    /// The pen reported a place.
    pub fn reported(&mut self, place: Place) {
        bounded(&mut self.places, place);
    }

    /// The moves and places since the last call, oldest first, and the client origin of the last move before them.
    pub fn take(&mut self) -> Taken {
        Taken {
            moves: std::mem::take(&mut self.moves),
            places: std::mem::take(&mut self.places),
            origin: std::mem::replace(&mut self.taken_origin, self.origin),
            remapped: std::mem::take(&mut self.remapped),
        }
    }

    /// Puts back the places a frame did not use, ahead of those reported since.
    pub fn keep(&mut self, mut places: Vec<Place>) {
        places.append(&mut self.places);
        let extra = places.len().saturating_sub(MOST);
        places.drain(..extra);
        self.places = places;
    }
}

/// The place in `places` nearest the screen point `at`, if one is within [`SAME_PLACE`]; the later of two as near.
pub(crate) fn nearest(places: &[Place], at: (f64, f64)) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (nr, place) in places.iter().enumerate() {
        let d = (place.at.0 - at.0).hypot(place.at.1 - at.1);
        if d <= SAME_PLACE && best.is_none_or(|(_, b)| d <= b) {
            best = Some((nr, d));
        }
    }
    best.map(|(nr, _)| nr)
}

/// The first place in `places` where the pen touched within [`SAME_PLACE`] of the screen point `at`: where a stroke
/// pressed there starts, before any later visit or lift at the same place.
#[cfg(feature = "egui")]
pub(crate) fn first_touch(places: &[Place], at: (f64, f64)) -> Option<usize> {
    places.iter().position(|place| place.contact && (place.at.0 - at.0).hypot(place.at.1 - at.1) <= SAME_PLACE)
}

/// How far the stroke under way has come through the pen's places.
#[cfg(feature = "egui")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    /// The pen has not touched yet: a press found a hover, or a barrel button is held over one.
    #[default]
    Hover,
    Touch,
    /// The pen lifted: the places after its next touch are a later stroke's.
    Lifted,
}

#[cfg(feature = "egui")]
impl Phase {
    /// Where the stroke is once it used `places` too.
    pub fn after(self, places: &[Place]) -> Self {
        places.iter().fold(self, |phase, place| match (phase, place.contact) {
            (Self::Hover, true) => Self::Touch,
            (Self::Touch, false) => Self::Lifted,
            (phase, _) => phase,
        })
    }
}

/// How many of `places` a stroke at `phase` can use: up to where the pen touches again after its lift, which is a
/// later stroke's.
#[cfg(feature = "egui")]
pub(crate) fn this_stroke(places: &[Place], phase: Phase) -> usize {
    let mut phase = phase;
    for (nr, place) in places.iter().enumerate() {
        if phase == Phase::Lifted && place.contact {
            return nr;
        }
        phase = phase.after(std::slice::from_ref(place));
    }
    places.len()
}

/// The touches at the end of `places`, when the pen still touches: a frame can end after the touch's cursor move and
/// before its click, and the press in the next frame is to start there.
#[cfg(feature = "egui")]
pub(crate) fn pressing(places: &[Place]) -> &[Place] {
    &places[places.iter().rposition(|place| !place.contact).map_or(0, |nr| nr + 1)..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(x: f64, y: f64) -> Place {
        Place { at: (x, y), contact: true }
    }

    #[test]
    fn the_nearest_place_is_found_within_reach_only() {
        let places = [place(10.0, 10.0), place(14.6, 12.2), place(18.0, 15.0), place(14.4, 12.0)];
        assert_eq!(nearest(&places, (14.0, 12.0)), Some(3), "the nearer of two places near the cursor");
        assert_eq!(nearest(&places, (30.0, 30.0)), None, "no place near: the move is left as it is");
    }

    /// A frame with a release and no move still needs to know where the window is.
    #[test]
    fn the_last_window_origin_outlives_the_frame_that_took_its_move() {
        let mut path = PenPath::new();
        path.moved(Move { to: (5, 6), origin: (-900, 40) });
        let Taken { moves, origin, .. } = path.take();
        assert_eq!(moves.len(), 1);
        assert_eq!(origin, None, "no move came before this frame's");
        let Taken { moves, origin, .. } = path.take();
        assert!(moves.is_empty(), "each move is given once");
        assert_eq!(origin, Some((-900, 40)));
    }

    /// A frame that ends with the pen touching and no button down yet: the touches wait for the press, a hover does
    /// not.
    #[cfg(feature = "egui")]
    #[test]
    fn a_touch_waits_for_its_press_and_a_hover_does_not() {
        let hover = Place { at: (1.0, 0.0), contact: false };
        assert_eq!(pressing(&[hover, place(2.0, 0.0), place(3.0, 0.0)]), [place(2.0, 0.0), place(3.0, 0.0)]);
        assert!(pressing(&[place(2.0, 0.0), hover]).is_empty(), "the pen lifted");
        assert!(pressing(&[hover]).is_empty());
    }

    /// The driver maps the pen another way: the places from before are not where the pen was in the new mapping.
    #[test]
    fn a_remap_drops_the_old_places_and_is_told_once() {
        let mut path = PenPath::new();
        path.reported(place(1.0, 0.0));
        path.remap();
        path.reported(place(2.0, 0.0));
        let taken = path.take();
        assert!(taken.remapped);
        assert_eq!(taken.places.iter().map(|p| p.at.0).collect::<Vec<_>>(), [2.0]);
        assert!(!path.take().remapped);
    }

    #[test]
    fn unused_places_go_ahead_of_new_ones_and_stay_bounded() {
        let mut path = PenPath::new();
        path.reported(place(1.0, 0.0));
        let places = path.take().places;
        path.reported(place(2.0, 0.0));
        path.keep(places);
        let places = path.take().places;
        assert_eq!(places.iter().map(|p| p.at.0).collect::<Vec<_>>(), [1.0, 2.0]);
        for x in 0..MOST + 10 {
            path.reported(place(x as f64, 0.0));
        }
        path.keep(vec![place(-1.0, 0.0)]);
        let places = path.take().places;
        assert_eq!(places.len(), MOST);
        assert_eq!(places.last().map(|p| p.at.0), Some((MOST + 9) as f64), "the newest are kept");
    }
}
