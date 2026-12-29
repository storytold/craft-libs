use super::{MixedDepthRuns, PatternStamp, SampleGrid, SevenLevelRuns};
use craft_material_document::{PatternGraph, PatternNode, PatternNodeKind};

/// The order in which the stamps draw. The visits come from the CPU or from the records of a device.
pub(super) struct DrawOrder {
    pub(super) grayscale: bool,
    /// Whether the tree has six levels and its stamps are not culled.
    pub(super) six_level: bool,
    pub(super) quadrant_fork: Option<crate::pattern::quadrant_fork::QuadrantFork>,
    pub(super) underfilled: Option<crate::pattern::underfilled_quadrants::UnderfilledQuadrants>,
    pub(super) seven_level_runs: Option<SevenLevelRuns>,
    pub(super) terminal_quadrants: Option<crate::pattern::terminal_quadrants::TerminalQuadrants>,
    pub(super) sparse_runs: Option<crate::pattern::tile_runs::SparseQuadrantRuns>,
    pub(super) mixed_depth_runs: Option<MixedDepthRuns>,
    pub(super) repeated_six_level: Option<crate::pattern::repeated_six_level::RepeatedSixLevelRuns>,
}

impl DrawOrder {
    pub(super) fn visit(&mut self, node: &PatternNode, depth: u32, retained: usize) {
        if self.quadrant_fork.as_mut().is_some_and(|fork| !fork.visit(node, depth, retained)) {
            self.quadrant_fork = None;
        }
        if self.underfilled.as_mut().is_some_and(|runs| !runs.visit(node, depth, retained)) {
            self.underfilled = None;
        }
        if self.seven_level_runs.as_mut().is_some_and(|runs| !runs.visit(node, depth, retained)) {
            self.seven_level_runs = None;
        }
        if self.terminal_quadrants.as_mut().is_some_and(|runs| !runs.visit(node, depth, retained)) {
            self.terminal_quadrants = None;
        }
        if self.sparse_runs.as_ref().is_some_and(|runs| !runs.visit(node, depth)) {
            self.sparse_runs = None;
        }
        if self.mixed_depth_runs.as_mut().is_some_and(|runs| !runs.visit(node, depth, retained)) {
            self.mixed_depth_runs = None;
        }
    }

    pub(super) fn draw(&mut self, stamp: &PatternStamp, retained: usize, has_background: bool, weights: &[f32], grid: Option<&SampleGrid>) -> bool {
        if self.quadrant_fork.as_mut().is_some_and(|fork| !fork.draw(stamp, weights, grid)) {
            self.quadrant_fork = None;
        }

        // A draw that misses the grid still belongs to its grandchild's run
        if self.seven_level_runs.as_mut().is_some_and(|runs| !runs.draw(stamp)) {
            self.seven_level_runs = None;
        }

        // Later visits can read assignments from discarded stamps
        // Raster setup needs the first stamp to validate depth weights
        let missed = (retained != 0 || has_background) && grid.is_some_and(|grid| grid.misses(stamp));
        if self.underfilled.as_mut().is_some_and(|runs| !runs.draw(stamp, weights, grid, retained, !missed)) {
            self.underfilled = None;
        }
        if self.sparse_runs.as_mut().is_some_and(|runs| runs.draw(stamp, weights, !missed).is_none()) {
            self.sparse_runs = None;
        }
        if self.mixed_depth_runs.as_mut().is_some_and(|runs| !runs.draw(stamp, weights, !missed)) {
            self.mixed_depth_runs = None;
        }
        if self.repeated_six_level.as_mut().is_some_and(|runs| runs.record(stamp, weights, grid, !missed).is_none()) {
            self.repeated_six_level = None;
        }
        if self.terminal_quadrants.as_mut().is_some_and(|runs| !runs.draw(stamp, weights, grid, !missed)) {
            self.terminal_quadrants = None;
        }
        missed
    }

    pub(super) fn iteration(&mut self, graph: &PatternGraph, node: &PatternNode, depth: u32, count: u32, repeated_roots: &mut Option<usize>) {
        if self.grayscale
            && Some(node.id) == graph.root
            && node.children.first() == Some(&None)
            && !graph.nodes.iter().any(|other| other.id != node.id && other.kind == PatternNodeKind::Iterate)
        {
            *repeated_roots = Some(0);
            if self.six_level && count > 1 {
                self.repeated_six_level = Some(crate::pattern::repeated_six_level::RepeatedSixLevelRuns::default());
            }
        }
        let initial = node.children.first().is_some_and(Option::is_some);
        if depth > 0 && count > 0 && (count > 1 || initial) && node.children.get(1).is_some_and(Option::is_some) {
            self.seven_level_runs = None;
            if initial || self.mixed_depth_runs.as_mut().is_some_and(|runs| !runs.repeat_parent(depth, count - 1)) {
                self.mixed_depth_runs = None;
            }
        }
    }
}
