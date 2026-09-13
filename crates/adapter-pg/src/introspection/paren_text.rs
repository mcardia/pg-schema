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
//! extracted. Both helpers share a scanner that skips quoted identifiers,
//! strings, and comments before interpreting delimiters. Array brackets
//! also protect commas. The session setting that controls ordinary-string
//! backslash escapes is not available to this reader, so it accepts either
//! lexical mode when only one is valid and preserves input when both modes
//! disagree. Malformed input is never partially decomposed.

/// Visits only unquoted punctuation. Byte scanning is safe here: all
/// delimiters are ASCII, so every returned offset is a UTF-8 boundary.
struct SqlScanner<'a> {
    bytes: &'a [u8],
    offset: usize,
    ordinary_string_backslash_escapes: bool,
}

fn identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn identifier_continue(byte: u8) -> bool {
    identifier_start(byte) || byte.is_ascii_digit() || byte == b'$'
}

impl<'a> SqlScanner<'a> {
    fn new(text: &'a str, ordinary_string_backslash_escapes: bool) -> Self {
        Self {
            bytes: text.as_bytes(),
            offset: 0,
            ordinary_string_backslash_escapes,
        }
    }

    fn quoted(&mut self, quote: u8, escapes: bool) -> Result<(), ()> {
        self.offset += 1;
        while let Some(&byte) = self.bytes.get(self.offset) {
            self.offset += 1;
            if escapes && byte == b'\\' {
                if self.offset == self.bytes.len() {
                    return Err(());
                }
                self.offset += 1;
            } else if byte == quote {
                if self.bytes.get(self.offset) != Some(&quote) {
                    return Ok(());
                }
                self.offset += 1;
            }
        }
        Err(())
    }

    fn next(&mut self) -> Result<Option<(usize, u8)>, ()> {
        while let Some(&byte) = self.bytes.get(self.offset) {
            let start = self.offset;
            let tail = &self.bytes[start..];
            if tail.starts_with(b"--") {
                self.offset += tail
                    .iter()
                    .position(|&b| b == b'\n' || b == b'\r')
                    .unwrap_or(tail.len());
            } else if tail.starts_with(b"/*") {
                self.offset += 2;
                let mut depth = 1usize;
                while depth != 0 {
                    let tail = &self.bytes[self.offset..];
                    if tail.is_empty() {
                        return Err(());
                    }
                    if tail.starts_with(b"/*") {
                        depth += 1;
                        self.offset += 2;
                    } else if tail.starts_with(b"*/") {
                        depth -= 1;
                        self.offset += 2;
                    } else {
                        self.offset += 1;
                    }
                }
            } else if matches!(byte, b'e' | b'E') && tail.get(1) == Some(&b'\'') {
                self.offset += 1;
                self.quoted(b'\'', true)?;
            } else if byte == b'\'' {
                self.quoted(b'\'', self.ordinary_string_backslash_escapes)?;
            } else if byte == b'"' {
                self.quoted(b'"', false)?;
            } else if identifier_start(byte) {
                self.offset += 1;
                while self
                    .bytes
                    .get(self.offset)
                    .is_some_and(|&b| identifier_continue(b))
                {
                    self.offset += 1;
                }
            } else if byte == b'$' {
                let mut end = start + 1;
                if self.bytes.get(end).is_some_and(|&b| identifier_start(b)) {
                    end += 1;
                    while self
                        .bytes
                        .get(end)
                        .is_some_and(|&b| identifier_start(b) || b.is_ascii_digit())
                    {
                        end += 1;
                    }
                }
                if self.bytes.get(end) == Some(&b'$') {
                    let delimiter = &self.bytes[start..=end];
                    let body = &self.bytes[end + 1..];
                    let close = body
                        .windows(delimiter.len())
                        .position(|window| window == delimiter)
                        .ok_or(())?;
                    self.offset = end + 1 + close + delimiter.len();
                } else {
                    self.offset += 1;
                }
            } else {
                self.offset += 1;
                return Ok(Some((start, byte)));
            }
        }
        Ok(None)
    }
}

/// Scans `rest` -- text immediately following an already-consumed opening
/// `(` -- for the byte offset of the `)` that balances it, tracking
/// nested parentheses and brackets along the way. Returns `None` if a
/// quote/comment is unterminated or delimiters are unbalanced. These cases
/// never happen against well-formed
/// PostgreSQL deparser output (every `(` the deparser emits is always
/// eventually balanced) -- callers still handle `None` explicitly rather
/// than assuming it, per this codebase's "verify live, do not assume an
/// unverified invariant" discipline (`schemas::to_schema_names`'s own doc
/// has the precedent this follows).
fn matching_close_paren_with_mode(
    rest: &str,
    ordinary_string_backslash_escapes: bool,
) -> Result<Option<usize>, ()> {
    let mut delimiters = vec![b'('];
    let mut matching_close = None;
    let mut scanner = SqlScanner::new(rest, ordinary_string_backslash_escapes);
    while let Some((offset, byte)) = scanner.next()? {
        if matching_close.is_some() {
            continue;
        }
        match byte {
            b'(' | b'[' => delimiters.push(byte),
            b')' | b']' => {
                let expected = if byte == b')' { b'(' } else { b'[' };
                if delimiters.pop() != Some(expected) {
                    return Ok(None);
                }
                if delimiters.is_empty() {
                    matching_close = Some(offset);
                }
            }
            _ => {}
        }
    }
    Ok(matching_close)
}

fn resolve_ordinary_string_mode<T>(standard: Result<T, ()>, legacy: Result<T, ()>) -> Option<T>
where
    T: PartialEq,
{
    match (standard, legacy) {
        (Ok(standard), Ok(legacy)) if standard == legacy => Some(standard),
        (Ok(result), Err(())) | (Err(()), Ok(result)) => Some(result),
        _ => None,
    }
}

fn matching_close_paren(rest: &str) -> Option<usize> {
    resolve_ordinary_string_mode(
        matching_close_paren_with_mode(rest, false),
        matching_close_paren_with_mode(rest, true),
    )
    .flatten()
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
/// i.e. outside parentheses, brackets, quotes, and comments -- trimming surrounding whitespace
/// from each resulting part. An empty or whitespace-only `text` yields no
/// parts at all (an empty partition-key list is not a shape
/// `pg_get_partkeydef` ever produces, since `PARTITION BY` always names
/// at least one column or expression, but this function makes no
/// assumption about that either way). Malformed input yields one unsplit,
/// trimmed part.
fn split_top_level_commas_with_mode(
    text: &str,
    ordinary_string_backslash_escapes: bool,
) -> Result<Vec<String>, ()> {
    let mut parts = Vec::new();
    let mut delimiters = Vec::new();
    let mut scanner = SqlScanner::new(text, ordinary_string_backslash_escapes);
    let mut start = 0;
    while let Some((offset, byte)) = scanner.next()? {
        match byte {
            b'(' | b'[' => delimiters.push(byte),
            b')' | b']' => {
                let expected = if byte == b')' { b'(' } else { b'[' };
                if delimiters.pop() != Some(expected) {
                    return Err(());
                }
            }
            b',' if delimiters.is_empty() => {
                let part = text[start..offset].trim();
                if part.is_empty() {
                    return Err(());
                }
                parts.push(part.to_string());
                start = offset + 1;
            }
            _ => {}
        }
    }
    if !delimiters.is_empty() {
        return Err(());
    }
    let last = text[start..].trim();
    if last.is_empty() {
        return if start == 0 { Ok(Vec::new()) } else { Err(()) };
    }
    parts.push(last.to_string());
    Ok(parts)
}

pub fn split_top_level_commas(text: &str) -> Vec<String> {
    resolve_ordinary_string_mode(
        split_top_level_commas_with_mode(text, false),
        split_top_level_commas_with_mode(text, true),
    )
    .unwrap_or_else(|| vec![text.trim().to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_extraction_ignores_quoted_delimiters() {
        for expression in [
            "(value <> ')'::text)",
            "value <> 'it'')s,('::text",
            r#""a""),b" <> '('"#,
            r"value <> E'it\'s ), ('::text",
            r"value <> E'\\)'::text",
            "value <> $$),( $$::text",
            "value <> $body$'),($body$::text",
            "value <> $été$),( $été$::text",
            "value <> ')' /* ) /* ( */ , */",
            "value <> ')' -- ), (\n",
        ] {
            let clause = format!("CHECK ({expression}) NOT VALID");
            assert_eq!(
                unwrap_after_prefix(&clause, "CHECK ("),
                Some(expression.to_string()),
                "expression: {expression}"
            );
        }
    }

    #[test]
    fn partition_keys_preserve_quoted_commas_and_nested_expressions() {
        for first in [
            r#""a,b""c""#,
            "'a,b'",
            "E'a\\',b'",
            "$$a,b$$",
            "$tag$a,b$tag$",
            "coalesce(substr(value, 1, 3), ',')",
            "ARRAY[1, 2]",
            "a /* , /* , */ , */",
        ] {
            assert_eq!(
                split_top_level_commas(&format!("{first}, next_key")),
                vec![first.to_string(), "next_key".to_string()],
                "first key: {first}"
            );
        }
    }

    #[test]
    fn legacy_regular_strings_keep_check_delimiters_quoted() {
        let expression = r"value <> 'it\'s ), ('::text";
        let clause = format!("CHECK ({expression}) NOT VALID");

        assert_eq!(
            unwrap_after_prefix(&clause, "CHECK ("),
            Some(expression.to_string())
        );
    }

    #[test]
    fn legacy_regular_strings_keep_top_level_commas_quoted() {
        assert_eq!(
            split_top_level_commas(r"first, 'it\',still_first', next"),
            vec!["first", r"'it\',still_first'", "next"]
        );
    }

    #[test]
    fn standard_regular_strings_do_not_treat_backslashes_as_escapes() {
        assert_eq!(split_top_level_commas(r"'\', next"), vec![r"'\'", "next"]);
    }

    #[test]
    fn ambiguous_or_unbalanced_keys_are_preserved_without_partial_splitting() {
        for keys in [r"'\', x, \'a'", "a, ARRAY[1, 2)", "a, f(b"] {
            assert_eq!(split_top_level_commas(keys), vec![keys.to_string()]);
        }
    }

    #[test]
    fn malformed_quoted_input_is_not_extracted_or_partially_split() {
        for text in [
            "'unterminated)",
            "\"unterminated)",
            "$tag$unterminated)",
            "/* )",
        ] {
            assert_eq!(
                unwrap_after_prefix(&format!("CHECK ({text}"), "CHECK ("),
                None
            );
            let keys = format!("a, {text}");
            assert_eq!(split_top_level_commas(&keys), vec![keys.clone()]);
        }
    }

    #[test]
    fn dollar_and_escape_prefixes_inside_identifiers_do_not_start_strings() {
        assert_eq!(
            split_top_level_commas("value$tag$, b"),
            vec!["value$tag$", "b"]
        );
        assert_eq!(
            unwrap_after_prefix(r"CHECK (value <> '\')", "CHECK ("),
            Some(r"value <> '\'".to_string())
        );
    }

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
    fn split_top_level_commas_returns_unsplit_value_for_empty_fields() {
        for (text, expected) in [("  a,,b  ", "a,,b"), ("a,", "a,"), (",a", ",a")] {
            assert_eq!(
                split_top_level_commas(text),
                vec![expected.to_string()],
                "text: {text}"
            );
        }
    }

    #[test]
    fn split_top_level_commas_of_a_blank_string_is_empty() {
        assert!(split_top_level_commas("").is_empty());
        assert!(split_top_level_commas("   ").is_empty());
    }
}
