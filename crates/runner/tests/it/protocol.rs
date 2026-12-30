//! The types against the stored messages in `fixtures/protocol-v1.json`.

use craft_runner::protocol::{
    Capabilities, CapabilitiesRequest, Click, JobOutput, JobProgress, JobRef, JobRequest, JobResult, JobState, JobType, MAX_CLICKS, MAX_DESCRIPTION,
    ModelList, ModelRef, Origin, Prompt, PromptError, ProtocolRange, ProtocolUnsupported, SegmentRequest,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Read the stored message as `T`, and check that `T` writes the same message.
fn stored<T: Serialize + DeserializeOwned>(name: &str) -> T {
    let all: Value = serde_json::from_str(include_str!("../fixtures/protocol-v1.json")).unwrap();
    let value: T = serde_json::from_value(all[name].clone()).unwrap_or_else(|err| panic!("{name}: {err}"));
    assert_eq!(serde_json::to_value(&value).unwrap(), all[name], "{name}");
    value
}

#[test]
fn the_types_read_and_write_the_stored_messages() {
    assert_eq!(stored::<CapabilitiesRequest>("capabilities_request").protocol, ProtocolRange::SUPPORTED);
    let capabilities: Capabilities = stored("capabilities");
    assert!(capabilities.job(&JobType::Segment).unwrap().ready);
    // A job type of a newer runner is kept by its name.
    let upscale = capabilities.job(&JobType::Other("upscale".into())).unwrap();
    assert_eq!((upscale.ready, upscale.missing[0].id.as_deref()), (false, Some("sharp-2")));
    assert_eq!(stored::<ProtocolUnsupported>("protocol_unsupported").server_max, 3);

    let clicks = Prompt::Clicks(vec![Click::include(12.5, 40.0), Click::exclude(3.0, 4.0)]);
    let ticket = "00112233445566778899aabbccddeeff";
    assert_eq!(stored::<JobRequest>("start_with_clicks"), JobRequest::Segment(SegmentRequest::new(ticket, clicks)));
    let words = Prompt::Description("red car".into());
    assert_eq!(stored::<JobRequest>("start_with_description"), JobRequest::Segment(SegmentRequest::new(ticket, words)));

    stored::<JobRef>("job");
    assert_eq!(stored::<JobProgress>("running").fraction, Some(0.25));
    assert_eq!(stored::<JobProgress>("failed").state, JobState::Failed);
    let result: JobResult = stored("result");
    assert_eq!((result.origin, result.output), (Origin::local("Outline 3"), JobOutput::Segment { w: 640, h: 480 }));
    assert_eq!(stored::<JobResult>("online_result").origin, Origin::online("Example Service"));
    assert_eq!(stored::<ModelList>("models").models.len(), 2);
    stored::<ModelRef>("model");
}

#[test]
fn a_newer_message_is_read_and_one_that_hides_where_the_work_was_done_is_not() {
    let newer = json!({"protocol": 1, "extra": true, "jobs": [{"job": "segment", "ready": true, "speed": "fast"}]});
    assert!(serde_json::from_value::<Capabilities>(newer).unwrap().job(&JobType::Segment).is_some());
    let silent = json!({"origin": {"model": "Outline 3"}, "output": {"job": "segment", "w": 1, "h": 1}});
    assert!(serde_json::from_value::<JobResult>(silent).is_err(), "left_computer is required");
}

#[test]
fn a_prompt_of_a_newer_app_is_read_and_has_exactly_one_kind() {
    let read = |prompt: Value| {
        let start = json!({"job": "segment", "picture": "ticket", "prompt": prompt, "extra": 1});
        serde_json::from_value::<JobRequest>(start).map(|request| match request {
            JobRequest::Segment(segment) => segment.prompt,
            other => panic!("{other:?}"),
        })
    };
    let click = json!({"x": 1.0, "y": 2.0, "include": true, "extra": true});
    assert_eq!(read(json!({"clicks": [click], "extra": {"a": 1}})).unwrap(), Prompt::Clicks(vec![Click::include(1.0, 2.0)]));
    assert_eq!(read(json!({"extra": true, "description": "red car"})).unwrap(), Prompt::Description("red car".into()));
    for wrong in [
        json!({"clicks": [click], "description": "red car"}),
        json!({"clicks": null, "description": "red car"}),
        json!({"extra": true}),
        json!({}),
        json!([null, "red car"]),
        json!("clicks"),
    ] {
        assert!(read(wrong.clone()).is_err(), "{wrong}");
    }
}

#[test]
fn two_programs_use_the_newest_version_they_both_speak() {
    let range = |min, max| ProtocolRange { min, max };
    for (app, runner, version) in [
        (range(1, 1), range(1, 3), Some(1)),
        (range(1, 4), range(2, 3), Some(3)),
        (range(2, 3), range(1, 1), None),
        (range(1, 1), range(2, 3), None),
        (range(1, 1), range(3, 0), None),
    ] {
        assert_eq!(app.newest_common(runner), version, "{app:?} and {runner:?}");
        assert_eq!(runner.newest_common(app), version, "{runner:?} and {app:?}");
    }
}

#[test]
fn a_prompt_must_point_at_something_in_the_picture() {
    let check = |clicks: Vec<Click>| Prompt::Clicks(clicks).check(10, 20);
    assert_eq!(check(vec![Click::include(0.0, 0.0), Click::exclude(10.0, 20.0)]), Ok(()));
    assert_eq!(check(vec![]), Err(PromptError::NothingIncluded));
    assert_eq!(check(vec![Click::exclude(1.0, 1.0)]), Err(PromptError::NothingIncluded));
    for (x, y) in [(-0.5, 1.0), (10.5, 1.0), (1.0, 20.5), (f32::NAN, 1.0), (1.0, f32::INFINITY)] {
        assert_eq!(check(vec![Click::include(1.0, 1.0), Click::exclude(x, y)]), Err(PromptError::OutsidePicture), "{x}, {y}");
    }
    assert_eq!(check(vec![Click::include(1.0, 1.0); MAX_CLICKS + 1]), Err(PromptError::TooManyClicks));
    let describe = |text: String| Prompt::Description(text).check(10, 20);
    assert_eq!(describe("red car".into()), Ok(()));
    assert_eq!(describe(" \n".into()), Err(PromptError::NoDescription));
    assert_eq!(describe("a".repeat(MAX_DESCRIPTION + 1)), Err(PromptError::LongDescription));
}
