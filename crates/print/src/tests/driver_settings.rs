//! The comparison of driver settings that the `print_acceptance` example prints. `cargo test` runs no tests of an example.

use craft_ui::testing::trial;

use private_settings::compare;

#[path = "../../examples/print_acceptance/private_settings.rs"]
mod private_settings;

fn mode(public: u16, extra: &[u8]) -> Vec<u8> {
    let mut buf = vec![0; usize::from(public)];
    buf[68..70].copy_from_slice(&public.to_le_bytes());
    buf[70..72].copy_from_slice(&u16::try_from(extra.len()).unwrap().to_le_bytes());
    buf.extend_from_slice(extra);
    buf
}

#[trial]
fn compares_only_the_declared_private_bytes() {
    let before = mode(220, &[7, 8]);
    let mut after = mode(156, &[7, 8]);
    after[0] = 9;
    after.extend_from_slice(&[0xAA; 16]);
    assert_eq!(compare(&before, &after), Ok("unchanged"));
    assert_eq!(compare(&before, &mode(76, &[7, 8])), Ok("unchanged"));
    assert_eq!(compare(&before, &mode(220, &[8, 7])), Ok("changed"));
    assert_eq!(compare(&before, &mode(220, &[])), Ok("removed"));
    assert_eq!(compare(&mode(220, &[]), &before), Ok("no-input-private-settings"));
}

#[trial]
fn refuses_incomplete_headers_and_declared_lengths() {
    let valid = mode(220, &[42]);
    for bad in [&valid[..71], &valid[..219], &valid[..220], &mode(72, &[])[..]] {
        assert!(compare(bad, &valid).is_err());
        assert!(compare(&valid, bad).is_err());
    }
}
