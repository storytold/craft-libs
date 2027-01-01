use crate::{Comment, Frame, Pin};
use serde::{Deserialize, Serialize};

/// Editable helpers belonging to one embedded graph canvas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CanvasAnnotations {
    #[serde(default)]
    pub frames: Vec<Frame>,
    #[serde(default)]
    pub comments: Vec<Comment>,
    #[serde(default)]
    pub pins: Vec<Pin>,
}

impl CanvasAnnotations {
    /// Whether the canvas has no frames, comments or pins.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.comments.is_empty() && self.pins.is_empty()
    }

    /// The next annotation id, or none when all ids have been exhausted.
    pub fn next_id(&self) -> Option<u64> {
        let ids = || {
            self.frames.iter().map(|frame| frame.id).chain(self.comments.iter().map(|comment| comment.id)).chain(self.pins.iter().map(|pin| pin.id))
        };
        if let Some(next) = ids().max().unwrap_or(0).checked_add(1) {
            return Some(next);
        }

        let used: std::collections::BTreeSet<_> = ids().collect();
        (1..=u64::MAX).find(|id| !used.contains(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maximum_id_leaves_the_unused_ids_available() {
        let pin = |id| Pin { id, name: String::new(), pos: [0.0; 2] };
        let mut canvas = CanvasAnnotations::default();
        assert_eq!(canvas.next_id(), Some(1));
        canvas.pins.push(pin(4));
        assert_eq!(canvas.next_id(), Some(5));
        canvas.pins.push(pin(u64::MAX));
        assert_eq!(canvas.next_id(), Some(1));
        canvas.pins.push(pin(1));
        assert_eq!(canvas.next_id(), Some(2));
    }
}
