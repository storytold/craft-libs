//! A pen reading in degrees, which the AppKit and WinTab readers convert their fields to and the Wayland pointer mapper
//! reads (W3C Pointer Events convention: +x tilts to the right, +y towards the user, rotation clockwise), clamped and
//! made into a [`Sample`] (radians). AppKit reports tilt as -1..=1 of the device's range and WinTab in its axes' units;
//! the Windows Ink reader reports no angles.

use crate::Sample;

/// One pen reading in degrees: tilt -90..=90 per axis, rotation 0..360 clockwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Degrees {
    /// Tip (or eraser) pressure 0..=1; 0 while hovering.
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub rotation: f32,
    /// The eraser end of the pen is in use.
    pub eraser: bool,
}

impl Degrees {
    /// Clamps to the documented ranges and replaces non-finite values: a NaN pressure reads as full pressure, like a
    /// mouse; NaN tilt and rotation as 0.
    pub fn sanitized(self) -> Self {
        let f = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        let rotation = if self.rotation.is_finite() { self.rotation.rem_euclid(360.0) } else { 0.0 };
        Self {
            pressure: f(self.pressure, 0.0, 1.0, 1.0),
            tilt_x: f(self.tilt_x, -90.0, 90.0, 0.0),
            tilt_y: f(self.tilt_y, -90.0, 90.0, 0.0),
            // `rem_euclid` can round up to exactly 360 for tiny negative inputs.
            rotation: if rotation >= 360.0 { 0.0 } else { rotation },
            eraser: self.eraser,
        }
    }

    /// The sanitized reading as a [`Sample`]: tilt in radians, rotation in radians −π..=π (a turn past half reads
    /// negative), no wheel.
    pub fn sample(self) -> Sample {
        let s = self.sanitized();
        let rotation = if s.rotation > 180.0 { s.rotation - 360.0 } else { s.rotation };
        Sample {
            pressure: s.pressure,
            tilt: [s.tilt_x.to_radians(), s.tilt_y.to_radians()],
            rotation: rotation.to_radians(),
            eraser: s.eraser,
            wheel: None,
        }
    }
}

/// Runs a user callback with a sample without letting a panic unwind into the platform's event loop: an unwind through
/// the Objective-C block of the macOS monitor would abort the process or silently stop input. Only the macOS reader
/// uses it; WinTab's `wake` runs in a Win32 hook without it.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn deliver(callback: &dyn Fn(Option<Sample>), sample: Option<Sample>) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(sample)));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A sample back in degrees (rotation 0..360), for comparing with what a platform reported.
    pub(crate) fn degrees(s: Sample) -> Degrees {
        Degrees {
            pressure: s.pressure,
            tilt_x: s.tilt[0].to_degrees(),
            tilt_y: s.tilt[1].to_degrees(),
            rotation: s.rotation.to_degrees().rem_euclid(360.0),
            eraser: s.eraser,
        }
    }

    /// Whether two readings are the same within float rounding of the degree/radian round trip.
    pub(crate) fn close(a: Degrees, b: Degrees) -> bool {
        let near = |x: f32, y: f32| (x - y).abs() < 1e-3;
        near(a.pressure, b.pressure) && near(a.tilt_x, b.tilt_x) && near(a.tilt_y, b.tilt_y) && near(a.rotation, b.rotation) && a.eraser == b.eraser
    }

    #[test]
    fn sanitized_clamps_and_replaces_non_finite() {
        let d = |pressure, tilt_x, tilt_y, rotation, eraser| Degrees { pressure, tilt_x, tilt_y, rotation, eraser };
        assert_eq!(d(1.7, -120.0, f32::NAN, -90.0, true).sanitized(), d(1.0, -90.0, 0.0, 270.0, true));
        assert_eq!(d(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, false).sanitized(), d(1.0, 0.0, 0.0, 0.0, false));
        let s = d(-0.5, 0.0, 0.0, -1e-9, false).sanitized();
        assert_eq!((s.pressure, s.rotation), (0.0, 0.0));
        assert_eq!(d(1.0, 0.0, 0.0, 725.0, false).sanitized().rotation, 5.0);
    }

    #[test]
    fn samples_round_trip_through_degrees() {
        for rotation in [0.0, 90.0, 179.0, 180.0, 181.0, 270.0, 359.0] {
            let reading = Degrees { pressure: 0.5, tilt_x: 30.0, tilt_y: -45.0, rotation, eraser: true };
            let s = reading.sample();
            assert!((-std::f32::consts::PI..=std::f32::consts::PI).contains(&s.rotation), "{rotation}: {s:?}");
            assert!(close(degrees(s), reading), "{rotation}: {s:?}");
        }
    }

    #[test]
    fn deliver_contains_a_panicking_callback() {
        let seen = std::cell::Cell::new(None);
        deliver(&|s| seen.set(s), Some(Sample { pressure: 0.5, ..Default::default() }));
        assert_eq!(seen.get().map(|s| s.pressure), Some(0.5));
        deliver(&|_| panic!("boom"), None);
    }
}
