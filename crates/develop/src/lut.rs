//! 3D LUT profiles: `.cube` files (the plain-text Cube LUT format: `LUT_3D_SIZE`, optional
//! `DOMAIN_MIN` / `DOMAIN_MAX`, then size³ "r g b" lines with red changing fastest), applied to
//! the display-encoded output colour and blended by the profile amount. Profiles are registered
//! here by id (`lut:…`) and found by the finishing stage (CPU loop and GPU kernel alike).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// A 3D colour lookup table.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut3d {
    pub size: usize,
    pub data: Vec<[f32; 3]>,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub title: Option<String>,
}

impl Lut3d {
    /// Parse a `.cube` file.
    pub fn parse_cube(text: &str) -> Result<Lut3d, String> {
        let profile = craft_cms::lutfile::parse_cube_3d_legacy(text, 256).map_err(|e| e.0)?;
        Ok(Self { size: profile.size, data: profile.data, domain_min: profile.domain_min, domain_max: profile.domain_max, title: profile.title })
    }

    /// Look up `c` (trilinear).
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let s = (n - 1) as f32;
        let mut idx = [0usize; 3];
        let mut frac = [0.0f32; 3];
        for k in 0..3 {
            let span = (self.domain_max[k] - self.domain_min[k]).max(1e-6);
            let x = (((c[k] - self.domain_min[k]) / span).clamp(0.0, 1.0)) * s;
            let i = (x.floor() as usize).min(n - 2);
            idx[k] = i;
            frac[k] = x - i as f32;
        }
        let at = |r: usize, g: usize, b: usize| self.data[r + n * (g + n * b)];
        let lerp = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
        let (r, g, b) = (idx[0], idx[1], idx[2]);
        let c00 = lerp(at(r, g, b), at(r + 1, g, b), frac[0]);
        let c10 = lerp(at(r, g + 1, b), at(r + 1, g + 1, b), frac[0]);
        let c01 = lerp(at(r, g, b + 1), at(r + 1, g, b + 1), frac[0]);
        let c11 = lerp(at(r, g + 1, b + 1), at(r + 1, g + 1, b + 1), frac[0]);
        lerp(lerp(c00, c10, frac[1]), lerp(c01, c11, frac[1]), frac[2])
    }
}

fn registry() -> &'static RwLock<HashMap<String, Arc<Lut3d>>> {
    static R: OnceLock<RwLock<HashMap<String, Arc<Lut3d>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// Make a LUT available to renders under profile id `id` (`lut:…`).
pub fn register(id: &str, lut: Lut3d) {
    registry().write().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), Arc::new(lut));
}

/// The LUT registered for profile `id`.
pub fn get(id: &str) -> Option<Arc<Lut3d>> {
    if !id.starts_with("lut:") {
        return None;
    }
    registry().read().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
}

/// Forget a LUT profile.
pub fn unregister(id: &str) {
    registry().write().unwrap_or_else(|e| e.into_inner()).remove(id);
}

/// Profile ids that render with a LUT.
pub fn is_lut_profile(id: &str) -> bool {
    id.starts_with("lut:")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(f: impl Fn([f32; 3]) -> [f32; 3], n: usize) -> String {
        let mut s = format!("TITLE \"test\"\nLUT_3D_SIZE {n}\n");
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let c = f([r as f32 / (n - 1) as f32, g as f32 / (n - 1) as f32, b as f32 / (n - 1) as f32]);
                    s.push_str(&format!("{} {} {}\n", c[0], c[1], c[2]));
                }
            }
        }
        s
    }

    #[test]
    fn identity_and_swap() {
        let id = Lut3d::parse_cube(&cube(|c| c, 17)).unwrap();
        assert_eq!(id.title.as_deref(), Some("test"));
        let v = id.apply([0.2, 0.55, 0.9]);
        assert!(v.iter().zip([0.2, 0.55, 0.9]).all(|(a, b)| (a - b).abs() < 1e-5), "{v:?}");
        let swap = Lut3d::parse_cube(&cube(|c| [c[2], c[1], c[0]], 9)).unwrap();
        let v = swap.apply([0.1, 0.5, 0.8]);
        assert!((v[0] - 0.8).abs() < 1e-5 && (v[2] - 0.1).abs() < 1e-5, "{v:?}");
        assert!(Lut3d::parse_cube("LUT_1D_SIZE 4\n0 0 0").is_err());
        assert!(Lut3d::parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_err(), "too few entries");
    }

    #[test]
    fn profile_rows_and_domains_match_cms() {
        // Distinct bounds on each channel expose both transposed rows and a lost domain.
        let text = format!("DOMAIN_MIN -1 2 4\nDOMAIN_MAX 1 6 12\n{}", cube(|[r, g, b]| [b, r, g], 2));
        let lut = Lut3d::parse_cube(&text).unwrap();
        let shared = craft_cms::lutfile::parse_cube_3d(&text, 256).unwrap();
        assert_eq!(lut.title, shared.title);
        assert_eq!(lut.size, shared.size);
        assert_eq!(lut.data, shared.data);
        assert_eq!(lut.domain_min, shared.domain_min);
        assert_eq!(lut.domain_max, shared.domain_max);
        // Red is a quarter of the way through its domain, green halfway, blue above the maximum.
        assert_eq!(lut.apply([-0.5, 4.0, 16.0]), [1.0, 0.25, 0.5]);
    }

    #[test]
    fn profile_size_limit_matches_cms() {
        // An empty table at the limit reaches the row-count check without allocating 256³ rows.
        for (size, reason) in [(1, "out of range"), (256, "16777216"), (257, "out of range")] {
            let header = format!("LUT_3D_SIZE {size}");
            let local = Lut3d::parse_cube(&header).unwrap_err();
            let shared = craft_cms::lutfile::parse_cube_3d(&header, 256).unwrap_err();
            assert!(local.contains(reason), "{header}: {local}");
            assert!(shared.to_string().contains(reason), "{header}: {shared}");
        }
    }

    #[test]
    fn profile_skips_text_but_requires_exactly_three_finite_numbers() {
        let profile = |row: &str| format!("DOMAIN_MIN -1 extra 0 0\nLUT_3D_SIZE 2\n{row}\n{}", "0 0 0\n".repeat(7));
        let text = profile("0 extra 1 2");
        let lut = Lut3d::parse_cube(&text).unwrap();
        assert_eq!(lut.domain_min, [-1.0, 0.0, 0.0]);
        assert_eq!(lut.data[0], [0.0, 1.0, 2.0]);
        assert!(craft_cms::lutfile::parse_cube_3d(&text, 256).is_err());
        for row in ["0 extra 1", "0 extra 1 2 3", "0 NaN 1 2", "0 1 inf"] {
            assert!(Lut3d::parse_cube(&profile(row)).is_err(), "{row}");
        }
    }

    #[test]
    fn non_finite_entries_rejected() {
        let bad_line = |body: &str| {
            let e = Lut3d::parse_cube(body).expect_err(body);
            assert!(e.starts_with("bad line"), "{e}");
        };
        bad_line(&format!("LUT_3D_SIZE 2\n{}", "-inf inf nan\n".repeat(8)));
        bad_line(&format!("LUT_3D_SIZE 2\n{}", "1e39 0 0\n".repeat(8)));
        bad_line(&format!("LUT_3D_SIZE 2\n-inf 0 0\n{}", "0 0 0\n".repeat(7)));
        bad_line(&format!("LUT_3D_SIZE 2\nnan 0 0\n{}", "0 0 0\n".repeat(8)));
        bad_line(&format!("LUT_3D_SIZE 2\ninf 0 0\n{}", "0 0 0\n".repeat(8)));
        let ok = cube(|c| c, 2);
        assert!(Lut3d::parse_cube(&ok).is_ok());
        assert!(Lut3d::parse_cube(&format!("DOMAIN_MIN nan 0 0\n{ok}")).is_err());
        assert!(Lut3d::parse_cube(&format!("DOMAIN_MAX inf 1 1\n{ok}")).is_err());
    }
}
