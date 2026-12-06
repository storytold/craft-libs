#[test]
fn phrase_is_atomic_and_undoable() {
    let mut e = Engine::default();
    let track = e.session_mut().add_track(TrackKind::Instrument, ChannelFormat::Stereo, Some("Keys"));
    let clip = e.execute("midi.new_clip", &json!({"track":track})).unwrap()["clip"].clone();
    let n = json!({"pitch":60,"start_ticks":0,"length_ticks":240});
    assert!(e.execute("midi.add_phrase", &json!({"clip":clip,"notes":[n,{"pitch":128}]})).is_err());
    assert_eq!(e.execute("midi.notes", &json!({"clip":clip})).unwrap()["notes"], json!([]));
    e.execute("midi.add_phrase", &json!({"clip":clip,"notes":[n]})).unwrap();
    e.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(e.execute("midi.notes", &json!({"clip":clip})).unwrap()["notes"], json!([]));
}
