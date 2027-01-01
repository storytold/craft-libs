use jxl_bitstream::{Bitstream, unpack_signed};
use jxl_grid::AllocTracker;
use jxl_image::ImageHeader;
use jxl_oxide_common::Bundle;

use super::{AllocHandles, reserve_tracked};
use crate::{FrameHeader, Result};

// Craft patch (tracked splines and patches).
/// Holds decoded patch references and retains the charges for parser-owned buffers when tracked.
#[derive(Debug)]
pub struct Patches {
    /// The decoded patch references.
    pub patches: Vec<PatchRef>,
    // Craft patch (tracked splines and patches)
    _alloc_handles: AllocHandles,
}

#[derive(Debug)]
pub struct PatchRef {
    pub ref_idx: u32,
    pub x0: u32,
    pub y0: u32,
    pub width: u32,
    pub height: u32,
    pub patch_targets: Vec<PatchTarget>,
}

#[derive(Debug)]
pub struct PatchTarget {
    pub x: i32,
    pub y: i32,
    pub blending: Vec<BlendingModeInformation>,
}

#[derive(Debug)]
pub struct BlendingModeInformation {
    pub mode: PatchBlendMode,
    pub alpha_channel: u32,
    pub clamp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PatchBlendMode {
    None = 0,
    Replace,
    Add,
    Mul,
    BlendAbove,
    BlendBelow,
    MulAddAbove,
    MulAddBelow,
}

impl TryFrom<u32> for PatchBlendMode {
    type Error = jxl_bitstream::Error;

    fn try_from(value: u32) -> std::result::Result<Self, Self::Error> {
        use PatchBlendMode::*;

        Ok(match value {
            0 => PatchBlendMode::None,
            1 => Replace,
            2 => Add,
            3 => Mul,
            4 => BlendAbove,
            5 => BlendBelow,
            6 => MulAddAbove,
            7 => MulAddBelow,
            _ => {
                return Err(jxl_bitstream::Error::InvalidEnum {
                    name: "PatchBlendMode",
                    value,
                });
            }
        })
    }
}

impl PatchBlendMode {
    #[inline]
    pub fn use_alpha(self) -> bool {
        matches!(
            self,
            Self::BlendAbove | Self::BlendBelow | Self::MulAddAbove | Self::MulAddBelow
        )
    }
}

// Craft patch (tracked splines and patches)
fn too_many_patches(max_num_patches: u32) -> crate::Error {
    tracing::error!(max_num_patches, "Too many patches");
    jxl_bitstream::Error::ProfileConformance("too many patches").into()
}

// Craft patch (tracked splines and patches). Keep the published parser available without tracking.
impl Bundle<(&ImageHeader, &FrameHeader)> for Patches {
    type Error = crate::Error;

    fn parse(
        bitstream: &mut Bitstream,
        (image_header, frame_header): (&ImageHeader, &FrameHeader),
    ) -> Result<Self> {
        Self::parse(bitstream, (image_header, frame_header, None))
    }
}

impl Bundle<(&ImageHeader, &FrameHeader, Option<&AllocTracker>)> for Patches {
    type Error = crate::Error;

    fn parse(
        bitstream: &mut Bitstream,
        (image_header, frame_header, tracker): (&ImageHeader, &FrameHeader, Option<&AllocTracker>),
    ) -> Result<Self> {
        let num_extra = image_header.metadata.ec_info.len();
        let alpha_channel_indices = image_header
            .metadata
            .ec_info
            .iter()
            .enumerate()
            .filter_map(|(idx, info)| info.is_alpha().then_some(idx as u32))
            .collect::<Vec<_>>();

        let mut decoder = jxl_coding::Decoder::parse(bitstream, 10)?;
        decoder.begin(bitstream)?;

        let frame_width = frame_header.width;
        let frame_height = frame_header.height;
        let max_num_patch_refs =
            (1 << 24).min(frame_width as u64 * frame_height as u64 / 16) as u32;
        let max_num_patches = max_num_patch_refs * 4; // from libjxl limits

        let num_patch_refs = decoder.read_varint(bitstream, 0)?;
        tracing::trace!(num_patch_refs, "Patch ref");
        if num_patch_refs > max_num_patch_refs {
            tracing::error!(num_patch_refs, max_num_patch_refs, "Too many patches");
            return Err(jxl_bitstream::Error::ProfileConformance("too many patches").into());
        }

        // Craft patch (tracked splines and patches). Lists grow as entries are decoded.
        let num_patch_refs = num_patch_refs as usize;
        let num_blending = num_extra + 1;
        let mut alloc_handles = AllocHandles::default();
        let mut patches_handle = None;
        let mut patches = Vec::new();

        let mut total_patches = 0u32;
        for _ in 0..num_patch_refs {
            let ref_idx = decoder.read_varint(bitstream, 1)?;
            if ref_idx >= 4 {
                tracing::error!(ref_idx, "PatchRef index out of bounds");
                return Err(
                    jxl_bitstream::Error::ValidationFailed("PatchRef index out of bounds").into(),
                );
            }
            let x0 = decoder.read_varint(bitstream, 3)?;
            let y0 = decoder.read_varint(bitstream, 3)?;
            // Craft patch (patch dimensions). Both dimensions are encoded minus one.
            let mut read_dimension = || -> Result<u32> {
                Ok(decoder.read_varint(bitstream, 2)?.checked_add(1).ok_or(
                    jxl_bitstream::Error::ValidationFailed("patch dimension overflow"),
                )?)
            };
            let width = read_dimension()?;
            let height = read_dimension()?;
            let count = decoder.read_varint(bitstream, 7)?;
            tracing::trace!(ref_idx, x0, y0, width, height, count, "Patch target");

            // `count` is one less than the number of patches.
            total_patches = total_patches
                .checked_add(count)
                .and_then(|total| total.checked_add(1))
                .filter(|&total| total <= max_num_patches)
                .ok_or_else(|| too_many_patches(max_num_patches))?;
            let count = count as usize + 1;

            let mut targets_handle = None;
            let mut patch_targets = Vec::new();
            let mut prev_xy = None;
            for _ in 0..count {
                let (x, y) = if let Some((px, py)) = prev_xy {
                    let dx = decoder.read_varint(bitstream, 6)?;
                    let dy = decoder.read_varint(bitstream, 6)?;
                    let dx = unpack_signed(dx);
                    let dy = unpack_signed(dy);
                    let x = dx.checked_add(px);
                    let y = dy.checked_add(py);
                    let (Some(x), Some(y)) = (x, y) else {
                        tracing::error!(px, py, dx, dy, "Patch coord overflow");
                        return Err(
                            jxl_bitstream::Error::ValidationFailed("patch coord overflow").into(),
                        );
                    };
                    (x, y)
                } else {
                    (
                        decoder.read_varint(bitstream, 4)? as i32,
                        decoder.read_varint(bitstream, 4)? as i32,
                    )
                };
                prev_xy = Some((x, y));

                let mut blending_handle = None;
                let mut blending = Vec::new();
                for _ in 0..num_blending {
                    let raw_mode = decoder.read_varint(bitstream, 5)?;
                    let mode = PatchBlendMode::try_from(raw_mode)?;
                    let alpha_channel = if raw_mode >= 4 && alpha_channel_indices.len() >= 2 {
                        decoder.read_varint(bitstream, 8)?
                    } else {
                        alpha_channel_indices.first().copied().unwrap_or_default()
                    };
                    let clamp = if raw_mode >= 3 {
                        decoder.read_varint(bitstream, 9)? != 0
                    } else {
                        false
                    };

                    reserve_tracked(&mut blending, num_blending, tracker, &mut blending_handle)?;
                    blending.push(BlendingModeInformation {
                        mode,
                        alpha_channel,
                        clamp,
                    });
                }

                alloc_handles.keep(&mut blending_handle, tracker)?;
                reserve_tracked(&mut patch_targets, count, tracker, &mut targets_handle)?;
                patch_targets.push(PatchTarget { x, y, blending });
            }

            alloc_handles.keep(&mut targets_handle, tracker)?;
            reserve_tracked(&mut patches, num_patch_refs, tracker, &mut patches_handle)?;
            patches.push(PatchRef {
                ref_idx,
                x0,
                y0,
                width,
                height,
                patch_targets,
            });
        }

        decoder.finalize()?;
        alloc_handles.keep(&mut patches_handle, tracker)?;
        Ok(Self {
            patches,
            _alloc_handles: alloc_handles,
        })
    }
}
