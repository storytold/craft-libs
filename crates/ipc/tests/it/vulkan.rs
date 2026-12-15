use craft_ipc::LinkError;
use craft_ipc::surface::vulkan::{Buffer, BufferFormat, Consumer, FrameKey, Producer};
use serde_json::json;

const BUFFER: Buffer = Buffer { device_uuid: [19; 16], width: 1931, height: 1081, format: BufferFormat::LinearRgba32fPremul };
const KEY: FrameKey = FrameKey { request: u64::MAX - 2, revision: 4, tick: -9_007_199_254_740_993 };

#[test]
fn registration_requires_a_matching_tightly_packed_local_buffer() {
    let (_, bind) = Producer::register((), BUFFER).unwrap();
    assert_eq!(BUFFER.byte_len().unwrap(), u64::from(BUFFER.width) * u64::from(BUFFER.height) * 4 * 4);
    for invalid in [Buffer { device_uuid: [0; 16], ..BUFFER }, Buffer { width: 0, ..BUFFER }, Buffer { height: u32::MAX, ..BUFFER }] {
        assert!(Producer::register((), invalid).is_err());
    }
    for other in [Buffer { device_uuid: [20; 16], ..BUFFER }, Buffer { width: BUFFER.height, height: BUFFER.width, ..BUFFER }] {
        assert!(Consumer::register((), other, bind.clone()).is_err());
    }
    for field in ["handle", "pixels", "stride", "offset"] {
        let mut injected = bind.clone();
        injected["buffer"][field] = json!(12);
        assert!(Consumer::register((), BUFFER, injected).is_err());
    }
    let mut wrong = bind;
    wrong["kind"] = json!("d3d12.bind.v1");
    assert!(Consumer::register((), BUFFER, wrong).is_err());
}

#[test]
fn opposite_directions_cannot_share_completions_or_reuse_a_busy_slot() {
    let (mut a, bind_a) = Producer::register((), BUFFER).unwrap();
    let (mut b, bind_b) = Producer::register((), BUFFER).unwrap();
    let mut to_b = Consumer::register(3, BUFFER, bind_a).unwrap();
    let mut to_a = Consumer::register(5, BUFFER, bind_b).unwrap();
    let ab = a.publish(KEY, |_, _| Ok(())).unwrap();
    let ba = b.publish(KEY, |_, _| Ok(())).unwrap();
    assert!(to_a.consume(ab.clone(), KEY, |_, _| panic!("wrong direction")).is_err());
    let mut injected = ab.clone();
    injected["handle"] = json!(123);
    assert!(to_b.consume(injected, KEY, |_, _| panic!("unexpected field")).is_err());
    let mut wrong_api = ab.clone();
    wrong_api["kind"] = json!("d3d12.ready.v1");
    assert!(to_b.consume(wrong_api, KEY, |_, _| panic!("foreign API")).is_err());
    let revised = FrameKey { revision: KEY.revision + 1, ..KEY };
    let mut completed = 0;
    let done_ab = to_b
        .consume(ab.clone(), revised, |image, generation| {
            assert_eq!(image, None);
            completed = generation;
            Ok(())
        })
        .unwrap();
    assert!(to_b.consume(ab, KEY, |_, _| panic!("replay")).is_err());
    let done_ba = to_a
        .consume(ba, KEY, |image, generation| {
            assert_eq!(image, Some(&5));
            assert_eq!(generation, completed);
            Ok(())
        })
        .unwrap();
    assert!(a.reclaim(&done_ba, |_| panic!("foreign completion")).is_err());
    b.reclaim(&done_ba, |_| completed).unwrap();
    assert!(matches!(a.reclaim(&done_ab, |_| completed - 1), Err(LinkError::NotReady(_))));
    assert!(matches!(a.publish(revised, |_, _| panic!("in use")), Err(LinkError::Busy(_))));
    a.reclaim(&done_ab, |_| completed).unwrap();
    let next = a.publish(revised, |_, _| Ok(())).unwrap();
    let release = to_b
        .consume(next, revised, |image, generation| {
            assert_eq!(image, Some(&3));
            assert!(generation > completed);
            completed = generation;
            Ok(())
        })
        .unwrap();
    assert!(a.reclaim(&done_ab, |_| panic!("stale completion")).is_err());
    a.reclaim(&release, |_| completed).unwrap();
}

#[test]
fn failed_submissions_retire_the_slot_even_if_the_message_is_retried() {
    let (mut writer, _) = Producer::register((), BUFFER).unwrap();
    assert_eq!(writer.publish(KEY, |_, _| Err(LinkError::Timeout)), Err(LinkError::Timeout));
    assert_eq!(writer.publish(KEY, |_, _| panic!("resubmitted a failed write")), Err(LinkError::Closed));

    let (mut writer, bind) = Producer::register((), BUFFER).unwrap();
    let mut reader = Consumer::register((), BUFFER, bind).unwrap();
    let frame = writer.publish(KEY, |_, _| Ok(())).unwrap();
    assert_eq!(reader.consume(frame.clone(), KEY, |_, _| Err(LinkError::Timeout)), Err(LinkError::Timeout));
    assert_eq!(reader.consume(frame, KEY, |_, _| panic!("resubmitted a failed read")), Err(LinkError::Closed));
}

#[test]
fn a_different_key_or_unexpected_timeline_cannot_unlock_a_buffer() {
    let (mut writer, bind) = Producer::register((), BUFFER).unwrap();
    let mut reader = Consumer::register((), BUFFER, bind).unwrap();
    let mut submitted = 0;
    let frame = writer
        .publish(KEY, |_, generation| {
            submitted = generation;
            Ok(())
        })
        .unwrap();
    let release = reader.consume(frame, KEY, |_, _| Ok(())).unwrap();
    let mut stale = release.clone();
    stale["key"]["tick"] = json!(KEY.tick + 1);
    assert!(writer.reclaim(&stale, |_| panic!("different frame")).is_err());
    assert!(writer.reclaim(&release, |_| submitted + 1).is_err());
    assert!(writer.reclaim(&release, |_| submitted).is_err());
    assert_eq!(writer.publish(KEY, |_, _| panic!("reused an invalid timeline")), Err(LinkError::Closed));
}
