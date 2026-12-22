//! What the page reader knows and a [`DisplayList`](super::DisplayList) doesn't say: which fills
//! are outlined strokes, which images are sampled shadings, and which images fade.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use kurbo::{Affine, BezPath, PathEl, Stroke};

/// A stroke as the page draws it.
#[derive(Debug)]
pub(super) struct StrokeNote {
    /// The stroked path, in user space.
    pub path: BezPath,
    /// Its width, caps, joins and dashes, in user space.
    pub style: Stroke,
    /// User space to page space.
    pub transform: Affine,
}

/// By the address of an image's samples, their channels and the value of an empty one: the samples,
/// and which channels are used.
type UsedChannels = HashMap<(usize, usize, u8), (Arc<[u8]>, Vec<bool>)>;

/// Notes on one page's [`DisplayList`](super::DisplayList).
#[derive(Debug, Default)]
pub(super) struct PageNotes {
    /// Strokes by a hash of their outline, with the outline; `None` when they aren't noted. A
    /// fill of exactly that outline paints what the stroke paints, wherever it comes from.
    strokes: Option<HashMap<u64, Vec<(BezPath, StrokeNote)>>>,
    /// Samples of the images read from shadings, by address. Holding them keeps the addresses
    /// from being used again.
    shadings: HashMap<usize, Arc<[u8]>>,
    /// Soft masks of images that fade ([`fades`]), by address, held likewise.
    fading: HashMap<usize, Arc<[u8]>>,
    /// What [`Self::used_channels`] found, held likewise.
    used: RefCell<UsedChannels>,
}

impl PageNotes {
    /// Which of the `channels` of an image's interleaved `samples` have a value other than `empty`.
    /// Looked up once per image: a pattern can place one ten thousand times.
    pub fn used_channels(&self, samples: &Arc<[u8]>, channels: usize, empty: u8) -> Vec<bool> {
        let key = (address(samples), channels, empty);
        if let Some((_, used)) = self.used.borrow().get(&key) {
            return used.clone();
        }
        let mut used = vec![false; channels];
        for pixel in samples.chunks_exact(channels.max(1)) {
            used.iter_mut().zip(pixel).for_each(|(used, v)| *used |= *v != empty);
            if used.iter().all(|u| *u) {
                break;
            }
        }
        self.used.borrow_mut().insert(key, (samples.clone(), used.clone()));
        used
    }

    /// Notes that take strokes when `strokes`.
    pub fn new(strokes: bool) -> Self {
        Self { strokes: strokes.then(HashMap::new), shadings: HashMap::new(), fading: HashMap::new(), used: RefCell::default() }
    }

    /// Notes that `outline` (page space) is `path` stroked with `style`. A stroke whose
    /// transform can't be inverted stays an outline.
    pub fn add_stroke(&mut self, path: &BezPath, style: &Stroke, transform: Affine, outline: &BezPath) {
        let Some(strokes) = &mut self.strokes else { return };
        let det = transform.determinant().abs();
        if !(det.is_finite() && det > f64::EPSILON) || outline.elements().is_empty() {
            return;
        }
        let same = strokes.entry(key(outline)).or_default();
        if same.iter().all(|(o, _)| o != outline) {
            same.push((outline.clone(), StrokeNote { path: path.clone(), style: style.clone(), transform }));
        }
    }

    /// The stroke whose outline is `path`.
    pub fn stroke(&self, path: &BezPath) -> Option<&StrokeNote> {
        let strokes = self.strokes.as_ref().filter(|s| !s.is_empty())?;
        strokes.get(&key(path))?.iter().find(|(o, _)| o == path).map(|(_, note)| note)
    }

    /// Notes that an image with these samples is a shading.
    pub fn add_shading(&mut self, samples: &Arc<[u8]>) {
        self.shadings.insert(address(samples), samples.clone());
    }

    /// Whether an image with these samples is a shading.
    pub fn is_shading(&self, samples: &Arc<[u8]>) -> bool {
        self.shadings.contains_key(&address(samples))
    }

    /// Notes that an image's soft mask fades.
    pub fn add_fading(&mut self, smask: &Arc<[u8]>) {
        self.fading.insert(address(smask), smask.clone());
    }

    /// Whether an image's soft mask is noted as one that fades.
    pub fn is_fading(&self, smask: &Arc<[u8]>) -> bool {
        self.fading.contains_key(&address(smask))
    }
}

/// Whether `alpha` changes from pixel to pixel by more than on and off: one opacity everywhere
/// doesn't, nor does a shape cut out with hard edges.
pub(super) fn fades(alpha: &[u8]) -> bool {
    alpha.iter().any(|a| !matches!(a, 0 | 255)) && alpha.windows(2).any(|w| w[0] != w[1])
}

fn address(samples: &Arc<[u8]>) -> usize {
    samples.as_ptr().addr()
}

fn key(path: &BezPath) -> u64 {
    let mut h = DefaultHasher::new();
    for el in path.elements() {
        std::mem::discriminant(el).hash(&mut h);
        let points = match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => [Some(p), None, None],
            PathEl::QuadTo(a, p) => [Some(a), Some(p), None],
            PathEl::CurveTo(a, b, p) => [Some(a), Some(b), Some(p)],
            PathEl::ClosePath => [None; 3],
        };
        for p in points.into_iter().flatten() {
            // Adding zero makes -0.0 hash as the 0.0 it equals.
            ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits()).hash(&mut h);
        }
    }
    h.finish()
}
