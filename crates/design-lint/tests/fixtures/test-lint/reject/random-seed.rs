//! Tests with other input on every run, and property tests that `PROPTEST_RNG_SEED` cannot reach.

use rand::{random, rng as system_rng};

#[test]
fn a_random_picture_survives_a_round_trip() {
    let mut rng = rand::thread_rng();
    let mut other = rand::rng();
    let mut third = StdRng::from_entropy();
    let mut fourth = rand::rngs::SmallRng::from_os_rng();
    let (width, height) = (rand::random::<u8>(), rand::random_range(1..9));
    assert_eq!(decode(&encode(&noise(&mut rng, width, height))), noise(&mut other, width, height));
    assert_eq!(noise(&mut third, 1, 1), noise(&mut fourth, 1, 1));
}

#[test]
fn imported_functions_count_too() {
    let mut rng = system_rng();
    let seed: u64 = random();
    let other = random::<u64>();
    assert_ne!(shuffled(&mut rng, seed), shuffled(&mut OsRng, other));
}

proptest! {
    #[test]
    fn a_property_with_input_of_its_own(v in 0..9) {
        prop_assert!(accepts(v, rand::random()));
    }
}

#[test]
fn a_runner_with_a_number() {
    let mut runner = TestRunner::new(ProptestConfig { rng_seed: RngSeed::Fixed(0x5eed_9a7f), ..ProptestConfig::default() });
    let mut config = ProptestConfig::with_cases(64);
    config.rng_seed = RngSeed::Random;
    assert_eq!(sample(&mut runner), sample(&mut TestRunner::new(config)));
}

#[test]
fn runners_with_a_generator_of_their_own() {
    println!("{:?}", std::env::var("PROPTEST_RNG_SEED"));
    let mut runner = TestRunner::deterministic();
    let mut other = proptest::test_runner::TestRunner::new_with_rng(config(), generator());
    assert_eq!(sample(&mut runner), sample(&mut other));
}

mod inside {
    #[test]
    fn an_import_in_the_function() {
        use rand::random_range as between;
        assert!(accepts(between(0..9)));
    }
}
