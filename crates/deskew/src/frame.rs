//! Finding and clearing the dark frame a scanner leaves along the image's edges.

use crate::grid::{EDGE_STEP, Grid, INK};

impl Grid {
    /// Clear a scanner's dark border, a punched hole or a shadow along the edge: every
    /// component reaching within 1% of the grid's longer side of an edge that lies along that
    /// edge (see [`Component::is_frame`]). Such a frame is square to the image, not to the
    /// content, and would pull the measured angle towards zero. A printed rule running off the
    /// page stays. A frame need not be dark enough for ink, only far enough from the paper for
    /// its edges to vote.
    pub(crate) fn clear_frame(&mut self) {
        let (w, h) = (self.width, self.height);
        let paper = self.median();
        let threshold = INK.min(paper.saturating_add(EDGE_STEP));
        // What replaces the frame must neither be ink nor make an edge with the paper.
        let fill = if paper < INK { paper } else { 0 };
        let reach = (w.max(h) / 100).max(1);
        let mut open: Vec<bool> = self.levels.iter().map(|&l| l >= threshold).collect();
        for y in 0..h {
            let edge_row = y < reach || y.saturating_add(reach) >= h;
            for x in 0..w {
                if (edge_row || x < reach || x.saturating_add(reach) >= w) && is_open(&open, w, x, y) {
                    let component = Component::take(&mut open, (w, h), (x, y));
                    if component.is_frame((w, h), reach) {
                        self.fill(&component, fill);
                    }
                }
            }
        }
    }

    /// The level half the grid is at or below: the paper's, on a page.
    fn median(&self) -> u8 {
        let mut counts = [0usize; 256];
        for &level in &self.levels {
            if let Some(count) = counts.get_mut(usize::from(level)) {
                *count = count.saturating_add(1);
            }
        }
        let mut seen = 0usize;
        (0..=u8::MAX)
            .zip(counts)
            .find(|&(_, count)| {
                seen = seen.saturating_add(count);
                seen.saturating_mul(2) >= self.levels.len()
            })
            .map_or(0, |(level, _)| level)
    }

    fn fill(&mut self, component: &Component, level: u8) {
        for run in &component.runs {
            let start = run.row.saturating_mul(self.width);
            if let Some(levels) = self.levels.get_mut(start.saturating_add(run.first)..=start.saturating_add(run.last)) {
                levels.fill(level);
            }
        }
    }
}

/// Whether `(x, y)` is in the mask `open`, `width` wide.
fn is_open(open: &[bool], width: usize, x: usize, y: usize) -> bool {
    x < width && open.get(y.saturating_mul(width).saturating_add(x)).copied().unwrap_or(false)
}

/// Columns `first..=last` of a row.
struct Run {
    row: usize,
    first: usize,
    last: usize,
}

/// An 8-connected set of pixels.
struct Component {
    runs: Vec<Run>,
}

impl Component {
    /// Take the component at `(x, y)` out of the `w × h` mask `open`, a horizontal run at a
    /// time: each run is taken whole, and each run touching it in the rows above and below is
    /// queued once.
    fn take(open: &mut [bool], (w, h): (usize, usize), (x, y): (usize, usize)) -> Self {
        let mut runs = Vec::new();
        let mut queue = vec![(x, y)];
        while let Some((seed, row)) = queue.pop() {
            if !is_open(open, w, seed, row) {
                continue;
            }
            let (mut first, mut last) = (seed, seed);
            while first > 0 && is_open(open, w, first - 1, row) {
                first -= 1;
            }
            while is_open(open, w, last + 1, row) {
                last += 1;
            }
            let start = row.saturating_mul(w);
            if let Some(taken) = open.get_mut(start.saturating_add(first)..=start.saturating_add(last)) {
                taken.fill(false);
            }
            for next in [row.checked_sub(1), row.checked_add(1).filter(|&r| r < h)].into_iter().flatten() {
                let mut x = first.saturating_sub(1);
                while x <= last + 1 {
                    if is_open(open, w, x, next) {
                        queue.push((x, next));
                        while is_open(open, w, x, next) {
                            x += 1;
                        }
                    }
                    x += 1;
                }
            }
            runs.push(Run { row, first, last });
        }
        Self { runs }
    }

    /// Whether the component lies along an edge of the `w × h` grid: its contact with the
    /// `reach` pixels there is at least half as long as it extends away from that edge. A
    /// border, hole or shadow does; a rule running off the page meets the edge end on.
    fn is_frame(&self, (w, h): (usize, usize), reach: usize) -> bool {
        let extent = |from: usize, to: usize| to.saturating_sub(from).saturating_add(1);
        let min = |of: fn(&Run) -> usize| self.runs.iter().map(of).min().unwrap_or(0);
        let max = |of: fn(&Run) -> usize| self.runs.iter().map(of).max().unwrap_or(0);
        let across = extent(min(|r| r.first), max(|r| r.last));
        let down = extent(min(|r| r.row), max(|r| r.row));
        let rows = |touches: &dyn Fn(&Run) -> bool| distinct(self.runs.iter().filter(|r| touches(r)).map(|r| r.row).collect());
        let columns = |touches: &dyn Fn(&Run) -> bool| distinct(self.runs.iter().filter(|r| touches(r)).flat_map(|r| r.first..=r.last).collect());
        let along = |contact: usize, extent: usize| contact.saturating_mul(2) >= extent;
        along(rows(&|r| r.first < reach), across)
            || along(rows(&|r| r.last.saturating_add(reach) >= w), across)
            || along(columns(&|r| r.row < reach), down)
            || along(columns(&|r| r.row.saturating_add(reach) >= h), down)
    }
}

fn distinct(mut values: Vec<usize>) -> usize {
    values.sort_unstable();
    values.dedup();
    values.len()
}
