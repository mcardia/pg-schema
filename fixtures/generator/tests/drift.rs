//! Drift guard between the generator and the committed `fixtures/large.sql`.
//!
//! `tests/coverage.rs` and `tests/determinism.rs` only ever call
//! `generate()` in-memory and assert against the fresh string they get back
//! — neither one reads the committed file. That leaves a gap: an edit to
//! `src/lib.rs` that isn't followed by re-running
//! `cargo run -p fixtures-generator > fixtures/large.sql` would leave the
//! committed fixture silently stale while the rest of this crate's test
//! suite stays green, defeating AGENTS.md's fixtures convention
//! ("generated fixtures commit both generator and output, regenerated
//! deterministically"). This file closes that gap by comparing the
//! committed file's bytes directly against today's `generate()` output.

/// If this test fails, `src/lib.rs` was edited without regenerating the
/// committed fixture: re-run
/// `cargo run -p fixtures-generator > fixtures/large.sql` from the
/// workspace root and commit the refreshed `fixtures/large.sql` alongside
/// the source change.
#[test]
fn the_committed_fixture_matches_what_generate_produces_today() {
    let committed = include_str!("../../large.sql");

    assert_eq!(
        committed,
        fixtures_generator::generate(),
        "fixtures/large.sql is stale -- rerun \
         `cargo run -p fixtures-generator > fixtures/large.sql` and commit the result",
    );
}
