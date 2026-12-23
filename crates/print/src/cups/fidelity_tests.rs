//! Explicit finishing is asked for with IPP attribute fidelity, and an accepted job whose
//! finishing the server changed is not reported as success. Pure checks: they run on every host.

use super::*;
use crate::finishing::{Finishing, Staple};
use craft_ui::testing::trial;

fn has(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle)
}

fn stapled() -> Job {
    Job { finishing: Finishing { staple: Some(Staple::TopLeft), ..Default::default() }, ..Job::default() }
}

/// `boolean ipp-attribute-fidelity = true` as it is encoded on the wire.
fn fidelity_true() -> Vec<u8> {
    let name = b"ipp-attribute-fidelity";
    let mut out = vec![TAG_BOOLEAN, 0, name.len() as u8];
    out.extend(name);
    out.extend([0, 1, 1]);
    out
}

#[trial]
fn explicit_finishing_asks_for_attribute_fidelity() {
    assert!(has(&print_job_request("Office", b"pdf", &stapled()), &fidelity_true()));
    let bin = Job { finishing: Finishing { output_bin: Some("stacker-1".into()), ..Default::default() }, ..Job::default() };
    assert!(has(&print_job_request("Office", b"pdf", &bin), &fidelity_true()));
}

#[trial]
fn a_job_without_finishing_stays_best_effort() {
    assert!(!has(&print_job_request("Office", b"pdf", &Job::default()), b"ipp-attribute-fidelity"));
}

#[trial]
fn only_ignored_or_conflicting_statuses_on_a_finishing_job_count_as_not_as_asked() {
    for status in [0x0001, 0x0002] {
        assert!(status_ok(status));
        assert!(finishing_not_as_asked(status, &stapled()));
        assert!(!finishing_not_as_asked(status, &Job::default()), "no finishing was asked for");
    }
    assert!(!finishing_not_as_asked(0x0000, &stapled()));
    assert!(!status_ok(0x040B), "a refusal is not success");
}
