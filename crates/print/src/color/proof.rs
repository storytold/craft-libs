// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer, commit b55b0de4fddbf99083c55b594308005a2197b624, crates/pdfcer-print/src/icc_proof.rs). Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.

//! Press proofs: the press condition a print can show, and whether it shows the press's paper.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use craft_cms::{Builtin, ColorSpace, Intent, Profile};

use super::read_icc;

/// A press condition a print can simulate: an RGB, gray or CMYK ICC profile that converts both
/// ways (colours go into it, then out of it onto the printer).
#[derive(Clone, Debug, PartialEq)]
pub struct PressProfile {
    pub(super) profile: Arc<Profile>,
    name: String,
}

impl PressProfile {
    /// `bytes` as a press profile. Refused when they are not an ICC profile, when its device space
    /// is not RGB, gray or CMYK, or when it lacks a table for either direction.
    pub fn from_bytes(bytes: &[u8]) -> Result<PressProfile, String> {
        let profile = Profile::parse(bytes).map_err(|e| format!("not a usable ICC profile: {e}"))?;
        PressProfile::from_profile(profile)
    }

    /// The built-in press conditions (the CMYK built-in profiles) with their ids, made once.
    pub fn builtins() -> &'static [(&'static str, PressProfile)] {
        static BUILTINS: OnceLock<Vec<(&'static str, PressProfile)>> = OnceLock::new();
        BUILTINS.get_or_init(|| {
            Builtin::ALL
                .into_iter()
                .filter(|b| b.profile().color_space == ColorSpace::Cmyk)
                .filter_map(|b| Some((b.id(), PressProfile::from_profile(b.profile().clone()).ok()?)))
                .collect()
        })
    }

    /// The built-in press condition `name` names, by id or description, ignoring case.
    pub fn builtin_named(name: &str) -> Option<PressProfile> {
        let name = name.trim();
        PressProfile::builtins().iter().find(|(id, p)| id.eq_ignore_ascii_case(name) || p.name.eq_ignore_ascii_case(name)).map(|(_, p)| p.clone())
    }

    /// The profile in the file at `path`, read as [`PrinterProfile::read`](super::PrinterProfile::read)
    /// reads one, and named by its file when its description is empty.
    pub fn read(path: &Path) -> Result<PressProfile, String> {
        let bytes = read_icc(path, || {})?;
        let mut press = PressProfile::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        if press.name.is_empty() {
            press.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
        Ok(press)
    }

    pub(super) fn from_profile(profile: Profile) -> Result<PressProfile, String> {
        if !matches!(profile.color_space, ColorSpace::Rgb | ColorSpace::Gray | ColorSpace::Cmyk) {
            return Err(format!("a {:?} profile can't be simulated: choose an RGB, gray or CMYK press profile", profile.color_space));
        }
        if !profile.can_be_destination() || profile.device_to_pcs(Intent::RelativeColorimetric).is_err() {
            return Err("a press profile must convert colours both into and out of the press: this one has a table for one way only".into());
        }
        let name = profile.description.trim().to_string();
        Ok(PressProfile { profile: Arc::new(profile), name })
    }

    /// The profile's description (its `desc` tag), possibly empty.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Simulating a press on the printer: the colours go into `press` with the print's rendering
/// intent and black point compensation, then from the press onto the printer. With
/// `simulate_paper` that second step is absolute colorimetric, so the press's paper white and
/// black ink print as they are; without it the press's white and black map onto the printer's.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Proof {
    /// The press condition.
    pub press: PressProfile,
    /// Whether the press's paper white and black ink print as they are.
    pub simulate_paper: bool,
}

impl Proof {
    /// Simulating `press`; `simulate_paper` prints its paper white and black ink as they are.
    pub fn new(press: PressProfile, simulate_paper: bool) -> Self {
        Proof { press, simulate_paper }
    }
}
