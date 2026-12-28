//! This binary keeps the standard allocator, so nothing is counted in it.

use craft_testkit::peak_memory;

#[test]
#[should_panic(expected = "does not install `PeakAlloc`")]
fn growth_fails_without_the_counting_allocator() {
    peak_memory::growth(|| vec![1_u8; 1 << 20]);
}
