use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, MutexGuard},
};

use jxl_frame::data::{HfGlobal, LfGlobal, LfGroup};
use jxl_modular::{ChannelShift, Sample};

use crate::{
    Error, ImageWithRegion, IndexedFrame, Reference, Region, Result, image::RenderedImage,
};

pub type RenderOp<S> =
    Arc<dyn Fn(FrameRender<S>, Region) -> FrameRender<S> + Send + Sync + 'static>;

#[derive(Debug)]
pub struct RenderCache<S: Sample> {
    pub(crate) lf_global: Option<LfGlobal<S>>,
    pub(crate) hf_global: Option<HfGlobal>,
    pub(crate) lf_groups: HashMap<u32, LfGroup<S>>,
}

impl<S: Sample> RenderCache<S> {
    pub fn new(frame: &crate::IndexedFrame) -> Self {
        let frame_header = frame.header();
        let jpeg_upsampling = frame_header.jpeg_upsampling;
        let shifts_cbycr: [_; 3] =
            std::array::from_fn(|idx| ChannelShift::from_jpeg_upsampling(jpeg_upsampling, idx));

        let lf_width = frame_header.color_sample_width().div_ceil(8);
        let lf_height = frame_header.color_sample_height().div_ceil(8);
        let mut whd = [(lf_width, lf_height); 3];
        for ((w, h), shift) in whd.iter_mut().zip(shifts_cbycr) {
            let (shift_w, shift_h) = shift.shift_size((lf_width, lf_height));
            *w = shift_w;
            *h = shift_h;
        }
        Self {
            lf_global: None,
            hf_global: None,
            lf_groups: HashMap::new(),
        }
    }
}

#[derive(Default)]
pub enum FrameRender<S: Sample> {
    #[default]
    None,
    Rendering,
    InProgress(Box<RenderCache<S>>),
    Done(ImageWithRegion),
    Blended(Arc<ImageWithRegion>),
    Err(crate::Error),
    ErrTaken,
}

impl<S: Sample> FrameRender<S> {
    // Craft patch (memory errors of a frame with several readers).
    /// The state to keep once `error` is returned to a reader: later readers get a memory error
    /// again, and `FailedReference` after any other error.
    pub(crate) fn after_error(error: &Error) -> Self {
        error.memory_error().map_or(Self::ErrTaken, Self::Err)
    }
}

impl<S: Sample> std::fmt::Debug for FrameRender<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => write!(f, "None"),
            Self::Rendering => write!(f, "Rendering"),
            Self::InProgress(_) => write!(f, "InProgress(_)"),
            Self::Done(_) => write!(f, "Done(_)"),
            Self::Blended(_) => write!(f, "Blended(_)"),
            Self::Err(e) => f.debug_tuple("Err").field(e).finish(),
            Self::ErrTaken => write!(f, "ErrTaken"),
        }
    }
}

pub struct FrameRenderHandle<S: Sample> {
    pub(crate) frame: Arc<IndexedFrame>,
    pub(crate) image_region: Region,
    pub(crate) render: Mutex<FrameRender<S>>,
    pub(crate) condvar: Condvar,
    pub(crate) render_op: RenderOp<S>,
    pub(crate) refs: [Option<Reference<S>>; 4],
}

impl<S: Sample> std::fmt::Debug for FrameRenderHandle<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameRenderHandle")
            .field("render", &self.render)
            .field("condvar", &self.condvar)
            .finish_non_exhaustive()
    }
}

impl<S: Sample> FrameRenderHandle<S> {
    #[inline]
    pub fn new(
        frame: Arc<IndexedFrame>,
        image_region: Region,
        render_op: RenderOp<S>,
        refs: [Option<Reference<S>>; 4],
    ) -> Self {
        Self {
            frame,
            image_region,
            render: Mutex::new(FrameRender::None),
            condvar: Condvar::new(),
            render_op,
            refs,
        }
    }

    #[inline]
    pub fn from_cache(
        frame: Arc<IndexedFrame>,
        image_region: Region,
        cache: RenderCache<S>,
        render_op: RenderOp<S>,
        refs: [Option<Reference<S>>; 4],
    ) -> Self {
        let render = FrameRender::InProgress(Box::new(cache));
        Self {
            frame,
            image_region,
            render: Mutex::new(render),
            condvar: Condvar::new(),
            render_op,
            refs,
        }
    }

    pub fn run_with_image(self: Arc<Self>) -> Result<RenderedImage<S>> {
        let render = if let Some(state) = self.start_render()? {
            let _guard = tracing::trace_span!("Run with image", index = self.frame.idx).entered();

            let render_result = (self.render_op)(state, self.image_region);
            match render_result {
                FrameRender::InProgress(_) => {
                    drop(self.done_render(render_result));
                    return Err(Error::IncompleteFrame);
                }
                FrameRender::Err(e) => {
                    drop(self.done_render(FrameRender::after_error(&e)));
                    return Err(e);
                }
                _ => {}
            }
            self.done_render(render_result)
        } else {
            self.wait_until_render()?
        };
        drop(render);

        Ok(RenderedImage::new(self))
    }

    pub fn run(&self, image_region: Region) {
        if let Some(state) = self.start_render_silent() {
            let _guard = tracing::trace_span!("Run", index = self.frame.idx).entered();

            let render_result = (self.render_op)(state, image_region);
            drop(self.done_render(render_result));
        }
    }

    pub fn reset(&self) -> FrameRender<S> {
        let mut render_ref = self.render.lock().unwrap();
        std::mem::replace(&mut *render_ref, FrameRender::None)
    }

    fn start_render(&self) -> Result<Option<FrameRender<S>>> {
        let mut render_ref = self.render.lock().unwrap();
        let render = std::mem::replace(&mut *render_ref, FrameRender::Rendering);
        match render {
            FrameRender::None | FrameRender::InProgress(_) => Ok(Some(render)),
            FrameRender::Err(e) => {
                *render_ref = FrameRender::after_error(&e);
                Err(e)
            }
            FrameRender::ErrTaken => {
                *render_ref = FrameRender::ErrTaken;
                Err(Error::FailedReference)
            }
            render => {
                *render_ref = render;
                Ok(None)
            }
        }
    }

    fn start_render_silent(&self) -> Option<FrameRender<S>> {
        let mut render_ref = self.render.lock().unwrap();
        let render = std::mem::replace(&mut *render_ref, FrameRender::Rendering);
        match render {
            FrameRender::None | FrameRender::InProgress(_) => Some(render),
            render => {
                *render_ref = render;
                None
            }
        }
    }

    pub(crate) fn wait_until_render(&self) -> Result<MutexGuard<'_, FrameRender<S>>> {
        let mut render_ref = self.render.lock().unwrap();
        loop {
            let render = std::mem::replace(&mut *render_ref, FrameRender::None);
            match render {
                FrameRender::Rendering => {
                    tracing::trace!(index = self.frame.idx, "Waiting...");
                    *render_ref = render;
                    render_ref = self.condvar.wait(render_ref).unwrap();
                }
                FrameRender::Done(_) | FrameRender::Blended(_) => {
                    *render_ref = render;
                    return Ok(render_ref);
                }
                FrameRender::None | FrameRender::InProgress(_) => {
                    return Err(Error::IncompleteFrame);
                }
                // Craft patch (memory errors of a frame with several readers): the failure stays for
                // the other waiting readers, which found `None` and reported an incomplete frame.
                FrameRender::Err(e) => {
                    *render_ref = FrameRender::after_error(&e);
                    return Err(e);
                }
                FrameRender::ErrTaken => {
                    *render_ref = FrameRender::ErrTaken;
                    return Err(Error::FailedReference);
                }
            }
        }
    }

    pub(crate) fn done_render(&self, render: FrameRender<S>) -> MutexGuard<'_, FrameRender<S>> {
        assert!(!matches!(render, FrameRender::Rendering));
        let mut guard = self.render.lock().unwrap();
        *guard = render;
        self.condvar.notify_all();
        guard
    }
}

// Craft patch (memory errors of a frame with several readers).
#[cfg(test)]
mod tests {
    use jxl_bitstream::Bitstream;
    use jxl_frame::{Frame, FrameContext};
    use jxl_grid::{AlignedGrid, AllocHandle, AllocTracker};
    use jxl_image::ImageHeader;
    use jxl_oxide_common::Bundle;
    use jxl_threadpool::JxlThreadPool;

    use super::*;
    use crate::ImageBuffer;

    const DEFAULT_FRAME: &[(u32, usize)] = &[(1, 1)];

    /// Packs `(value, bit count)` fields, least significant bit first.
    fn pack(fields: &[(u32, usize)]) -> Vec<u8> {
        let mut bytes = vec![0; 32];
        let mut position = 0;
        for &(value, count) in fields {
            for bit in 0..count {
                bytes[position / 8] |= ((value >> bit & 1) as u8) << (position % 8);
                position += 1;
            }
        }
        bytes
    }

    /// An 8×8 frame with the header `fields`, which allocates from `tracker`.
    fn frame(fields: &[(u32, usize)], tracker: &AllocTracker) -> Arc<IndexedFrame> {
        let bytes = pack(&[(0x0aff, 16), (1, 1), (0, 5), (1, 3), (1, 1), (1, 1)]);
        let header = ImageHeader::parse(&mut Bitstream::new(&bytes), ()).unwrap();
        let context = FrameContext {
            image_header: Arc::new(header),
            tracker: Some(tracker),
            pool: JxlThreadPool::none(),
        };
        let frame = Frame::parse(&mut Bitstream::new(&pack(fields)), context).unwrap();
        Arc::new(IndexedFrame::new(frame, 0))
    }

    fn handle(
        frame: Arc<IndexedFrame>,
        state: FrameRender<i32>,
        render_op: RenderOp<i32>,
    ) -> Arc<FrameRenderHandle<i32>> {
        Arc::new(FrameRenderHandle {
            frame,
            image_region: Region::with_size(8, 8),
            render: Mutex::new(state),
            condvar: Condvar::new(),
            render_op,
            refs: [const { None }; 4],
        })
    }

    fn memory_error() -> Error {
        let refused = AllocTracker::with_limit(0).alloc::<u8>(7).unwrap_err();
        Error::Frame(jxl_frame::Error::Modular(jxl_modular::Error::Buffer(
            refused,
        )))
    }

    /// The size of the allocation that failed, for an error with a memory error in it.
    fn refused_bytes(error: Option<Error>) -> Option<usize> {
        match error?.memory_error()? {
            Error::Buffer(memory) => Some(memory.bytes()),
            _ => None,
        }
    }

    #[test]
    fn every_reader_of_a_frame_past_the_memory_limit_gets_the_memory_error() {
        let frame = frame(DEFAULT_FRAME, &AllocTracker::with_limit(0));
        let rendered = || {
            handle(
                frame.clone(),
                FrameRender::None,
                Arc::new(|_, _| FrameRender::Err(memory_error())),
            )
        };

        // The first reader renders the frame.
        let render = rendered();
        for _ in 0..3 {
            let error = render.clone().run_with_image().err();
            assert_eq!(refused_bytes(error), Some(7));
        }
        // A background run rendered it before the first reader.
        let render = rendered();
        render.run(render.image_region);
        for _ in 0..3 {
            let error = render.clone().run_with_image().err();
            assert_eq!(refused_bytes(error), Some(7));
        }
        // The readers waited for a background run.
        let render = rendered();
        render.run(render.image_region);
        for _ in 0..3 {
            assert_eq!(refused_bytes(render.wait_until_render().err()), Some(7));
        }
    }

    #[test]
    fn later_readers_of_a_damaged_frame_get_a_failed_reference() {
        let frame = frame(DEFAULT_FRAME, &AllocTracker::with_limit(0));
        let damaged = || {
            handle(
                frame.clone(),
                FrameRender::Err(Error::NotSupported("damaged")),
                Arc::new(|state, _| state),
            )
        };

        let render = damaged();
        let first = render.clone().run_with_image();
        assert!(matches!(first, Err(Error::NotSupported(_))));
        for _ in 0..2 {
            let later = render.clone().run_with_image();
            assert!(matches!(later, Err(Error::FailedReference)));
        }
        let render = damaged();
        let first = render.wait_until_render().err();
        assert!(matches!(first, Some(Error::NotSupported(_))));
        for _ in 0..2 {
            let later = render.wait_until_render().err();
            assert!(matches!(later, Some(Error::FailedReference)));
        }
    }

    /// Takes everything `tracker` has left.
    fn drain(tracker: &AllocTracker) -> Vec<AllocHandle> {
        std::iter::from_fn(|| tracker.alloc::<u8>(1).ok()).collect()
    }

    #[test]
    fn a_frame_that_can_not_be_blended_keeps_the_memory_error() {
        // An explicit header of a regular VarDCT frame: flags, upsampling, quantization, pass count, crop.
        let start = [(0, 4), (0, 2), (0, 2), (3, 3), (2, 3), (0, 2), (0, 1)];
        // No name, the default restoration, no extensions, no permutation.
        let end = [(0, 2), (1, 1), (0, 2), (0, 1)];
        // One replaces the canvas and is saved before the color transform, so its integer samples are
        // converted. The other is the last frame and is added to the canvas, which needs a buffer.
        let replaces = [&start[..], &[(0, 2), (0, 1), (1, 2), (1, 1)], &end].concat();
        let adds = [&start[..], &[(1, 2), (0, 2), (1, 1)], &end].concat();
        let pool = JxlThreadPool::none();
        for (fields, integers) in [(replaces, true), (adds, false)] {
            let tracker = AllocTracker::with_limit(1 << 14);
            let mut image = ImageWithRegion::new(3, Some(&tracker));
            for _ in 0..3 {
                let buffer = if integers {
                    ImageBuffer::I32(AlignedGrid::with_alloc_tracker(8, 8, Some(&tracker)).unwrap())
                } else {
                    ImageBuffer::F32(AlignedGrid::with_alloc_tracker(8, 8, Some(&tracker)).unwrap())
                };
                image.append_channel(buffer, Region::with_size(8, 8));
            }
            image.set_ct_done(true);
            let render = handle(
                frame(&fields, &tracker),
                FrameRender::Done(image),
                Arc::new(|state, _| state),
            );
            let _held = drain(&tracker);

            let blended = render.clone().run_with_image().unwrap().blend(None, &pool);
            assert!(matches!(blended, Err(Error::Buffer(_))), "{integers}");
            // A state that stayed `Rendering` would keep the next reader waiting.
            let kept = matches!(&*render.render.lock().unwrap(), FrameRender::Err(_));
            assert!(kept, "{integers}");
            let later = render.run_with_image();
            assert!(matches!(later, Err(Error::Buffer(_))), "{integers}");
        }
    }
}
