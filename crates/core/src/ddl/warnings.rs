//! The warnings channel (`specs/ddl-generation/tasks.md` task 16; C3
//! Warnings Assembler): [`assemble`] puts a generation's script together
//! with every [`Warning`] it carries, and [`GenerationResult::saved_file`]
//! writes the script under its warnings as a comment header.

use super::change::{ChangeSet, Warning};
use super::emit::{caveats, emit};
use crate::model::{Extension, SchemaModel};

/// A generation's script and the structured warnings that go with it (C4
/// `GenerationResult`; spec.md, Warnings channel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationResult {
    script: String,
    warnings: Vec<Warning>,
}

impl GenerationResult {
    /// The script as [`emit`](fn@super::emit) writes it, the text the
    /// viewer displays.
    pub fn script(&self) -> &str {
        &self.script
    }

    /// Every warning, in [`assemble`]'s order.
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// Whether the script holds no statement: the empty script spec.md
    /// asks to be clearly labelled, whatever its warnings.
    pub fn is_empty(&self) -> bool {
        self.script.is_empty()
    }

    /// The saved file: a comment header, then the script byte for byte
    /// (spec.md, Script presentation: "byte-identical to the displayed
    /// script (plus the warning-comment header)").
    ///
    /// The domain core holds no user-visible text (`specs/i18n/spec.md`,
    /// Core error mapping), so the caller gives it: `empty_label`, the label
    /// of an empty script, and `message`, each warning's message. The core
    /// owns the format: the label when the script is empty, then each
    /// warning's message in order, each line of text a SQL line comment
    /// `-- line` (`--` alone for a blank line), a line ending at a line
    /// feed, a carriage return, or the two in that order, since either ends
    /// a SQL line comment; then,
    /// when the header holds a line and the script a statement, one blank
    /// line. With no warning and a script, the file is the script alone;
    /// an empty script with no warning is still labelled.
    pub fn saved_file(&self, empty_label: &str, message: impl Fn(&Warning) -> String) -> String {
        let mut header = String::new();
        if self.is_empty() {
            comment_lines(&mut header, empty_label);
        }
        for warning in &self.warnings {
            comment_lines(&mut header, &message(warning));
        }
        if !header.is_empty() && !self.is_empty() {
            header.push('\n');
        }
        header + &self.script
    }
}

/// Appends `text` to `header` as SQL line comments, one per line of text.
fn comment_lines(header: &mut String, text: &str) {
    for line in text.split("\r\n").flat_map(|line| line.split(['\n', '\r'])) {
        if line.is_empty() {
            header.push_str("--\n");
        } else {
            header.push_str("-- ");
            header.push_str(line);
            header.push('\n');
        }
    }
}

/// The result of a generation: the script of `changes`, the
/// [`order`](fn@super::order)ed change set from `base_schemas` and
/// `base_extensions` to `target_schemas` and `target_extensions`, as
/// [`emit`](fn@super::emit) writes it, with its warnings: the diff's own
/// ([`ChangeSet::warnings`]), then `notices`, the
/// [`super::filter_selection`](fn@super::filter_selection) notices of a
/// scoped generation (none for a whole-model or diff script), then the
/// script's own caveats. Precondition, as for [`emit`](fn@super::emit):
/// every change is one the diff of these models produced.
pub fn assemble(
    changes: &ChangeSet,
    notices: Vec<Warning>,
    base_schemas: &[SchemaModel],
    base_extensions: &[Extension],
    target_schemas: &[SchemaModel],
    target_extensions: &[Extension],
) -> GenerationResult {
    let script = emit(
        changes,
        base_schemas,
        base_extensions,
        target_schemas,
        target_extensions,
    );
    let mut warnings = changes.warnings().to_vec();
    warnings.extend(notices);
    warnings.extend(caveats(
        changes,
        base_schemas,
        base_extensions,
        target_schemas,
        target_extensions,
    ));
    GenerationResult { script, warnings }
}
