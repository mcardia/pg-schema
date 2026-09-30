//! Two small, pure text helpers this task's own `pg_catalog` deparse
//! output needs to decompose further than the deparser itself produces --
//! shared by [`super::tables`]'s partition-key decomposition,
//! [`super::domain_types`]'s and [`super::constraints_and_indexes`]'s
//! `CHECK` expression extraction, [`super::triggers`]'s `WHEN` extraction
//! and the index-expression lists, rather than duplicated in each (all
//! need the identical "walk past balanced parentheses" primitive, only the
//! surrounding strip differs).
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
//! `NOT VALID`, a trigger's `EXECUTE FUNCTION ...` arguments, or nothing
//! at all) as not part of the clause being extracted: the scan returns at
//! the balancing parenthesis and never reads past it.
//!
//! ## Lexical form: ordinary strings are standard-conforming
//!
//! The shared scanner skips quoted identifiers, strings, dollar-quoted
//! bodies and comments before interpreting delimiters, and array brackets
//! protect commas. An ordinary `'...'` string ends at the first `'` that
//! is not doubled, and a backslash inside it is an ordinary character (the
//! `standard_conforming_strings = on` reading of PostgreSQL's `scan.l`).
//! That single reading is exact under either session setting, because
//! PostgreSQL 14-17's deparser (`ruleutils.c` `simple_quote_literal`, with
//! `SQL_STR_DOUBLE` in `c.h`) renders every constant with each `'` doubled
//! and, under `standard_conforming_strings = off`, each `\` doubled as
//! well: a backslash-escape reading of the `off` text and the standard
//! reading of the same text find the same token boundaries, so the session
//! setting, which this reader cannot see, never has to be guessed. An
//! `E'...'` string keeps its backslash escapes. Malformed input (an
//! unterminated quote or comment, mismatched delimiters) is never
//! partially decomposed.

/// Visits only unquoted punctuation. Byte scanning is safe here: all
/// delimiters are ASCII, so every returned offset is a UTF-8 boundary.
struct SqlScanner<'a> {
    bytes: &'a [u8],
    offset: usize,
}

fn identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn identifier_continue(byte: u8) -> bool {
    identifier_start(byte) || byte.is_ascii_digit() || byte == b'$'
}

impl<'a> SqlScanner<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            offset: 0,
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
                self.quoted(b'\'', false)?;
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
/// nested parentheses and brackets along the way, and returns at that
/// offset without reading anything after it. Returns `None` if a
/// quote/comment is unterminated, a `)` or `]` does not match its opener,
/// or the input ends with an opener still open. These cases never happen
/// against well-formed PostgreSQL deparser output (every `(` the deparser
/// emits is always eventually balanced) -- callers still handle `None`
/// explicitly rather than assuming it, per this codebase's "verify live,
/// do not assume an unverified invariant" discipline
/// (`schemas::to_schema_names`'s own doc has the precedent this follows).
fn matching_close_paren(rest: &str) -> Option<usize> {
    let mut delimiters = vec![b'('];
    let mut scanner = SqlScanner::new(rest);
    loop {
        let (offset, byte) = match scanner.next() {
            Ok(Some(punctuation)) => punctuation,
            Ok(None) | Err(()) => return None,
        };
        match byte {
            b'(' | b'[' => delimiters.push(byte),
            b')' | b']' => {
                let expected = if byte == b')' { b'(' } else { b'[' };
                if delimiters.pop() != Some(expected) {
                    return None;
                }
                if delimiters.is_empty() {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
}

/// Strips `prefix` (which must end in `(`) from the front of `text`, then
/// returns the substring up to -- but not including -- the `)` that
/// balances that opening paren. Any text after that closing paren (a
/// trailing `NOT VALID`, a trigger's `EXECUTE FUNCTION ...` arguments;
/// module docs above) is not read and not returned. Returns `None` when
/// `text` does not start with `prefix` at all, or when the scan never
/// finds a balancing close paren (module docs above: never observed live,
/// but not assumed).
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
/// i.e. outside parentheses, brackets, quotes, and comments -- or
/// `Err(())` on malformed input (an unterminated quote or comment,
/// mismatched or unclosed delimiters, an empty field between commas).
fn try_split_top_level_commas(text: &str) -> Result<Vec<String>, ()> {
    let mut parts = Vec::new();
    let mut delimiters = Vec::new();
    let mut scanner = SqlScanner::new(text);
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

/// Splits `text` on every top-level comma -- one at nesting depth zero,
/// i.e. outside parentheses, brackets, quotes, and comments -- trimming
/// surrounding whitespace from each resulting part. An empty or
/// whitespace-only `text` yields no parts at all (an empty partition-key
/// list is not a shape `pg_get_partkeydef` ever produces, since
/// `PARTITION BY` always names at least one column or expression, but this
/// function makes no assumption about that either way). Malformed input
/// yields one unsplit, trimmed part.
pub fn split_top_level_commas(text: &str) -> Vec<String> {
    try_split_top_level_commas(text).unwrap_or_else(|()| vec![text.trim().to_string()])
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

    // Every deparser text below was captured from disposable `postgres:14`
    // and `postgres:17` containers under the default
    // `standard_conforming_strings = on`, with
    // `psql -c "SELECT pg_get_constraintdef(oid, true) FROM pg_constraint ..."`,
    // `pg_get_partkeydef(oid)` and `pg_get_triggerdef(oid, true)`; both majors
    // render each text byte for byte alike.
    #[test]
    fn standard_conforming_deparser_output_is_extracted() {
        let position = r"POSITION(('\'::text) IN (name)) = 0 AND name !~~ '%--%'::text";
        for suffix in ["", " NOT VALID", " NO INHERIT"] {
            assert_eq!(
                unwrap_after_prefix(&format!("CHECK ({position}){suffix}"), "CHECK ("),
                Some(position.to_string()),
                "suffix: {suffix:?}"
            );
        }
        for expression in [
            r"strpos(VALUE, '\'::text) = 0 AND VALUE <> '--'::text",
            r"path ~~ '%\'::text AND note !~~ '%--%'::text",
        ] {
            assert_eq!(
                unwrap_after_prefix(&format!("CHECK ({expression})"), "CHECK ("),
                Some(expression.to_string()),
                "expression: {expression}"
            );
        }
        for (definition, prefix, parts) in [
            (
                r"RANGE (replace(a, '\'::text, '/'::text), ((b || '--'::text)))",
                "RANGE (",
                vec![r"replace(a, '\'::text, '/'::text)", "((b || '--'::text))"],
            ),
            (
                r"RANGE (((a || '\'::text)), b, ((b || '-- x'::text)))",
                "RANGE (",
                vec![r"((a || '\'::text))", "b", "((b || '-- x'::text))"],
            ),
            (
                r"HASH (((a <> '\'::text)), ((b <> '--'::text)))",
                "HASH (",
                vec![r"((a <> '\'::text))", "((b <> '--'::text))"],
            ),
            (
                r"RANGE (((a || '\'::text)), ((b || '--'::text)), a)",
                "RANGE (",
                vec![r"((a || '\'::text))", "((b || '--'::text))", "a"],
            ),
        ] {
            let inner = unwrap_after_prefix(definition, prefix)
                .unwrap_or_else(|| panic!("the key clause must unwrap: {definition}"));
            assert_eq!(split_top_level_commas(&inner), parts, "key: {definition}");
        }
    }

    #[test]
    fn balanced_brackets_inside_a_check_are_extracted_under_both_settings() {
        // Captured live on `postgres:16` from
        // `pg_get_constraintdef(oid, true)` of
        // `CHECK (name = ANY (ARRAY['\', '--', 'x)'])) NOT VALID`: the first
        // text under `standard_conforming_strings = on`, the second under
        // `off`.
        for expression in [
            r"name = ANY (ARRAY['\'::text, '--'::text, 'x)'::text])",
            r"name = ANY (ARRAY['\\'::text, '--'::text, 'x)'::text])",
        ] {
            assert_eq!(
                unwrap_after_prefix(&format!("CHECK ({expression}) NOT VALID"), "CHECK ("),
                Some(expression.to_string()),
                "expression: {expression}"
            );
        }
    }

    /// Port of PostgreSQL's `simple_quote_literal` (`ruleutils.c`): every
    /// `'` is doubled, and every `\` too when `standard_conforming_strings`
    /// is off (`SQL_STR_DOUBLE` in `c.h`).
    fn render_literal(content: &str, standard_conforming_strings: bool) -> String {
        let mut rendered = String::from("'");
        for ch in content.chars() {
            if ch == '\'' || (ch == '\\' && !standard_conforming_strings) {
                rendered.push(ch);
            }
            rendered.push(ch);
        }
        rendered.push('\'');
        rendered
    }

    #[test]
    fn session_setting_independent_rendering_is_read_exactly() {
        const ALPHABET: [char; 12] = ['a', '\\', '\'', '-', '(', ')', ',', ' ', '$', '"', '/', '*'];
        const HAZARDS: [&str; 7] = ["--", "/*", ")", ",", "'", "\\", "a"];

        let mut contents = vec![String::new()];
        let mut frontier = vec![String::new()];
        for _ in 0..3 {
            frontier = frontier
                .iter()
                .flat_map(|prefix| ALPHABET.iter().map(move |ch| format!("{prefix}{ch}")))
                .collect();
            contents.extend(frontier.iter().cloned());
        }
        assert_eq!(contents.len(), 1885);

        let mut scans = 0usize;
        for content in &contents {
            for hazard in HAZARDS {
                for (first, second) in [(content.as_str(), hazard), (hazard, content.as_str())] {
                    for standard_conforming_strings in [true, false] {
                        let l1 = render_literal(first, standard_conforming_strings);
                        let l2 = render_literal(second, standard_conforming_strings);
                        let context =
                            format!("{first:?} / {second:?} / scs={standard_conforming_strings}");

                        let check_inner = format!("x <> {l1}::text AND y <> {l2}::text");
                        assert_eq!(
                            unwrap_after_prefix(
                                &format!("CHECK ({check_inner}) NOT VALID"),
                                "CHECK ("
                            ),
                            Some(check_inner),
                            "check: {context}"
                        );

                        assert_eq!(
                            split_top_level_commas(&format!("{l1}, {l2}")),
                            vec![l1.clone(), l2.clone()],
                            "key list: {context}"
                        );

                        let when_inner = format!("new.a <> {l1}::text");
                        let trigger = format!(
                            "CREATE TRIGGER t AFTER INSERT ON s.t FOR EACH ROW WHEN ({when_inner}) \
                             EXECUTE FUNCTION s.f({l2})"
                        );
                        let start = trigger
                            .find(" WHEN (")
                            .expect("the template carries a WHEN clause");
                        assert_eq!(
                            unwrap_after_prefix(&trigger[start + 1..], "WHEN ("),
                            Some(when_inner),
                            "trigger: {context}"
                        );
                        scans += 3;
                    }
                }
            }
        }
        assert_eq!(scans, 1885 * 7 * 2 * 2 * 3);
    }

    #[test]
    fn backslash_doubled_regular_strings_keep_check_delimiters_quoted() {
        // The `standard_conforming_strings = off` rendering of the literal
        // content `it\'s ), (` doubles the backslash and the quote.
        let expression = r"value <> 'it\\''s ), ('::text";
        let clause = format!("CHECK ({expression}) NOT VALID");

        assert_eq!(
            unwrap_after_prefix(&clause, "CHECK ("),
            Some(expression.to_string())
        );
    }

    #[test]
    fn backslash_doubled_regular_strings_keep_top_level_commas_quoted() {
        // The `off` rendering of the literal content `it\',still_first`.
        assert_eq!(
            split_top_level_commas(r"first, 'it\\'',still_first', next"),
            vec!["first", r"'it\\'',still_first'", "next"]
        );
    }

    #[test]
    fn standard_regular_strings_do_not_treat_backslashes_as_escapes() {
        assert_eq!(split_top_level_commas(r"'\', next"), vec![r"'\'", "next"]);
    }

    #[test]
    fn a_trailing_backslash_ends_a_regular_string_and_a_later_quote_opens_another() {
        assert_eq!(
            split_top_level_commas(r"'\', x, \'a'"),
            vec![r"'\'", "x", r"\'a'"]
        );
    }

    #[test]
    fn unbalanced_keys_are_preserved_without_partial_splitting() {
        for keys in ["a, ARRAY[1, 2)", "a, f(b"] {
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
    fn text_after_the_balancing_paren_is_not_read() {
        for tail in [
            " NOT VALID",
            " EXECUTE FUNCTION f('unterminated",
            " -- (",
            " /* (",
            " $tag$ (",
            " )",
            " ]",
        ] {
            assert_eq!(
                unwrap_after_prefix(&format!("CHECK (a > 0){tail}"), "CHECK ("),
                Some("a > 0".to_string()),
                "tail: {tail:?}"
            );
        }
    }

    #[test]
    fn mismatched_closers_are_not_extracted_or_partially_split() {
        for clause in ["CHECK (f(1] x)", "CHECK (a[1) ]", "CHECK (a[1]] x)"] {
            assert_eq!(unwrap_after_prefix(clause, "CHECK ("), None, "{clause}");
        }
        for keys in ["f(1], b", "a[1), b", "a[1]], b"] {
            assert_eq!(
                split_top_level_commas(keys),
                vec![keys.to_string()],
                "{keys}"
            );
        }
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
