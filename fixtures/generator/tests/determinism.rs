//! `generate()` must be a pure function of no external input: same output,
//! byte for byte, on every call — no wall-clock reads, no random seeds, no
//! HashMap/HashSet iteration leaking into the emitted DDL order. This is
//! the property the fixtures convention (AGENTS.md) calls "regenerated
//! deterministically": a re-run must produce a diff-free `fixtures/large.sql`.

#[test]
fn generate_is_byte_identical_across_calls() {
    let first = fixtures_generator::generate();
    let second = fixtures_generator::generate();

    assert_eq!(first, second, "generate() must be deterministic");
}

#[test]
fn generate_is_byte_identical_across_many_calls() {
    // A single repeat catches a stray `HashMap` iteration; ten catches a
    // stray time-based or thread-scheduling source that only shows up
    // intermittently.
    let baseline = fixtures_generator::generate();
    for _ in 0..10 {
        assert_eq!(fixtures_generator::generate(), baseline);
    }
}
