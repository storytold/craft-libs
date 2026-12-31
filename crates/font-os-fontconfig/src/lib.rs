//! The files of the fonts fontconfig has on Linux and FreeBSD ([`font_files`]), for
//! craft-font-catalog, and whether it has any ([`has_fonts`]), for craft-ui-contract too.
//! Fontconfig's own lookup by family sorts every installed font for each family; this reads its
//! font set once.
//!
//! This crate may use `unsafe` (AGENTS.md): fontconfig's functions are C functions. Each call is in
//! a small function of its own with `allow(unsafe_code)`.

use std::path::PathBuf;

/// The files of the TrueType and OpenType fonts in fontconfig's system font set, one entry per
/// face, in fontconfig's order. Each call loads the configuration and the fonts anew. Fonts the
/// configuration rejects are not in the set. Returns `None` on other systems, when fontconfig
/// is missing, when its configuration fails to load, or when it has no system font set.
pub fn font_files() -> Option<Vec<PathBuf>> {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    return imp::Config::load().and_then(|config| config.font_files());
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    None
}

/// Whether fontconfig's system font set has any font, of any format. fontique 0.11 panics when it
/// has none. Each call loads the configuration and the fonts anew. Returns `None` when
/// [`font_files`] does.
pub fn has_fonts() -> Option<bool> {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    return imp::Config::load().and_then(|config| config.has_fonts());
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    None
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod imp {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr::{self, NonNull};

    use fontconfig_sys::constants::{FC_FILE, FC_FONTFORMAT};
    use fontconfig_sys::statics::LIB_RESULT;
    use fontconfig_sys::{Fc, FcConfig, FcPattern, FcResultMatch, FcSetSystem};

    /// A fontconfig configuration of this process's own, with its fonts.
    pub struct Config {
        fc: &'static Fc,
        raw: NonNull<FcConfig>,
    }

    impl Config {
        /// Loads the configuration and its fonts.
        #[allow(unsafe_code)]
        pub fn load() -> Option<Self> {
            let fc = LIB_RESULT.as_ref().ok()?;
            // SAFETY: the function takes nothing and returns a new configuration, or null. The
            // caller owns it; `Drop` releases it.
            let raw = unsafe { (fc.FcInitLoadConfigAndFonts)() };
            Some(Self { fc, raw: NonNull::new(raw)? })
        }

        /// The files of the outline fonts in the system font set, one entry per face, or `None`
        /// if the set is missing.
        pub fn font_files(&self) -> Option<Vec<PathBuf>> {
            let outlines = |font: &&Font<'_>| font.string(FC_FONTFORMAT).is_none_or(|f| matches!(f.to_bytes(), b"TrueType" | b"CFF"));
            let fonts = self.fonts()?;
            Some(fonts.iter().filter(outlines).filter_map(|font| Some(PathBuf::from(OsStr::from_bytes(font.string(FC_FILE)?.to_bytes())))).collect())
        }

        /// Whether the system font set has any font, or `None` if the set is missing.
        pub fn has_fonts(&self) -> Option<bool> {
            Some(!self.fonts()?.is_empty())
        }

        /// The fonts of the system font set, or `None` if the set is missing.
        #[allow(unsafe_code)]
        fn fonts(&self) -> Option<Vec<Font<'_>>> {
            // SAFETY: `raw` is a live configuration. The set it returns, or null, belongs to the
            // configuration, which nothing changes while `self` lives.
            let set = unsafe { (self.fc.FcConfigGetFonts)(self.raw.as_ptr(), FcSetSystem).as_ref() }?;
            let count = usize::try_from(set.nfont).unwrap_or(0);
            if count == 0 {
                return Some(Vec::new());
            }
            if set.fonts.is_null() {
                return None;
            }
            // SAFETY: `fonts` is not null and holds `nfont` patterns.
            let patterns = unsafe { std::slice::from_raw_parts(set.fonts, count) };
            Some(patterns.iter().filter_map(|&pattern| Some(Font { config: self, pattern: NonNull::new(pattern)? })).collect())
        }
    }

    impl Drop for Config {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            // SAFETY: `raw` is the configuration `load` got, released once. No `Font` outlives it.
            unsafe { (self.fc.FcConfigDestroy)(self.raw.as_ptr()) };
        }
    }

    /// A font of a configuration's set.
    struct Font<'a> {
        config: &'a Config,
        pattern: NonNull<FcPattern>,
    }

    impl<'a> Font<'a> {
        /// The font's first value of the string property `object`.
        #[allow(unsafe_code)]
        fn string(&self, object: &CStr) -> Option<&'a CStr> {
            let mut value = ptr::null_mut();
            // SAFETY: the pattern lives as long as the configuration, `object` is NUL-terminated,
            // and `value` is written only when the result is a match.
            let result = unsafe { (self.config.fc.FcPatternGetString)(self.pattern.as_ptr(), object.as_ptr(), 0, &raw mut value) };
            if result != FcResultMatch || value.is_null() {
                return None;
            }
            // SAFETY: a matched string is NUL-terminated and belongs to the pattern, which the
            // configuration borrowed for `'a` keeps unchanged.
            Some(unsafe { CStr::from_ptr(value.cast_const().cast()) })
        }
    }
}
