//! Property tests that take their seed from proptest, generators seeded with a number, and random names of folders.

use rand::rngs::StdRng;
use rand::{Rng as _, SeedableRng as _};

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn a_config_with_its_own_case_count(v in 0..9) {
        prop_assert!(accepts(v));
    }
}

// `proptest!` puts the seed of the variable over this one.
proptest! {
    #![proptest_config(ProptestConfig { rng_seed: RngSeed::Fixed(0x5eed_9a7f), ..ProptestConfig::default() })]

    #[test]
    fn a_config_with_a_number(v in 0..9) {
        prop_assert!(accepts(v));
    }
}

/// The variable replaces the number.
fn runner(cases: u32) -> TestRunner {
    let mut config = ProptestConfig::with_cases(cases);
    if std::env::var_os("PROPTEST_RNG_SEED").is_none() {
        config.rng_seed = RngSeed::Fixed(SEED);
    }
    TestRunner::new(config)
}

#[test]
fn a_runner_with_the_default_seed() {
    let mut runner = TestRunner::new(ProptestConfig::with_cases(48));
    runner.run(&(0..9), |v| check(v)).unwrap();
    assert!(runner.config().rng_seed == RngSeed::Fixed(SEED));
}

#[test]
fn a_generator_with_a_number() {
    let mut rng = StdRng::seed_from_u64(7);
    let width: u8 = rng.random();
    let random = |n: u8| n / 2;
    assert_eq!(decode(&encode(width)), random(width) * 2);
}

#[test]
fn a_folder_with_a_name_of_its_own() {
    let mut name = [0; 8];
    getrandom::fill(&mut name).unwrap();
    assert!(create(&name));
}

#[test]
fn a_generator_of_the_system_with_a_reason() {
    use rand::random as key_number;
    // test/random-seed: allow(the test checks that two keys differ, whatever they are)
    let (a, b) = (key(&mut OsRng), key_number());
    assert_ne!(a, b);
}

#[test]
fn a_function_of_the_name_that_another_test_imports() {
    assert_eq!(key_number(), 7);
}
