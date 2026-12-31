// Copyright 2025 the Vello Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#[cfg(feature = "multithreading")]
pub(crate) mod multi_threaded;
pub(crate) mod single_threaded;

use crate::RenderMode;
use crate::kurbo::{Affine, BezPath, Rect, Stroke};
use crate::peniko::{BlendMode, Fill};
use core::fmt::Debug;
use vello_common::coarse::Wide;
use vello_common::encode::EncodedPaint;
use vello_common::filter_effects::Filter;
use vello_common::mask::Mask;
use vello_common::paint::{ImageResolver, Paint};

pub(crate) trait Dispatcher: Debug + Send + Sync {
    fn wide(&self) -> &Wide;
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
    );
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
    );
    /// Fill a pixel-aligned rectangle with the current paint.
    fn fill_rect_fast(
        &mut self,
        rect: &Rect,
        paint: Paint,
        blend_mode: BlendMode,
        mask: Option<Mask>,
        encoded_paints: &[EncodedPaint],
    );
    fn push_clip_path(
        &mut self,
        path: &BezPath,
        fill_rule: Fill,
        transform: Affine,
        aliasing_threshold: Option<u8>,
    );
    fn pop_clip_path(&mut self);
    fn push_layer(
        &mut self,
        clip_path: Option<&BezPath>,
        fill_rule: Fill,
        clip_transform: Affine,
        blend_mode: BlendMode,
        opacity: f32,
        aliasing_threshold: Option<u8>,
        mask: Option<Mask>,
        filter: Option<Filter>,
    );
    fn pop_layer(&mut self);
    /// Craft patch (knockout groups): see [`Wide::set_alpha_is_shape`] (only the single-threaded
    /// dispatcher knows shapes).
    fn set_alpha_is_shape(&mut self, _alpha_is_shape: bool) {}
    /// Craft patch (knockout groups): see [`Wide::start_knockout_group`] (with worker threads the layer
    /// stays a regular one).
    fn start_knockout_group(&mut self, _over_backdrop: bool) {}
    fn reset(&mut self);
    fn flush(&mut self, encoded_paints: &[EncodedPaint]);
    /// PdfCraft patch (1): whether a path was left out of this scene because its coverage was
    /// full (only the single-threaded dispatcher keeps count).
    fn coverage_full(&self) -> bool {
        false
    }
    /// Craft patch (image masks and the soft mask): whether this scene has room to draw `path`, or its
    /// `stroke`, twice inside the current clip. If it hasn't and the path covers something there,
    /// every later path is left out (only the single-threaded dispatcher keeps count).
    fn room_to_draw_twice(
        &mut self,
        _path: &BezPath,
        _stroke: Option<&Stroke>,
        _fill_rule: Fill,
        _transform: Affine,
        _aliasing_threshold: Option<u8>,
    ) -> bool {
        true
    }
    /// PdfCraft patch (1): keep the scene to `max` coverage values (never more than a strip's
    /// index reaches); the single-threaded dispatcher leaves later paths out past it.
    fn set_max_coverage(&mut self, _max: usize) {}
    fn rasterize(
        &self,
        buffer: &mut [u8],
        render_mode: RenderMode,
        width: u16,
        height: u16,
        encoded_paints: &[EncodedPaint],
        image_resolver: &dyn ImageResolver,
    );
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
    );
}
