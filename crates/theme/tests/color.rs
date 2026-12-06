//! The colour boundaries every host crosses: linear-light channels against the encoded ones a
//! picker edits, and the hex codes a hex field reads.

use craft_theme::Srgba;

/// Slack for a round trip through `f32` and the sRGB curve.
const ROUND_TRIP: f32 = 1e-5;

#[test]
fn linear_and_encoded_channels_round_trip() {
    for linear in [[0.0, 0.002, 0.003_130_8], [0.01, 0.214, 0.5], [0.75, 0.9, 1.0]] {
        let back = Srgba::from_linear_rgb(linear).to_linear_rgb();
        for (a, b) in linear.iter().zip(back) {
            assert!((a - b).abs() < ROUND_TRIP, "{linear:?} came back as {back:?}");
        }
    }
    let encoded = Srgba::rgb(0.2, 0.5, 0.8);
    let again = Srgba::from_linear_rgb(encoded.to_linear_rgb());
    for (a, b) in [(encoded.r, again.r), (encoded.g, again.g), (encoded.b, again.b)] {
        assert!((a - b).abs() < ROUND_TRIP, "{encoded:?} came back as {again:?}");
    }
    // A mid grey is darker in linear light than it is encoded: a wrong direction or exponent
    // would keep the round trip but break this.
    let mid = Srgba::rgb(0.5, 0.5, 0.5).to_linear_rgb();
    assert!(mid.iter().all(|&c| c > 0.0 && c < 0.5), "mid grey decoded to {mid:?}");

    assert_eq!(Srgba::BLACK.to_linear_rgb(), [0.0; 3]);
    assert_eq!(Srgba::from_linear_rgb([0.0; 3]), Srgba::BLACK);
    for c in Srgba::WHITE.to_linear_rgb() {
        assert!((c - 1.0).abs() < ROUND_TRIP, "white decoded to {c}");
    }
    let white = Srgba::from_linear_rgb([1.0; 3]);
    for c in [white.r, white.g, white.b] {
        assert!((c - 1.0).abs() < ROUND_TRIP, "linear white encoded to {white:?}");
    }
    assert_eq!(white.a, 1.0, "a colour from linear channels is opaque");
}

#[test]
fn a_malformed_hex_code_is_refused() {
    for good in ["#ff8800", "ff8800", "#f80", " #F80 ", "#ff880080"] {
        assert!(Srgba::from_hex(good).is_some(), "{good:?} should read");
    }
    assert_eq!(Srgba::from_hex("#f80"), Srgba::from_hex("ff8800"), "three digits double each digit");
    for bad in ["##f80", "##ff8800", "+f80", "#+f8800", "#ff88", "#ff88001", "#gg8800", "#ff８800", "", "#"] {
        assert_eq!(Srgba::from_hex(bad), None, "{bad:?} is no hex code");
    }
}
