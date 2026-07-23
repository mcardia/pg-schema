//! Entry point: prints the generated fixture DDL to stdout.
//!
//! Invoke from the workspace root and redirect to the committed fixture
//! file (see `fixtures_generator`'s own module doc for the full rationale):
//!
//! ```text
//! cargo run -p fixtures-generator > fixtures/large.sql
//! ```

fn main() {
    print!("{}", fixtures_generator::generate());
}
