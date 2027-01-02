//! Assertions of a success that say what the error was, or that look at no error with a text.

#[test]
fn good_input_is_read() {
    parse(GOOD).unwrap();
    for (what, input) in cases() {
        let result = parse(input);
        assert!(result.is_ok(), "{what}: {result:?}");
        assert!(result.is_ok(), "{what}: {:?}", result);
        assert!(result.as_ref().is_ok(), "{what}: {:?}", result.as_ref().err());
        assert!(!input.is_empty() && result.is_ok(), "{what}: {result:?}");
        assert!(parse(input).is_ok(), "{what}: {:?}", parse(input).err());
        assert!(state.result.is_ok(), "{what}: {:?}", state.result);
        assert!(state.result.is_ok(), "{what}: {state:?}");
    }
    // The panic of a thread or of a closure prints its own message.
    assert!(worker.join().is_ok());
    assert!(std::panic::catch_unwind(|| parse(BAD)).is_ok(), "bad input does not panic");
    // The other side can hold instead.
    assert!(parse(GOOD).is_ok() || cfg!(windows));
    assert!(!parse(BAD).is_ok());
    assert!(parse(BAD).is_err());
    // test/lost-error: allow(the health of a device has no text)
    assert!(device.health.is_ok());
}

proptest! {
    #[test]
    fn any_input_is_read(input in any::<Vec<u8>>()) {
        let result = parse(&input);
        prop_assert!(result.is_ok(), "{result:?}");
    }

    // test/lost-error: allow(the health of a device has no text)
    #[test]
    fn any_device_is_healthy(number in 0..9) {
        prop_assert!(device(number).health.is_ok());
    }
}
