//! Assertions that a result is `Ok`, which fail without the error.

#[test]
fn a_call() {
    assert!(parse("a").is_ok());
    assert!(parse("a").is_ok(), "it reads {:?}", "a");
    assert!((count() == 1 && parse("a").as_ref().is_ok()));
    // The same call in the message runs again.
    assert!(replies.try_recv().is_ok(), "{:?}", replies.try_recv());
    debug_assert!(parse("a|b").is_ok());
}

#[test]
fn a_name_that_the_message_does_not_show() {
    let r = parse("a");
    assert!(r.is_ok());
    assert!(r.is_ok(), "read: {}", r.as_ref().is_ok());
    assert!(r.clone().is_ok(), "it reads {}", other.name);
    assert!(r.is_ok(), "{rest} {}", other.r);
    assert!(r.is_ok(), "{}", label("r"));
    assert!(r.is_ok(), "{r:?}", r = other);
    assert!(r.is_ok(), "{{r:?}}");
    assert!(done.results[0].is_ok(), "{:?}", done.results[1]);
    assert!(r.is_ok(), "input: {}", "{r:?}");
    assert!(r.is_ok(), "{}", stringify!(r));
    assert!(r.is_ok(), "{}", matches!(r, Err(_)));
    assert!(r.is_ok(), "{:?}", r.as_ref().ok());
}

#[test]
fn a_name_that_no_longer_holds_what_a_panic_left() {
    let drawn = std::panic::catch_unwind(draw);
    let drawn = parse(drawn);
    assert!(drawn.is_ok());
    for drawn in all() {
        assert!(drawn.is_ok());
    }
}

fn opens(path: &Path) {
    within(|| assert!(open(path).is_ok()));
    assert!(open(path).is_ok());
}

proptest! {
    #[test]
    fn every_text_reads(text in ".*") {
        prop_assert!(parse(&text).is_ok());
    }

    #[test]
    #[should_panic]
    fn an_empty_text_fails_on_purpose(spaces in " *") {
        assert!(parse(&spaces).is_ok());
    }

    #[test]
    fn every_number_reads(n in 0..9) {
        prop_assert!(parse(&n.to_string()).is_ok());
    }
}
