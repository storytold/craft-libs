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

/// The group (delimiter tag) each attribute name of an IPP request sits in.
fn groups_of(request: &[u8]) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    let mut at = 8;
    let mut group = 0;
    while let Some(&tag) = request.get(at) {
        at += 1;
        if tag == 0x03 {
            break;
        }
        if tag < 0x10 {
            group = tag;
            continue;
        }
        let Some(len) = request.get(at..at + 2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]]))) else { break };
        let name = request.get(at + 2..at + 2 + len).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        let Some(vlen) = request.get(at + 2 + len..at + 4 + len).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]]))) else { break };
        at += 4 + len + vlen;
        if !name.is_empty() {
            out.push((group, name));
        }
    }
    out
}

#[trial]
fn attribute_fidelity_is_an_operation_attribute_not_a_job_attribute() {
    let groups = groups_of(&print_job_request("Office", b"pdf", &stapled()));
    assert!(groups.contains(&(GROUP_OPERATION, "ipp-attribute-fidelity".into())), "{groups:?}");
    assert!(!groups.contains(&(GROUP_JOB, "ipp-attribute-fidelity".into())), "{groups:?}");
    assert!(groups.contains(&(GROUP_JOB, "finishings".into())), "the finishing itself stays a job attribute: {groups:?}");
}

#[trial]
fn a_queued_error_carries_the_do_not_resend_notice_once() {
    use crate::submission::{Failure, JobId, Receipt};
    let failure = Failure::OutcomeUnknown {
        message: "accepted".into(),
        status: None,
        receipt: Some(Receipt { message: "m".into(), job_id: Some(JobId::Ipp(9)), status: None }),
    };
    let error = crate::Error::from(failure);
    assert!(error.may_be_queued());
    let text = error.to_string();
    assert_eq!(text.matches("do not send it again").count(), 1, "{text}");
    assert!(text.contains("accepted") && text.contains('9') && !text.contains("final outcome"), "{text}");
    assert!(!crate::Error::from(Failure::not_submitted("nope")).may_be_queued());
}

#[trial]
fn a_declined_reply_that_names_a_job_is_queued_and_one_that_does_not_is_unsent() {
    let named = print_job_outcome(0x0400, Some(7), "Office", &Job::default()).unwrap_err();
    assert!(named.may_be_queued() && named.to_string().contains("Office-7"), "{named:?}");
    let anonymous = print_job_outcome(0x0400, None, "Office", &Job::default()).unwrap_err();
    assert!(!anonymous.may_be_queued(), "a refusal with no job is the genuine refusal: {anonymous:?}");
    let unusable = print_job_outcome(0x0400, Some(0), "Office", &Job::default()).unwrap_err();
    assert!(!unusable.may_be_queued(), "job id 0 is not a usable id: {unusable:?}");
}

#[trial]
fn the_simple_path_outcome_keeps_a_plain_acceptance_a_success() {
    assert_eq!(print_job_outcome(0x0000, Some(3), "Office", &Job::default()).unwrap(), "request id is Office-3");
    assert!(print_job_outcome(0x0001, Some(3), "Office", &stapled()).unwrap_err().may_be_queued());
}

#[trial]
fn nothing_listening_is_an_unsent_job() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let error = post_job(&[Server::Tcp(addr)], "/printers/Office", b"x").unwrap_err();
    assert!(!error.may_be_queued(), "no connection was made, so nothing was spooled: {error:?}");
}
