//! Two small, pure text helpers this task's own `pg_catalog` deparse
//! output needs to decompose further than the deparser itself produces --
//! shared by [`super::tables`]'s partition-key decomposition and
//! [`super::domain_types`]'s `CHECK` expression extraction, rather than
//! duplicated in both (both need the identical "walk past balanced
//! parentheses" primitive, only the surrounding strip differs).
//!
//! ## Why a hand-rolled scanner, not a naive string split
//!
//! Neither `pg_get_partkeydef()`'s partition-key list nor
//! `pg_get_constraintdef()`'s `CHECK (...)` clause is a format this crate
//! controls -- both are PostgreSQL's own deparser output, and a naive
//! `str::split(',')`/`strip_suffix(')')` breaks on exactly the shapes a
//! real schema can produce:
//!
//! - A multi-argument expression used as one partition-key entry --
//!   confirmed live against a disposable PG 17 container:
//!   `PARTITION BY RANGE (substr(y, 1, 3), z)` deparses back as
//!   `RANGE (substr(y, 1, 3), z)`, verbatim. A naive top-level
//!   `split(',')` would wrongly cut `substr(y` away from `1, 3)`,
//!   producing three bogus parts instead of two real ones.
//! - A `NOT VALID` domain check -- confirmed live:
//!   `pg_get_constraintdef(oid, true)` on a `NOT VALID` domain
//!   constraint returns `CHECK (VALUE > 0) NOT VALID`, which does
//!   *not* end in `)` at all. A naive `strip_suffix(')')` would silently
//!   fail to match (or, worse, strip the wrong trailing text) instead of
//!   locating the `CHECK (...)` clause's own real closing paren.
//!
//! Both cases are solved the same way: find the `)` that balances the
//! `(` immediately after a known prefix, tracking nesting depth as the
//! scan proceeds, and treat everything from there onward (a trailing
//! `NOT VALID`, or nothing at all) as not part of the clause being
//! extracted. This module does not need to be quote-aware: every
//! partition-key entry or `CHECK` expression this scanner is ever asked
//! to split further is already known, from the live evidence above, to
//! keep any comma it contains strictly inside a balanced `(...)` region
//! (a bare, unparenthesized multi-token entry such as a plain column
//! reference never itself contains a comma -- an identifier with a
//! literal comma in it would have to be quoted, `"a,b"`, a pathological
//! case no fixture or live probe this task ran ever produced, and is not
//! specially handled here).

/// Scans `rest` -- text immediately following an already-consumed opening
/// `(` -- for the byte offset of the `)` that balances it, tracking
/// nested `(`/`)` pairs along the way. Returns `None` only if `rest`
/// never returns to depth zero, which never happens against well-formed
/// PostgreSQL deparser output (every `(` the deparser emits is always
/// eventually balanced) -- callers still handle `None` explicitly rather
/// than assuming it, per this codebase's "verify live, do not assume an
/// unverified invariant" discipline (`schemas::to_schema_names`'s own doc
/// has the precedent this follows).
fn matching_close_paren(rest: &str) -> Option<usize> {
    let mut depth: u32 = 1;
    for (offset, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Strips `prefix` (which must end in `(`) from the front of `text`, then
/// returns the substring up to -- but not including -- the `)` that
/// balances that opening paren. Any text after that closing paren (a
/// trailing `NOT VALID`, module docs above) is discarded, not appended.
/// Returns `None` when `text` does not start with `prefix` at all, or
/// when the scan never finds a balancing close paren (module docs above:
/// never observed live, but not assumed).
pub fn unwrap_after_prefix(text: &str, prefix: &str) -> Option<String> {
    debug_assert!(
        prefix.ends_with('('),
        "unwrap_after_prefix's prefix must end in '(' -- the paren this function balances"
    );
    let rest = text.strip_prefix(prefix)?;
    let end = matching_close_paren(rest)?;
    Some(rest[..end].to_string())
}

/// Splits `text` on every top-level comma -- one at nesting depth zero,
/// i.e. not inside a `(...)` region -- trimming surrounding whitespace
/// from each resulting part. An empty or whitespace-only `text` yields no
/// parts at all (an empty partition-key list is not a shape
/// `pg_get_partkeydef` ever produces, since `PARTITION BY` always names
/// at least one column or expression, but this function makes no
/// assumption about that either way).
pub fn split_top_level_commas(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth: i32 = 0;
    let mut current = String::new();
    for ch in text.chars() {
        match ch {
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                parts.push(current.trim().to_string());
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    let last = current.trim();
    if !last.is_empty() {
        parts.push(last.to_string());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwrap_after_prefix_extracts_a_simple_clause() {
        assert_eq!(
            unwrap_after_prefix("CHECK (VALUE > 0)", "CHECK ("),
            Some("VALUE > 0".to_string())
        );
    }

    #[test]
    fn unwrap_after_prefix_discards_a_trailing_not_valid_suffix() {
        // Confirmed live: pg_get_constraintdef(oid, true) on a NOT VALID
        // domain check produces exactly this shape (module docs above).
        assert_eq!(
            unwrap_after_prefix("CHECK (VALUE > 0) NOT VALID", "CHECK ("),
            Some("VALUE > 0".to_string())
        );
    }

    #[test]
    fn unwrap_after_prefix_balances_nested_parens_inside_the_clause() {
        assert_eq!(
            unwrap_after_prefix("CHECK ((VALUE > 0) AND (VALUE < 100))", "CHECK ("),
            Some("(VALUE > 0) AND (VALUE < 100)".to_string())
        );
    }

    #[test]
    fn unwrap_after_prefix_returns_none_when_the_prefix_does_not_match() {
        assert_eq!(unwrap_after_prefix("NOT A CHECK CLAUSE", "CHECK ("), None);
    }

    #[test]
    fn unwrap_after_prefix_returns_none_when_unbalanced() {
        assert_eq!(unwrap_after_prefix("CHECK (VALUE > 0", "CHECK ("), None);
    }

    #[test]
    fn split_top_level_commas_splits_plain_column_names() {
        assert_eq!(
            split_top_level_commas("order_date"),
            vec!["order_date".to_string()]
        );
        assert_eq!(
            split_top_level_commas("a, b"),
            vec!["a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn split_top_level_commas_keeps_a_multi_arg_function_call_as_one_part() {
        // Confirmed live: RANGE (substr(y, 1, 3), z) -- module docs above.
        assert_eq!(
            split_top_level_commas("substr(y, 1, 3), z"),
            vec!["substr(y, 1, 3)".to_string(), "z".to_string()]
        );
    }

    #[test]
    fn split_top_level_commas_keeps_a_doubly_wrapped_expression_as_one_part() {
        // Confirmed live: RANGE (((a + b)), a) -- the deparser's own
        // defensive double-wrap for an operator expression.
        assert_eq!(
            split_top_level_commas("((a + b)), a"),
            vec!["((a + b))".to_string(), "a".to_string()]
        );
    }

    #[test]
    fn split_top_level_commas_trims_surrounding_whitespace() {
        assert_eq!(
            split_top_level_commas("  a  ,  b  "),
            vec!["a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn split_top_level_commas_of_a_blank_string_is_empty() {
        assert!(split_top_level_commas("").is_empty());
        assert!(split_top_level_commas("   ").is_empty());
    }
}
