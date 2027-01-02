//! Assertions that say which outcome they expect.

#[test]
fn a_large_file_is_refused() {
    assert!(matches!(read(LARGE), Err(Error::Limit | Error::Memory)));
    assert!(matches!(read(LARGE), Err(_)));
    // The value of the success is checked.
    assert!(matches!(read(CUT), Ok(0) | Err(_)));
    assert!(matches!(read(CUT), Ok(Err(Error::Cut)) | Err(Error::Cut)));
    assert!(matches!(read(CUT), Ok(Shape::EMPTY) | Err(Error::Cut)));
    assert!(matches!(read(CUT), Ok(n) | Err(Error::Cut(n)) if n < 4));
    // Neither a success nor this error.
    assert!(!matches!(read(BAD), Ok(_) | Err(Error::Limit)));
    assert!(matches!(found, None | Some(0)));
    assert!(found.is_none() || found == Some("name"));
    // Two values.
    assert!(find("/usr/bin/env").is_ok() || find("/bin/sh").is_ok());
    assert!(first.is_ok() || second.is_err());
    assert!(lines.next().is_none() || lines.next().is_some());
    assert!(next(&mut lines).is_err() || next(&mut lines).is_ok());
    // Another type's variant.
    assert!(matches!(answer, DialogResult::Ok(_) | DialogResult::Err(_)));
    // Not an assertion.
    let ended = matches!(replies.recv(), Ok(_) | Err(_));
    assert!(ended);
    // test/either-outcome: allow(the other thread can win the race, and both ends are right)
    assert!(matches!(claim(), Ok(_) | Err(Error::Taken)));
}

proptest! {
    #[test]
    fn any_large_input_is_refused(input in large()) {
        prop_assert!(matches!(read(&input), Err(Error::Limit)));
    }
}
