//! craft-video's `mpeg2/vlc.rs`, whose test reads nothing of the tables it builds.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_build_without_prefix_clashes() {
        let _ = tables();
    }

    #[test]
    fn a_helper_that_asserts_nothing_does_not_count() {
        run("a.svg");
    }

    fn run(name: &str) {
        println!("{:?}", open(name));
    }

    #[test]
    fn empty() {}

    #[test]
    fn a_typed_call_whose_result_is_dropped() {
        let _ = decode::<Format>();
    }

    #[test]
    fn a_nested_helper_that_nothing_calls() {
        fn opens(name: &str) {
            assert!(open(name).is_some());
        }
        open("a.svg");
    }

    #[test]
    fn a_predicate_whose_answer_is_dropped() {
        store().check_password("secret");
    }

    #[test]
    fn a_value_that_nothing_reads() {
        let _ = 42;
    }

    #[test]
    fn a_helper_that_is_named_but_not_called() {
        let _ = opens_it;
    }

    fn opens_it() {
        assert!(open("a.svg").is_some());
    }

    #[test]
    fn a_result_that_is_always_ok() -> Result<(), Error> {
        let _ = open("a.svg");
        Ok(())
    }

    #[test]
    fn a_qualified_ok_is_always_ok_too() -> Result<(), Error> {
        let _ = open("a.svg");
        std::result::Result::Ok(())
    }
}
