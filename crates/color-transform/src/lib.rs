//! Color transforms for the Craft apps.
//!
//! - Camera log curves and their normalised signal domains ([`log`]).
//! - [`Mat3`], CIE [`Xy`] chromaticities and RGB spaces defined by primaries and a white point
//!   ([`RgbSpace`]), with Bradford chromatic adaptation ([`bradford`]).
//! - White balance by correlated color temperature and tint ([`cct`]).
//! - OkLab and OkLCh ([`oklab`]).
//! - Monotone tone curves and 1D lookup tables ([`curve`]).
//! - Gamut compression and luminance-preserving desaturation ([`gamut`]).
//! - PQ tone mapping with the reference EETF of Report ITU-R BT.2408 Annex 5 ([`tonemap`]).
//! - HLG to SDR with the BT.2100 HLG OOTF at an SDR display's system gamma, and its reference
//!   values; the OOTF of any display and its inverse ([`hlg`]).
//!
//! Frame color tags, Y'CbCr matrices and the transfer functions (sRGB, PQ, HLG) are in
//! `craft-color`; this crate builds on them. Per-pixel transforms do not allocate, and the
//! crate builds for `wasm32-unknown-unknown`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod camera;
pub mod cct;
pub mod curve;
pub mod gamut;
pub mod hlg;
pub mod log;
pub mod oklab;
mod space;
pub mod tonemap;

pub use space::{
    ADOBE_RGB, BRADFORD, D50, D65, DISPLAY_P3, Mat3, PROPHOTO, REC601_525, REC601_625, REC2020, RgbSpace, SRGB, Xy, bradford, bradford_xyz,
};
