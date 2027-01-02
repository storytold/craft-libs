//! Tests that expect a success and do not say what the error was.

#[test]
fn good_input_is_read() {
    assert!(parse(GOOD).is_ok());
    assert!(parse(GOOD).is_ok(), "good input is read");
    debug_assert!((parse(GOOD)).is_ok());
    for (what, input) in cases() {
        assert!(parse(input).is_ok(), "{what}");
        assert!(parse(input).is_ok(), "{}", what);
        assert!(!input.is_empty() && parse(input).is_ok(), "{what}");
        let result = parse(input);
        assert!(result.is_ok(), "{what}: {{result}}");
        assert!(result.as_ref().is_ok(), "{results}");
        assert!(read(&input).unwrap().is_ok());
        let write = || {
            assert!(state.result.is_ok(), "{what}: {}", state.name);
        };
        write();
    }
    assert!(vec![1].iter().all(|_| {
        assert!(parse(GOOD).is_ok());
        true
    }));
    let result = parse(GOOD);
    assert!(result.is_ok(), "read: {}", result.is_ok());
    assert!(result.is_ok(), "read: {:?}", result.ok());
}

proptest! {
    #[test]
    fn any_input_is_read(input in any::<Vec<u8>>()) {
        prop_assert!(parse(&input).is_ok());
        for part in input.chunks(3) {
            prop_assert!(!part.is_empty() && parse(part).is_ok(), "{}", part.len());
        }
    }
}
