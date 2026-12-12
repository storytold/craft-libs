//! Integration tests, built into the library's own test executable.

#[cfg(any(feature = "isobmff", feature = "matroska", feature = "mpegts", feature = "mxf", feature = "ogg"))]
mod common;
#[cfg(feature = "isobmff")]
mod decoded_entry;
#[cfg(feature = "isobmff")]
mod fragment_cut;
#[cfg(feature = "isobmff")]
mod fuzz;
#[cfg(feature = "matroska")]
mod fuzz_matroska;
#[cfg(feature = "mpegts")]
mod mpegts_mux;
#[cfg(feature = "mpegts")]
mod mpegts_mux_fuzz;
#[cfg(feature = "mpegts")]
mod mpegts_mux_readback;
#[cfg(feature = "mpegts")]
mod mpegts_ps_mux;
#[cfg(feature = "avi")]
mod oracle_avi;
#[cfg(feature = "avi")]
mod oracle_avi_mux;
#[cfg(feature = "bink")]
mod oracle_bink;
#[cfg(feature = "isobmff")]
mod oracle_demux;
#[cfg(feature = "matroska")]
mod oracle_matroska;
#[cfg(feature = "mpegts")]
mod oracle_mpegts;
#[cfg(feature = "mpegts")]
mod oracle_mpegts_ps_mux;
#[cfg(feature = "isobmff")]
mod oracle_mux;
#[cfg(feature = "mxf")]
mod oracle_mxf;
#[cfg(feature = "ogg")]
mod oracle_ogg;
#[cfg(feature = "vmd")]
mod oracle_vmd;
#[cfg(feature = "isobmff")]
mod roundtrip;
