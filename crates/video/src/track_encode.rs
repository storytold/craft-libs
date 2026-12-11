use crate::VideoError;
use crate::frame::{ColorFamily, FrameError, Samples, Subsampling, VideoFrame};
use craft_media::CodecParams;

/// Borrowed 8-bit 4:2:0 planes prepared for an encoder.
#[cfg(feature = "h263-encode")]
pub struct Planar8<'a> {
    y: &'a [u8],
    u: &'a [u8],
    v: &'a [u8],
    y_stride: usize,
    uv_stride: usize,
}

#[cfg(feature = "h263-encode")]
impl<'a> Planar8<'a> {
    /// View an H.263-compatible `VideoFrame` as encoder input without copying it.
    pub fn h263(frame: &'a VideoFrame) -> Result<Self, FrameError> {
        if frame.family() != ColorFamily::YCbCr || frame.subsampling() != Subsampling::S420 {
            return Err(FrameError::Shape("H.263 requires 4:2:0 YCbCr samples"));
        }
        let samples = |index: usize, message: &'static str| -> Result<&[u8], FrameError> {
            match frame.plane(index).ok_or(FrameError::Shape("missing plane"))?.samples() {
                Samples::U8(samples) if frame.plane(index).is_some_and(|p| p.bit_depth() == 8) => Ok(samples),
                _ => Err(FrameError::Plane(message)),
            }
        };
        let y = samples(0, "H.263 requires 8-bit luma")?;
        let u = samples(1, "H.263 requires 8-bit chroma")?;
        let v = samples(2, "H.263 requires 8-bit chroma")?;
        let y_plane = frame.plane(0).ok_or(FrameError::Shape("missing luma"))?;
        let u_plane = frame.plane(1).ok_or(FrameError::Shape("missing chroma"))?;
        let v_plane = frame.plane(2).ok_or(FrameError::Shape("missing chroma"))?;
        if u_plane.stride() != v_plane.stride() {
            return Err(FrameError::Plane("H.263 requires equal chroma strides"));
        }
        Ok(Self { y, u, v, y_stride: y_plane.stride(), uv_stride: u_plane.stride() })
    }

    fn as_h263(&self) -> crate::h263::YuvFrame<'_> {
        crate::h263::YuvFrame { y: self.y, u: self.u, v: self.v, y_stride: self.y_stride, uv_stride: self.uv_stride }
    }
}

/// A codec-agnostic encoder for video tracks.
#[cfg(feature = "h263-encode")]
pub struct TrackEncoder {
    inner: crate::h263::Encoder,
}

#[cfg(feature = "h263-encode")]
impl TrackEncoder {
    /// Construct the H.263 track encoder for `config`.
    pub fn new(config: crate::h263::EncoderConfig) -> Result<Self, VideoError> {
        Ok(Self { inner: crate::h263::Encoder::new(config)? })
    }

    /// Encode a 4:2:0 8-bit frame.
    pub fn encode(&mut self, frame: &VideoFrame) -> Result<crate::h263::Packet, VideoError> {
        let planar = Planar8::h263(frame)?;
        Ok(self.inner.encode(&planar.as_h263())?)
    }

    /// The next muxer's track description.
    pub fn codec_params(&self) -> CodecParams {
        self.inner.codec_params()
    }

    /// Request that the next packet is an I-picture.
    pub fn request_keyframe(&mut self) {
        self.inner.request_keyframe();
    }
}
