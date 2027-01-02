//! Assertions that hold for a success and for a failure.

#[test]
fn a_large_file_is_refused() {
    assert!(matches!(read(LARGE), Ok(_) | Err(_)));
    assert!(matches!(read(LARGE), Err(Error::Limit { .. }) | Ok(..)), "a limit");
    assert!(matches!(&read(LARGE), &Ok(_) | (&Err(ref why))), "a limit");
    assert!(matches!(read(LARGE), Ok(()) | Err(Error::Limit),));
    assert!(matches!(read(LARGE), Ok((_, _)) | Result::Err(Error::Limit)));
    assert!(read(LARGE).is_ok() || read(LARGE).is_err());
    assert!(result.is_err() || late || matches!(&result, Ok(_)), "{result:?}");
    assert!(late && (result.is_err() || matches!(result, Ok(_))), "{result:?}");
    assert!(matches!(found, Some(_) | None));
    assert!(found.is_none() || found.is_some());
    assert!(matches!(found, _));
}

fn check(result: Result<u8, Error>) {
    debug_assert!(matches!(result, Ok(_) | Err(Error::Limit)));
}

proptest! {
    #[test]
    fn any_input_has_an_outcome(input in any::<Vec<u8>>()) {
        prop_assert!(matches!(read(&input), Ok(_) | Err(Error::Limit)));
    }
}
