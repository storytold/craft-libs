//! Tests that check something: themselves, through a helper, when they compile, or that the code returns.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_build_without_prefix_clashes() {
        assert_eq!(tables().mba.len(), 1 << 11);
    }

    #[test]
    fn a_helper_asserts() {
        through("a.svg");
    }

    fn through(name: &str) {
        opens(name);
    }

    fn opens(name: &str) {
        assert!(open(name).is_some());
    }

    #[test]
    fn a_result_that_must_be_ok() -> Result<(), Error> {
        open("a.svg")?;
        Ok(())
    }

    #[test]
    fn a_result_that_the_harness_reads() -> Result<(), Error> {
        validate("a.svg")
    }

    #[test]
    fn hostile_input_never_panics() {
        let _ = parse(&[0xff; 64]);
    }

    #[test]
    #[should_panic(expected = "the default limit is zero")]
    fn a_zero_limit_is_refused() {
        with_limit(0);
    }

    #[test]
    fn the_decoder_is_send() {
        fn send<T: Send>() {}
        send::<TrackDecoder>();
    }

    #[test]
    fn the_signature_stays() {
        let _: fn(&Path) -> Option<File> = open;
    }

    #[test]
    fn the_guard_is_not_send() {
        let _ = <Guard<'static> as AmbiguousIfSend<_>>::some_item;
    }

    #[test]
    fn a_nested_helper_asserts() {
        fn reads(name: &str) {
            assert!(read(name).is_some());
        }
        reads("a.svg");
    }
}
