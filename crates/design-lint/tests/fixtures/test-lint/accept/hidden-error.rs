//! Assertions that show the error, that do not need the result to be `Ok`, or whose error is in the log already.

#[test]
fn the_error_is_shown() {
    parse("a").unwrap();
    let r = parse("a");
    assert!(r.is_ok(), "{r:?}");
    assert!(r.is_ok(), "{{{r:?}}}");
    assert!(r.is_ok(), "{name}: {:?}", r.err());
    assert!(r.is_ok() && count() == 1, "{:?}", r.as_ref().err());
    assert!(r.is_ok(), "{r:?}", r = r.err());
    assert!(r.is_ok(), "{}", format!("{r:?}"));
    assert!(r.is_ok(), "{}", describe(&r));
    assert!(done.results[0].is_ok(), "{:?}", done.results[0]);
    assert!(results[&id].is_ok(), "{:?}", results[&id]);
}

#[test]
fn the_result_can_be_an_error() {
    assert!(!parse("a").is_ok());
    assert!(parse("a").is_ok() || flag);
    assert!(cached | refresh().is_ok());
    assert!(flag == parse("a").is_ok());
    assert_eq!(parse("a").is_ok(), valid);
    assert!(list.iter().all(|x| x.is_ok()));
    assert!(parse("a").is_ok_and(|n| n == 1));
    if parse("a").is_ok() {
        check();
    }
}

#[test]
fn the_message_of_the_panic_is_in_the_log() {
    assert!(std::panic::catch_unwind(|| draw("a")).is_ok());
    assert!(catch_unwind(AssertUnwindSafe(|| draw("b"))).is_ok(), "{name}");
    assert!(worker.join().is_ok());
    let drawn = catch_unwind(draw);
    let drawn = drawn;
    assert!(drawn.is_ok());
    {
        let drawn = parse("a");
        drawn.unwrap();
    }
    assert!(drawn.as_ref().is_ok());
}

#[test]
#[should_panic]
fn the_assertion_fails_on_purpose() {
    assert!(parse("").is_ok());
}

proptest! {
    #[test]
    fn every_text_reads(text in ".*") {
        let r = parse(&text);
        prop_assert!(r.is_ok(), "{r:?}");
    }

    #[test]
    #[should_panic(expected = "assertion failed")]
    fn an_empty_text_fails_on_purpose(spaces in " *") {
        assert!(parse(&spaces).is_ok());
    }
}
