// Copyright 2025 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::RenderMode;
use crate::dispatch::Dispatcher;
use crate::fine::{Fine, FineKernel};
use crate::kurbo::{Affine, BezPath, Rect, Stroke};
use crate::layer_manager::LayerManager;
use crate::peniko::{BlendMode, Fill};
use crate::region::Regions;
use vello_common::clip::ClipContext;
use vello_common::coarse::{Cmd, LayerKind, MODE_CPU, Wide, WideTilesBbox};
use vello_common::color::palette::css::TRANSPARENT;
use vello_common::encode::EncodedPaint;
use vello_common::fearless_simd::{Level, Simd};
use vello_common::filter_effects::Filter;
use vello_common::mask::Mask;
use vello_common::paint::{ImageResolver, Paint, PremulColor};
use vello_common::pixmap::Pixmap;
use vello_common::render_graph::{RenderGraph, RenderNodeKind};
use vello_common::strip_generator::{StripGenerator, StripStorage};

/// Single-threaded implementation of the rendering dispatcher.
///
/// This dispatcher handles the entire rendering pipeline on a single thread,
/// including path rasterization, layer composition, and filter effects.
/// It maintains the coarse tile grid (`Wide`), strip generation for paths,
/// and the render graph for managing layer dependencies and filter effects.
#[derive(Debug)]
pub(crate) struct SingleThreadedDispatcher {
    /// Coarse tile grid containing rendering commands for each wide tile.
    wide: Wide,
    /// Clip context for managing non-isolated clipping.
    clip_context: ClipContext,
    /// Generator for converting paths into coverage strips.
    strip_generator: StripGenerator,
    /// Storage for alpha coverage data from strip generation.
    strip_storage: StripStorage,
    /// SIMD level for fearless SIMD dispatch.
    level: Level,
    /// Counter for generating unique layer IDs.
    layer_id_next: u32,
    /// Dependency graph tracking layer relationships and filter effects.
    render_graph: RenderGraph,
    /// PdfCraft patch (1): a path was left out because the scene's coverage was full.
    coverage_full: bool,
    /// PdfCraft patch (1): the most coverage values the scene keeps
    /// ([`Dispatcher::set_max_coverage`]).
    max_coverage: usize,
}

impl SingleThreadedDispatcher {
    /// Creates a new single-threaded dispatcher for the given dimensions.
    ///
    /// # Arguments
    /// * `width` - Width of the rendering surface in pixels.
    /// * `height` - Height of the rendering surface in pixels.
    /// * `level` - SIMD level to use for rasterization.
    ///
    /// # Notes
    /// The root layer (`layer_id` 0) is created immediately and must be node 0
    /// in the render graph for proper rendering order.
    pub(crate) fn new(width: u16, height: u16, level: Level) -> Self {
        let wide = Wide::<MODE_CPU>::new(width, height);
        let strip_generator = StripGenerator::new(width, height, level);
        let clip_context = ClipContext::new();
        let strip_storage = StripStorage::default();
        let mut render_graph = RenderGraph::new();

        // Create root node (layer_id 0) as the first node (will be node 0).
        // This ensures the root layer is always rendered last in the execution order.
        let wtile_bbox = WideTilesBbox::new(0, 0, wide.width_tiles(), wide.height_tiles());
        let root_node = render_graph.add_node(RenderNodeKind::RootLayer {
            layer_id: 0,
            wtile_bbox,
        });
        assert_eq!(root_node, 0, "Root node must be node 0");

        Self {
            wide,
            clip_context,
            strip_generator,
            strip_storage,
            level,
            layer_id_next: 0,
            render_graph,
            coverage_full: false,
            max_coverage: usize::MAX,
        }
    }

    /// PdfCraft patch (1): whether the scene has room for the coverage of one more path
    /// ([`StripStorage::room_for_path`]). Once it hasn't, the path and every later one are left
    /// out, and [`Dispatcher::coverage_full`] says so.
    fn room_for_path(&mut self) -> bool {
        // Full stays full: a single path may still fit where two did not.
        self.coverage_full = self.coverage_full || !self.fits(1);
        !self.coverage_full
    }

    /// Craft patch (image masks and the soft mask): whether the coverage of `paths` more paths, each
    /// over the whole surface, stays within the most that the scene keeps.
    fn fits(&self, paths: usize) -> bool {
        let (width, height) = (self.strip_generator.width(), self.strip_generator.height());
        self.strip_storage
            .room_for_paths_within(width, height, paths, self.max_coverage)
    }

    /// Rasterizes the scene using f32 precision (high quality).
    ///
    /// This dispatches to the appropriate SIMD implementation based on the
    /// configured level, using f32 for intermediate calculations.
    #[cfg(feature = "f32_pipeline")]
    fn rasterize_f32(
        &self,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        use crate::fine::F32Kernel;
        use vello_common::fearless_simd::dispatch;
        dispatch!(self.level, simd => self.rasterize_with::<_, F32Kernel>(simd, buffer, width, height, encoded_paints, image_resolver));
    }

    /// Rasterizes the scene using u8 precision (fast).
    ///
    /// This dispatches to the appropriate SIMD implementation based on the
    /// configured level, using u8 for intermediate calculations to maximize speed.
    #[cfg(feature = "u8_pipeline")]
    fn rasterize_u8(
        &self,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        use crate::fine::U8Kernel;
        use vello_common::fearless_simd::dispatch;
        dispatch!(self.level, simd => self.rasterize_with::<_, U8Kernel>(simd, buffer, width, height, encoded_paints, image_resolver));
    }

    /// Core rasterization dispatcher that chooses between simple and filter-aware paths.
    ///
    /// # Type Parameters
    /// * `S` - SIMD implementation to use.
    /// * `F` - Fine rasterization kernel (determines precision).
    ///
    /// If the scene contains filter effects, uses the filter-aware path which maintains
    /// intermediate layer buffers. Otherwise, uses the simpler direct rasterization path.
    fn rasterize_with<S: Simd, F: FineKernel<S>>(
        &self,
        simd: S,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        let mut layer_manager = LayerManager::new();

        if self.has_filters() {
            // Use filter-aware path that maintains layer buffers for filter effects.
            self.rasterize_with_filters::<S, F>(
                simd,
                buffer,
                width,
                height,
                encoded_paints,
                image_resolver,
                &mut layer_manager,
            );
        } else {
            // Use simple direct rasterization for scenes without filters.
            self.rasterize_simple::<S, F>(
                simd,
                buffer,
                width,
                height,
                encoded_paints,
                image_resolver,
            );
        }
    }

    /// Rasterizes a scene with filter effects using dependency-ordered execution.
    ///
    /// This processes the render graph in topological order, ensuring that filtered
    /// layers are rendered into intermediate buffers before being composed. Each
    /// filter layer is rendered to its own pixmap, the filter is applied, and then
    /// the result is stored in the layer manager for use by dependent layers.
    ///
    /// # Render Graph Execution
    /// - `FilterLayer` nodes: Render to intermediate buffer, apply filter, store result.
    /// - `RootLayer` node: Final composition to output buffer.
    fn rasterize_with_filters<S: Simd, F: FineKernel<S>>(
        &self,
        simd: S,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
        layer_manager: &mut LayerManager,
    ) {
        let mut fine = Fine::<S, F>::new(simd);

        // Process nodes in dependency order (filtered layers before their consumers).
        for node_id in self.render_graph.execution_order() {
            let node = &self.render_graph.nodes[node_id];

            match &node.kind {
                RenderNodeKind::FilterLayer {
                    layer_id,
                    filter,
                    wtile_bbox,
                    transform,
                } => {
                    // Allocate intermediate buffer for this filtered layer.
                    let bbox_width = wtile_bbox.width_px();
                    let bbox_height = wtile_bbox.height_px();
                    let mut pixmap = Pixmap::new(bbox_width, bbox_height);
                    // TODO: Re-use this allocation by adding a .configure() or similar method
                    // to avoid allocating the internal Vec<Region> on every filtered layer.
                    let mut regions =
                        Regions::new(bbox_width, bbox_height, pixmap.data_as_u8_slice_mut());

                    // Render each tile in the layer's bounding box.
                    regions.update_regions(|region| {
                        // Convert region-local coords to global wtile coords.
                        let x = wtile_bbox.x0() + region.x;
                        let y = wtile_bbox.y0() + region.y;

                        self.process_layer_tile(
                            &mut fine,
                            x,
                            y,
                            *layer_id,
                            PremulColor::from_alpha_color(TRANSPARENT),
                            layer_manager,
                            encoded_paints,
                            image_resolver,
                        );

                        debug_assert_eq!(
                            fine.blend_buf.len(),
                            1,
                            "blend buffer should contain exactly one layer after tile processing"
                        );

                        fine.pack(region);
                    });

                    // Apply the filter effect to the completed layer.
                    fine.filter_layer(&mut pixmap, filter, layer_manager, *transform);

                    // Save the filtered pixmap to disk for debugging.
                    // #[cfg(all(debug_assertions, feature = "std", feature = "png"))]
                    // save_filtered_layer_debug(&pixmap, *layer_id);

                    // Store the filtered result for use by dependent layers.
                    layer_manager.register_layer(*layer_id, *wtile_bbox, pixmap);
                }
                RenderNodeKind::RootLayer {
                    layer_id,
                    wtile_bbox: _,
                } => {
                    // Final composition directly to output buffer.
                    let mut regions = Regions::new(width, height, buffer);
                    regions.update_regions(|region| {
                        // Use the background color from the wide tile.
                        let bg = self.wide.get(region.x, region.y).bg;
                        self.process_layer_tile(
                            &mut fine,
                            region.x,
                            region.y,
                            *layer_id,
                            bg,
                            layer_manager,
                            encoded_paints,
                            image_resolver,
                        );

                        debug_assert_eq!(
                            fine.blend_buf.len(),
                            1,
                            "blend buffer should contain exactly one layer after tile processing"
                        );

                        fine.pack(region);
                    });
                }
            }
        }
    }

    /// Processes all rendering commands for a single layer within a specific tile.
    ///
    /// This handles the complex logic of composing filtered layers by:
    /// 1. Running normal rendering commands in sequence.
    /// 2. When encountering a filtered layer reference, compositing its pre-rendered
    ///    content from the layer manager.
    /// 3. Skipping the filtered layer's internal commands (already rendered separately).
    ///
    /// # Arguments
    /// * `fine` - The fine rasterizer instance.
    /// * `x`, `y` - Wide tile coordinates.
    /// * `layer_id` - The layer being processed.
    /// * `clear_color` - Initial color for the tile.
    /// * `layer_manager` - Storage for filtered layer buffers.
    /// * `encoded_paints` - Paint definitions for the scene.
    /// * `image_resolver` - Resolver for looking up opaque image IDs.
    fn process_layer_tile<S: Simd, F: FineKernel<S>>(
        &self,
        fine: &mut Fine<S, F>,
        x: u16,
        y: u16,
        layer_id: u32,
        clear_color: PremulColor,
        layer_manager: &mut LayerManager,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        let wtile = &self.wide.get(x, y);
        fine.set_coords(x, y);
        fine.clear(clear_color);

        // Process all commands in this layer's render range.
        // It can happen that the layer has no associated ranges in this wide tile in
        // case they have been cleared by setting a new wide tile background, for example
        // when filling a full-tile opaque solid color.
        let Some(ranges) = wtile.layer_cmd_ranges.get(&layer_id) else {
            return;
        };

        let mut cmd_idx = ranges.render_range.start;
        while cmd_idx < ranges.render_range.end {
            let cmd: &Cmd = &wtile.cmds[cmd_idx];

            fine.run_cmd(
                cmd,
                &self.strip_storage.alphas,
                encoded_paints,
                image_resolver,
                &self.wide.attrs,
            );

            // Special handling for filtered layer composition.
            // Filtered layers have already been rendered and stored in layer_manager.
            // Here we composite them into the current buffer, with special handling for clipping.
            if let Cmd::PushBuf(
                LayerKind::Filtered(child_layer_id) | LayerKind::ShapedFiltered(child_layer_id),
                _,
            ) = cmd
            {
                // Unlike above, the unwrap is safe here because as long as the filtered layer
                // is referenced in the wide tile, it must have associated layer ranges.
                let filtered_ranges = wtile.layer_cmd_ranges.get(child_layer_id).unwrap();

                // Check what comes after the filtered layer push to determine clipping state
                match wtile.cmds.get(cmd_idx + 1) {
                    // Zero-clip region: tile is completely outside the clip path.
                    // The layer was already rendered for filtering, but we skip compositing
                    // since this tile is entirely clipped out.
                    // (PushZeroClip only appears for clipped filter layers)
                    // See https://github.com/linebender/vello/pull/1541/ for why we
                    // add the ID check.
                    Some(Cmd::PushZeroClip(id)) if *id == *child_layer_id => {
                        // If we have a zero-clip, it means that the whole layer should not be drawn.
                        // Therefore, we want to skip to the very end so that only `PopBuf` will
                        // be run. Therefore, we jump to `filtered_ranges.full_range.end - 1`.
                        cmd_idx = filtered_ranges.full_range.end - 1;
                        continue;
                    }

                    // Partial clip: push the clip buffer, then composite the filtered layer
                    Some(Cmd::PushBuf(LayerKind::Clip(id), _)) if *id == *child_layer_id => {
                        fine.run_cmd(
                            &wtile.cmds[cmd_idx + 1],
                            &self.strip_storage.alphas,
                            encoded_paints,
                            image_resolver,
                            &self.wide.attrs,
                        );
                        cmd_idx += 1;

                        if let Some(mut region) =
                            layer_manager.layer_tile_region_mut(*child_layer_id, x, y)
                        {
                            fine.unpack(&mut region);
                        }
                    }

                    // No clip or fully inside clip: composite the filtered layer directly
                    _ => {
                        if let Some(mut region) =
                            layer_manager.layer_tile_region_mut(*child_layer_id, x, y)
                        {
                            fine.unpack(&mut region);
                        }
                    }
                }

                // Skip past the filtered layer's internal commands, as they were already
                // rendered when the FilterLayer node was processed earlier.
                cmd_idx = filtered_ranges.render_range.end.max(cmd_idx + 1);
            } else {
                cmd_idx += 1;
            }
        }
    }

    /// Simple rasterization path for scenes without filter effects.
    ///
    /// This directly processes each tile's commands without maintaining intermediate
    /// layer buffers. All rendering happens in a single pass directly to the output buffer.
    /// This is more efficient than the filter-aware path when no filters are present.
    fn rasterize_simple<S: Simd, F: FineKernel<S>>(
        &self,
        simd: S,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        let mut regions = Regions::new(width, height, buffer);
        let mut fine = Fine::<S, F>::new(simd);

        regions.update_regions(|region| {
            let x = region.x;
            let y = region.y;

            let wtile = self.wide.get(x, y);
            fine.set_coords(x, y);

            // Clear to background and process all commands in order.
            fine.clear(wtile.bg);
            for cmd in &wtile.cmds {
                fine.run_cmd(
                    cmd,
                    &self.strip_storage.alphas,
                    encoded_paints,
                    image_resolver,
                    &self.wide.attrs,
                );
            }

            fine.pack(region);
        });
    }

    /// Returns true if the scene contains any filter effects.
    fn has_filters(&self) -> bool {
        self.render_graph.has_filters()
    }

    /// Composites at an offset using f32 precision (high quality).
    #[cfg(feature = "f32_pipeline")]
    fn composite_at_offset_f32(
        &self,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        dst_x: u16,
        dst_y: u16,
        dst_buffer_width: u16,
        dst_buffer_height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        use crate::fine::F32Kernel;
        use vello_common::fearless_simd::dispatch;
        dispatch!(self.level, simd => self.composite_at_offset_with::<_, F32Kernel>(
            simd, buffer, width, height, dst_x, dst_y, dst_buffer_width, dst_buffer_height, encoded_paints, image_resolver
        ));
    }

    /// Composites at an offset using u8 precision (fast).
    #[cfg(feature = "u8_pipeline")]
    fn composite_at_offset_u8(
        &self,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        dst_x: u16,
        dst_y: u16,
        dst_buffer_width: u16,
        dst_buffer_height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        use crate::fine::U8Kernel;
        use vello_common::fearless_simd::dispatch;
        dispatch!(self.level, simd => self.composite_at_offset_with::<_, U8Kernel>(
            simd, buffer, width, height, dst_x, dst_y, dst_buffer_width, dst_buffer_height, encoded_paints, image_resolver
        ));
    }

    /// Core implementation for compositing at an offset.
    ///
    /// Composites tiles sequentially, writing directly to the destination buffer
    /// at the specified offset.
    fn composite_at_offset_with<S: Simd, F: FineKernel<S>>(
        &self,
        simd: S,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        dst_x: u16,
        dst_y: u16,
        dst_buffer_width: u16,
        dst_buffer_height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        let mut regions = Regions::new_at_offset(
            width,
            height,
            dst_x,
            dst_y,
            dst_buffer_width,
            dst_buffer_height,
            buffer,
        );
        let mut fine = Fine::<S, F>::new(simd);

        regions.update_regions(|region| {
            let x = region.x;
            let y = region.y;

            let wtile = self.wide.get(x, y);
            fine.set_coords(x, y);

            // Unpack existing pixel data from the region instead of clearing,
            // so that rendering composites onto the existing pixmap contents.
            fine.unpack(region);
            for cmd in &wtile.cmds {
                fine.run_cmd(
                    cmd,
                    &self.strip_storage.alphas,
                    encoded_paints,
                    image_resolver,
                    &self.wide.attrs,
                );
            }
            fine.pack(region);
        });
    }
}

impl Dispatcher for SingleThreadedDispatcher {
    fn wide(&self) -> &Wide {
        &self.wide
    }

    fn fill_path(
        &mut self,
        path: &BezPath,
        fill_rule: Fill,
        transform: Affine,
        paint: Paint,
        blend_mode: BlendMode,
        aliasing_threshold: Option<u8>,
        mask: Option<Mask>,
        encoded_paints: &[EncodedPaint],
    ) {
        if !self.room_for_path() {
            return;
        }
        let wide = &mut self.wide;

        // Convert path to coverage strips.
        self.strip_generator.generate_filled_path(
            path,
            fill_rule,
            transform,
            aliasing_threshold,
            &mut self.strip_storage,
            self.clip_context.get(),
        );

        // Generate coarse-level commands from strips (thread_idx 0 for single-threaded).
        wide.generate(
            &self.strip_storage.strips,
            paint,
            blend_mode,
            0,
            mask,
            encoded_paints,
        );
    }

    fn stroke_path(
        &mut self,
        path: &BezPath,
        stroke: &Stroke,
        transform: Affine,
        paint: Paint,
        blend_mode: BlendMode,
        aliasing_threshold: Option<u8>,
        mask: Option<Mask>,
        encoded_paints: &[EncodedPaint],
    ) {
        if !self.room_for_path() {
            return;
        }
        let wide = &mut self.wide;

        // Convert stroked path to coverage strips.
        self.strip_generator.generate_stroked_path(
            path,
            stroke,
            transform,
            aliasing_threshold,
            &mut self.strip_storage,
            self.clip_context.get(),
        );

        // Generate coarse-level commands from strips (thread_idx 0 for single-threaded).
        wide.generate(
            &self.strip_storage.strips,
            paint,
            blend_mode,
            0,
            mask,
            encoded_paints,
        );
    }

    fn fill_rect_fast(
        &mut self,
        rect: &Rect,
        paint: Paint,
        blend_mode: BlendMode,
        mask: Option<Mask>,
        encoded_paints: &[EncodedPaint],
    ) {
        if !self.room_for_path() {
            return;
        }
        let wide = &mut self.wide;

        // Generate strips directly for the rectangle (bypasses path processing).
        self.strip_generator.generate_filled_rect_fast(
            rect,
            &mut self.strip_storage,
            self.clip_context.get(),
        );

        // Generate coarse-level commands from strips (thread_idx 0 for single-threaded).
        wide.generate(
            &self.strip_storage.strips,
            paint,
            blend_mode,
            0,
            mask,
            encoded_paints,
        );
    }

    fn push_layer(
        &mut self,
        clip_path: Option<&BezPath>,
        fill_rule: Fill,
        transform: Affine,
        blend_mode: BlendMode,
        opacity: f32,
        aliasing_threshold: Option<u8>,
        mask: Option<Mask>,
        filter: Option<Filter>,
    ) {
        // Allocate a new unique layer ID.
        self.layer_id_next += 1;

        // Generate clip coverage if a clip path is provided. PdfCraft patch (1): without room for
        // it the layer goes unclipped, as nothing can be drawn into it any more either.
        let clip = if let Some(c) = clip_path.filter(|_| self.room_for_path()) {
            self.strip_generator.generate_filled_path(
                c,
                fill_rule,
                transform,
                aliasing_threshold,
                &mut self.strip_storage,
                self.clip_context.get(),
            );

            Some(self.strip_storage.strips.as_slice())
        } else {
            None
        };

        // Push the layer onto the coarse tile stack and update render graph.
        self.wide.push_layer(
            self.layer_id_next,
            clip,
            blend_mode,
            mask,
            opacity,
            filter,
            transform,
            &mut self.render_graph,
            0,
        );
    }

    fn pop_layer(&mut self) {
        // Pop the current layer and update render graph.
        self.wide.pop_layer(&mut self.render_graph);
    }

    fn reset(&mut self) {
        // Clear all rendering state to prepare for a new scene.
        self.wide.reset();
        self.clip_context.reset();
        self.strip_generator.reset();
        self.strip_storage.clear();
        self.render_graph.clear();
        self.layer_id_next = 0;
        self.coverage_full = false;

        // Recreate root node as node 0 (required for proper execution order).
        let root_node = self.render_graph.add_node(RenderNodeKind::RootLayer {
            layer_id: 0,
            wtile_bbox: WideTilesBbox::new(0, 0, self.wide.width_tiles(), self.wide.height_tiles()),
        });
        debug_assert_eq!(root_node, 0, "Root node must be node 0");

        // Reset layer ID counter.
        self.layer_id_next = 0;
    }

    fn flush(&mut self, _encoded_paints: &[EncodedPaint]) {
        // No-op for single-threaded dispatcher (no work queue to flush).
    }

    fn set_alpha_is_shape(&mut self, alpha_is_shape: bool) {
        self.wide.set_alpha_is_shape(alpha_is_shape);
    }

    fn start_knockout_group(&mut self, over_backdrop: bool) {
        self.wide.start_knockout_group(over_backdrop);
    }

    fn coverage_full(&self) -> bool {
        self.coverage_full
    }

    fn room_to_draw_twice(
        &mut self,
        path: &BezPath,
        stroke: Option<&Stroke>,
        fill_rule: Fill,
        transform: Affine,
        aliasing_threshold: Option<u8>,
    ) -> bool {
        if self.coverage_full || self.fits(2) {
            return !self.coverage_full;
        }
        // A path that covers nothing inside the clip isn't missing when it is left out, so the paths
        // after it are still drawn. Its strips tell, which bounding boxes can't for every clip. They
        // cost what one of the two draws would, and are dropped here.
        let mut covered = StripStorage::default();
        let clip = self.clip_context.get();
        if let Some(stroke) = stroke {
            self.strip_generator.generate_stroked_path(
                path,
                stroke,
                transform,
                aliasing_threshold,
                &mut covered,
                clip,
            );
        } else {
            self.strip_generator.generate_filled_path(
                path,
                fill_rule,
                transform,
                aliasing_threshold,
                &mut covered,
                clip,
            );
        }
        self.coverage_full =
            covered.covers_surface(self.strip_generator.width(), self.strip_generator.height());
        false
    }

    fn set_max_coverage(&mut self, max: usize) {
        self.max_coverage = max;
    }

    fn rasterize(
        &self,
        buffer: &mut [u8],
        render_mode: RenderMode,
        width: u16,
        height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        // If only the u8 pipeline is enabled, then use it
        #[cfg(all(feature = "u8_pipeline", not(feature = "f32_pipeline")))]
        {
            let _ = render_mode;
            self.rasterize_u8(buffer, width, height, encoded_paints, image_resolver);
        }

        // If only the f32 pipeline is enabled, then use it
        #[cfg(all(feature = "f32_pipeline", not(feature = "u8_pipeline")))]
        {
            let _ = render_mode;
            self.rasterize_f32(buffer, width, height, encoded_paints, image_resolver);
        }

        // If both pipelines are enabled, select precision based on render mode parameter.
        #[cfg(all(feature = "u8_pipeline", feature = "f32_pipeline"))]
        match render_mode {
            RenderMode::OptimizeSpeed => {
                // Use u8 precision for faster rendering.
                self.rasterize_u8(buffer, width, height, encoded_paints, image_resolver);
            }
            RenderMode::OptimizeQuality => {
                // Use f32 precision for higher quality.
                self.rasterize_f32(buffer, width, height, encoded_paints, image_resolver);
            }
        }

        #[cfg(all(not(feature = "u8_pipeline"), not(feature = "f32_pipeline")))]
        {
            // This case never gets hit because there is a compile_error in the root.
            // But have this code disables some warnings and makes the compile error easier to read
            let _ = (
                buffer,
                render_mode,
                width,
                height,
                encoded_paints,
                image_resolver,
            );
        }
    }

    fn composite_at_offset(
        &self,
        buffer: &mut [u8],
        width: u16,
        height: u16,
        dst_x: u16,
        dst_y: u16,
        dst_buffer_width: u16,
        dst_buffer_height: u16,
        render_mode: RenderMode,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    ) {
        #[cfg(all(feature = "u8_pipeline", not(feature = "f32_pipeline")))]
        {
            let _ = render_mode;
            self.composite_at_offset_u8(
                buffer,
                width,
                height,
                dst_x,
                dst_y,
                dst_buffer_width,
                dst_buffer_height,
                encoded_paints,
                image_resolver,
            );
        }

        #[cfg(all(feature = "f32_pipeline", not(feature = "u8_pipeline")))]
        {
            let _ = render_mode;
            self.composite_at_offset_f32(
                buffer,
                width,
                height,
                dst_x,
                dst_y,
                dst_buffer_width,
                dst_buffer_height,
                encoded_paints,
                image_resolver,
            );
        }

        #[cfg(all(feature = "u8_pipeline", feature = "f32_pipeline"))]
        match render_mode {
            RenderMode::OptimizeSpeed => {
                self.composite_at_offset_u8(
                    buffer,
                    width,
                    height,
                    dst_x,
                    dst_y,
                    dst_buffer_width,
                    dst_buffer_height,
                    encoded_paints,
                    image_resolver,
                );
            }
            RenderMode::OptimizeQuality => {
                self.composite_at_offset_f32(
                    buffer,
                    width,
                    height,
                    dst_x,
                    dst_y,
                    dst_buffer_width,
                    dst_buffer_height,
                    encoded_paints,
                    image_resolver,
                );
            }
        }

        #[cfg(all(not(feature = "u8_pipeline"), not(feature = "f32_pipeline")))]
        {
            let _ = (
                buffer,
                width,
                height,
                dst_x,
                dst_y,
                dst_buffer_width,
                dst_buffer_height,
                render_mode,
                encoded_paints,
                image_resolver,
            );
        }
    }

    fn push_clip_path(
        &mut self,
        path: &BezPath,
        fill_rule: Fill,
        transform: Affine,
        aliasing_threshold: Option<u8>,
    ) {
        self.clip_context.push_clip(
            path,
            &mut self.strip_generator,
            fill_rule,
            transform,
            aliasing_threshold,
        );
    }

    fn pop_clip_path(&mut self) {
        self.clip_context.pop_clip();
    }
}

/// Saves a filtered pixmap to disk for debugging purposes.
/// Only available in debug builds with `std` and `png` features enabled.
#[allow(
    dead_code,
    reason = "useful debug utility, can be enabled by uncommenting the call site"
)]
#[cfg(all(debug_assertions, feature = "std", feature = "png"))]
fn save_filtered_layer_debug(pixmap: &Pixmap, layer_id: u32) {
    use std::path::PathBuf;

    let diffs_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../vello_sparse_tests/diffs");
    let _ = std::fs::create_dir_all(&diffs_path);
    let filename = diffs_path.join(alloc::format!("filtered_layer_{}.png", layer_id));

    if let Ok(png_data) = pixmap.clone().into_png() {
        let _ = std::fs::write(&filename, &png_data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "f32_pipeline")]
    use crate::fine::F32Kernel;
    use crate::fine::U8Kernel;
    use crate::kurbo::Rect;
    use crate::peniko::{Compose, Mix};
    use alloc::{format, vec, vec::Vec};
    use vello_common::color::palette::css::BLUE;
    use vello_common::color::{AlphaColor, Srgb};
    use vello_common::fearless_simd::{Fallback, dispatch};
    use vello_common::filter_effects::FilterFunction;
    use vello_common::kurbo::Shape;
    use vello_common::paint::{NoOpImageResolver, PremulColor};

    /// Verifies that `reset()` properly clears all internal buffers and state.
    ///
    /// This is important to ensure that a dispatcher can be reused for multiple
    /// rendering passes without accumulating stale data from previous frames.
    #[test]
    fn buffers_cleared_on_reset() {
        let mut dispatcher = SingleThreadedDispatcher::new(100, 100, Level::new());

        // Render a simple shape to populate internal buffers.
        dispatcher.fill_path(
            &Rect::new(0.0, 0.0, 50.0, 50.0).to_path(0.1),
            Fill::NonZero,
            Affine::IDENTITY,
            Paint::Solid(PremulColor::from_alpha_color(BLUE)),
            BlendMode::default(),
            None,
            None,
            &[],
        );

        // Ensure there is data to clear.
        assert!(!dispatcher.strip_storage.alphas.is_empty());
        assert!(!dispatcher.wide.get(0, 0).cmds.is_empty());

        dispatcher.reset();

        // Verify all buffers are cleared.
        assert!(dispatcher.strip_storage.alphas.is_empty());
        assert!(dispatcher.wide.get(0, 0).cmds.is_empty());
        assert_eq!(dispatcher.layer_id_next, 0);
    }

    /// Craft patch (knockout groups): scenes of `WIDTH` x `HEIGHT` pixels, three wide tiles in a row.
    const WIDTH: u16 = 600;
    const HEIGHT: u16 = 40;

    fn fill(dispatcher: &mut SingleThreadedDispatcher, rect: Rect, color: [u8; 4], mask: Option<Mask>) {
        let [r, g, b, a] = color;
        dispatcher.fill_path(
            &rect.to_path(0.1),
            Fill::NonZero,
            Affine::IDENTITY,
            Paint::Solid(PremulColor::from_alpha_color(AlphaColor::<Srgb>::from_rgba8(
                r, g, b, a,
            ))),
            BlendMode::default(),
            None,
            mask,
            &[],
        );
    }

    fn push(dispatcher: &mut SingleThreadedDispatcher, mix: Mix, opacity: f32, mask: Option<Mask>) {
        dispatcher.push_layer(
            None,
            Fill::NonZero,
            Affine::IDENTITY,
            BlendMode::new(mix, Compose::SrcOver),
            opacity,
            None,
            mask,
            None,
        );
    }

    /// A page with a group whose elements have partial coverage, opacities, masks, blend modes and a
    /// nested group, over a page color. With `knockout` it is a knockout group, over the page or not,
    /// and so is the nested one.
    fn scene(knockout: Option<bool>, alpha_is_shape: bool) -> SingleThreadedDispatcher {
        let mut d = SingleThreadedDispatcher::new(WIDTH, HEIGHT, Level::baseline());
        let fades = (0..usize::from(WIDTH) * usize::from(HEIGHT))
            .map(|i| (i * 7 % 256) as u8)
            .collect();
        let mask = Mask::from_parts(fades, WIDTH, HEIGHT);
        fill(&mut d, Rect::new(0.0, 0.0, 580.0, 40.0), [200, 40, 90, 230], None);
        push(&mut d, Mix::Normal, 1.0, None);
        if let Some(over_backdrop) = knockout {
            d.start_knockout_group(over_backdrop);
        }
        d.set_alpha_is_shape(alpha_is_shape);
        fill(&mut d, Rect::new(3.3, 2.4, 420.6, 33.7), [10, 200, 30, 255], None);
        push(&mut d, Mix::Multiply, 0.6, Some(mask.clone()));
        fill(&mut d, Rect::new(20.5, 5.5, 560.2, 20.3), [120, 90, 240, 128], None);
        fill(&mut d, Rect::new(90.1, 1.2, 300.9, 39.5), [250, 250, 5, 200], Some(mask.clone()));
        d.pop_layer();
        push(&mut d, Mix::Difference, 0.8, None);
        if knockout.is_some() {
            d.start_knockout_group(false);
        }
        push(&mut d, Mix::Screen, 0.5, None);
        fill(&mut d, Rect::new(150.4, 10.6, 590.3, 30.1), [70, 180, 220, 255], None);
        d.pop_layer();
        push(&mut d, Mix::Normal, 1.0, Some(mask));
        fill(&mut d, Rect::new(200.7, 0.0, 340.2, 25.8), [255, 0, 128, 90], None);
        d.pop_layer();
        d.pop_layer();
        d.pop_layer();
        d
    }

    fn pixels<S: Simd, F: FineKernel<S>>(simd: S, d: &SingleThreadedDispatcher) -> Vec<u8> {
        let mut buffer = vec![0; usize::from(WIDTH) * usize::from(HEIGHT) * 4];
        d.rasterize_simple::<S, F>(simd, &mut buffer, WIDTH, HEIGHT, &[], &NoOpImageResolver);
        buffer
    }

    /// The scenes of the tests: no knockout group, a transparent backdrop and the page as backdrop.
    const KNOCKOUT: [Option<bool>; 3] = [None, Some(false), Some(true)];

    /// Craft patch (knockout groups): the scalar code and the SIMD code draw the same pixels.
    #[test]
    fn a_knockout_group_is_the_same_at_every_simd_level() {
        let mut seen = Vec::new();
        for knockout in KNOCKOUT {
            for alpha_is_shape in [false, true] {
                let d = scene(knockout, alpha_is_shape);
                let what = format!("{knockout:?}, alpha is shape: {alpha_is_shape}");
                let scalar = pixels::<_, U8Kernel>(Fallback::new(), &d);
                for level in [Level::baseline(), Level::new()] {
                    let vector = dispatch!(level, simd => pixels::<_, U8Kernel>(simd, &d));
                    assert!(vector == scalar, "{what}, {level:?}");
                }
                #[cfg(feature = "f32_pipeline")]
                {
                    let exact = pixels::<_, F32Kernel>(Fallback::new(), &d);
                    for level in [Level::baseline(), Level::new()] {
                        let vector = dispatch!(level, simd => pixels::<_, F32Kernel>(simd, &d));
                        let off = vector.iter().zip(&exact).map(|(a, b)| a.abs_diff(*b)).max();
                        assert!(off <= Some(1), "{what}, {level:?}, f32: {off:?}");
                    }
                    // The 8-bit pixels round at each of up to a dozen steps.
                    let off = scalar.iter().zip(&exact).map(|(a, b)| a.abs_diff(*b)).max();
                    assert!(off <= Some(8), "{what}: u8 and f32 differ by {off:?}");
                }
                seen.push(scalar);
            }
        }
        // Outside a knockout group the shape changes nothing, inside each it does.
        assert!(seen[0] == seen[1], "no knockout group");
        for (a, b) in [(0, 2), (2, 3), (2, 4), (4, 5)] {
            assert!(seen[a] != seen[b], "scenes {a} and {b} differ");
        }
    }

    /// Craft patch (knockout groups): the pixels at `xs` in row 20, with the filters of the scene drawn.
    /// The scalar and the SIMD code draw the same ones.
    fn row<const N: usize>(d: &SingleThreadedDispatcher, xs: [usize; N]) -> [[u8; 4]; N] {
        fn all<S: Simd>(simd: S, d: &SingleThreadedDispatcher) -> Vec<u8> {
            let mut buffer = vec![0; usize::from(WIDTH) * usize::from(HEIGHT) * 4];
            d.rasterize_with::<S, U8Kernel>(simd, &mut buffer, WIDTH, HEIGHT, &[], &NoOpImageResolver);
            buffer
        }
        let scalar = all(Fallback::new(), d);
        for level in [Level::baseline(), Level::new()] {
            assert!(dispatch!(level, simd => all(simd, d)) == scalar, "{level:?}");
        }
        xs.map(|x| {
            let at = (20 * usize::from(WIDTH) + x) * 4;
            scalar[at..at + 4].try_into().expect("four channels")
        })
    }

    /// Pushes a layer with a clip path, a filter that changes nothing (a blur of radius 0), or both.
    fn push_special(d: &mut SingleThreadedDispatcher, clip: Option<Rect>, filter: bool) {
        d.push_layer(
            clip.map(|rect| rect.to_path(0.1)).as_ref(),
            Fill::NonZero,
            Affine::IDENTITY,
            BlendMode::default(),
            1.0,
            None,
            None,
            filter.then(|| Filter::from_function(FilterFunction::Blur { radius: 0.0 })),
        );
    }

    const RED_PIXEL: [u8; 4] = [255, 0, 0, 255];
    const BLUE_PIXEL: [u8; 4] = [0, 0, 255, 255];

    /// Craft patch (knockout groups): in a layer with a clip and a filter the buffer of the next layer
    /// is pushed at once, before `start_knockout_group` says that it starts from what is under it.
    #[test]
    fn a_knockout_group_in_a_clipped_filter_layer_starts_from_what_is_under_it() {
        for knockout in KNOCKOUT {
            let mut d = SingleThreadedDispatcher::new(WIDTH, HEIGHT, Level::baseline());
            push_special(&mut d, Some(Rect::new(5.0, 5.0, 500.0, 35.0)), true);
            fill(&mut d, Rect::new(0.0, 0.0, 600.0, 40.0), BLUE_PIXEL, None);
            push(&mut d, Mix::Normal, 1.0, None);
            if let Some(over_backdrop) = knockout {
                d.start_knockout_group(over_backdrop);
            }
            push(&mut d, Mix::Normal, 1.0, None);
            fill(&mut d, Rect::new(20.0, 0.0, 40.0, 40.0), RED_PIXEL, None);
            d.pop_layer();
            d.pop_layer();
            d.pop_layer();
            // Outside the clip, blue beside the element, the element, and blue in other wide tiles.
            let expected = [[0; 4], BLUE_PIXEL, RED_PIXEL, BLUE_PIXEL, BLUE_PIXEL, [0; 4]];
            assert_eq!(row(&d, [2, 10, 30, 100, 400, 550]), expected, "{knockout:?}");
        }
    }

    /// Craft patch (knockout groups): the shape of a layer with a filter is what the filter leaves,
    /// whether the layer is the element itself or a part of it, and with a clip path or without.
    #[test]
    fn a_filter_layer_replaces_what_is_under_its_result() {
        for over_backdrop in [false, true] {
            for (nested, clip) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut d = SingleThreadedDispatcher::new(WIDTH, HEIGHT, Level::baseline());
                push(&mut d, Mix::Normal, 1.0, None);
                d.start_knockout_group(over_backdrop);
                push(&mut d, Mix::Normal, 1.0, None);
                fill(&mut d, Rect::new(0.0, 0.0, 600.0, 40.0), RED_PIXEL, None);
                d.pop_layer();
                if nested {
                    push(&mut d, Mix::Normal, 1.0, None);
                }
                push_special(&mut d, clip.then(|| Rect::new(5.0, 5.0, 400.0, 35.0)), true);
                fill(&mut d, Rect::new(20.0, 0.0, 500.0, 40.0), BLUE_PIXEL, None);
                d.pop_layer();
                if nested {
                    d.pop_layer();
                }
                d.pop_layer();
                let clipped = if clip { RED_PIXEL } else { BLUE_PIXEL };
                let what = format!("over the backdrop: {over_backdrop}, nested: {nested}, clip: {clip}");
                let expected = [RED_PIXEL, BLUE_PIXEL, BLUE_PIXEL, clipped, RED_PIXEL];
                assert_eq!(row(&d, [10, 30, 300, 450, 550]), expected, "{what}");
            }
        }
    }

    /// Craft patch (knockout groups): an element that is only clipped keeps its shape too. Half opaque
    /// blue leaves nothing of the red inside the clip, and all of it outside.
    #[test]
    fn an_element_with_a_clip_path_replaces_what_is_inside_it() {
        for (over_backdrop, page) in [(false, [0; 4]), (true, [0, 255, 0, 255])] {
            let mut d = SingleThreadedDispatcher::new(WIDTH, HEIGHT, Level::baseline());
            fill(&mut d, Rect::new(0.0, 0.0, 600.0, 40.0), page, None);
            push(&mut d, Mix::Normal, 1.0, None);
            d.start_knockout_group(over_backdrop);
            push(&mut d, Mix::Normal, 1.0, None);
            fill(&mut d, Rect::new(0.0, 0.0, 600.0, 40.0), RED_PIXEL, None);
            d.pop_layer();
            push_special(&mut d, Some(Rect::new(20.0, 5.0, 400.0, 35.0)), false);
            fill(&mut d, Rect::new(0.0, 0.0, 600.0, 40.0), [0, 0, 255, 128], None);
            d.pop_layer();
            d.pop_layer();
            let faded = if over_backdrop { [0, 127, 128, 255] } else { [0, 0, 128, 128] };
            let expected = [RED_PIXEL, faded, faded, RED_PIXEL];
            assert_eq!(row(&d, [10, 30, 300, 450]), expected, "over the backdrop: {over_backdrop}");
        }
    }

    /// Craft patch (knockout groups): the shape buffers that one wide tile of the scene needs at most,
    /// and whether memory was allocated for them.
    fn shape_buffers(d: &SingleThreadedDispatcher) -> (usize, bool) {
        let mut fine = Fine::<_, U8Kernel>::new(Fallback::new());
        let mut most = 0;
        for x in 0..d.wide.width_tiles() {
            for y in 0..d.wide.height_tiles() {
                let tile = d.wide.get(x, y);
                fine.set_coords(x, y);
                fine.clear(tile.bg);
                for cmd in &tile.cmds {
                    let alphas = &d.strip_storage.alphas;
                    fine.run_cmd(cmd, alphas, &[], &NoOpImageResolver, &d.wide.attrs);
                    most = most.max(fine.shape_buf.len());
                }
                assert_eq!((fine.blend_buf.len(), fine.shape_buf.len()), (1, 0));
            }
        }
        (most, fine.shape_buf.capacity() > 0)
    }

    /// Craft patch (knockout groups): a scene without a knockout group allocates no shape, and has no
    /// command for one. In a knockout group only the element that is drawn and what is in it have one:
    /// here the nested group and one element of it, but not the outer group.
    #[test]
    fn only_a_knockout_group_allocates_shapes() {
        for alpha_is_shape in [false, true] {
            assert_eq!(shape_buffers(&scene(None, alpha_is_shape)), (0, false));
            assert_eq!(shape_buffers(&scene(Some(false), alpha_is_shape)), (2, true));
            assert_eq!(shape_buffers(&scene(Some(true), alpha_is_shape)), (2, true));
        }
        let commands = |d: &SingleThreadedDispatcher| {
            let tiles = (0..d.wide.width_tiles())
                .flat_map(|x| (0..d.wide.height_tiles()).map(move |y| (x, y)));
            let shape = |cmd: &&Cmd| {
                matches!(
                    cmd,
                    Cmd::Shape(_) | Cmd::PushBuf(LayerKind::Shaped(_) | LayerKind::OverBackdrop(_), _)
                )
            };
            tiles.map(|(x, y)| d.wide.get(x, y).cmds.iter().filter(shape).count()).sum::<usize>()
        };
        assert_eq!(commands(&scene(None, true)), 0);
        assert!(commands(&scene(Some(true), true)) > 0);
    }

    /// Craft patch (knockout groups): the compositing step against its formula
    /// (`FineKernel::knock_out`), for elements of all shapes and opacities over several backdrops.
    #[test]
    fn knocking_out_keeps_what_the_shape_leaves() {
        const LEVELS: [u8; 8] = [0, 1, 63, 64, 127, 128, 254, 255];
        // Premultiplied pixels whose color is a part of their alpha.
        let pixel = |alpha: u8, i: usize| {
            let part = |of: usize| (usize::from(alpha) * of / 255) as u8;
            [part(i * 37 % 256), part(i * 91 % 256), part(255), alpha]
        };
        let (mut group, mut element, mut shape, mut backdrop) = (vec![], vec![], vec![], vec![]);
        let mut expected = vec![vec![], vec![]];
        let mut i = 0;
        for f in LEVELS {
            for q in LEVELS.into_iter().filter(|q| *q <= f) {
                for (g, d) in [(0, 0), (255, 0), (90, 40), (200, 255), (255, 255), (17, 180), (40, 90)] {
                    i += 1;
                    let (g, d, source) = (pixel(g, i), pixel(d, i + 50), pixel(q, i + 9));
                    group.extend(g);
                    shape.extend([f; 4]);
                    backdrop.extend(d);
                    for c in 0..4 {
                        // The element over the backdrop, with source-over compositing.
                        let over = f64::from(source[c]) + (1.0 - f64::from(q) / 255.0) * f64::from(d[c]);
                        element.push([source[c], over.round() as u8]);
                        let left = 1.0 - f64::from(f) / 255.0;
                        expected[0].push(f64::from(source[c]) + left * f64::from(g[c]));
                        expected[1].push(over + left * (f64::from(g[c]) - f64::from(d[c])));
                    }
                }
            }
        }
        // The kernels take whole vectors.
        let len = group.len().next_multiple_of(32);
        for buffer in [&mut group, &mut shape, &mut backdrop] {
            buffer.resize(len, 0);
        }
        element.resize(len, [0; 2]);
        for (over_backdrop, expected) in [false, true].into_iter().zip(&expected) {
            let element: Vec<u8> = element.iter().map(|e| e[usize::from(over_backdrop)]).collect();
            let backdrop = over_backdrop.then_some(backdrop.as_slice());
            let mut scalar = group.clone();
            U8Kernel::knock_out(Fallback::new(), &mut scalar, &element, &shape, backdrop);
            assert_eq!(expected.len(), 4 * i);
            for (at, (got, exact)) in scalar.iter().zip(expected).enumerate() {
                let off = (f64::from(*got) - exact).abs();
                assert!(off <= 2.0, "over the backdrop: {over_backdrop}, {at}: {got}, not {exact}");
                assert!(*got <= scalar[at / 4 * 4 + 3], "a color above its alpha at {at}");
            }
            for level in [Level::baseline(), Level::new()] {
                let mut vector = group.clone();
                dispatch!(level, simd => U8Kernel::knock_out(simd, &mut vector, &element, &shape, backdrop));
                assert_eq!(vector, scalar, "over the backdrop: {over_backdrop}, {level:?}");
            }
        }
    }
}
