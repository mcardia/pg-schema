//! The i18n completeness gate (task 5 of `specs/i18n/tasks.md`): extracts
//! every message key statically referenced from this crate's QML and Rust
//! UI code, and asserts each one exists in the shipped English baseline
//! catalog (`docs/reference/translations.md`: "an automated gate verifies
//! every referenced key exists in the English catalog"). This is the
//! mechanized half of spec.md's acceptance criteria 8/9 and plan.md's
//! "completeness gate": "a test that extracts every key referenced in QML
//! and Rust UI code and asserts each exists in the English catalog — a
//! missing key fails CI." `docs/standards/CI.md` gate 4 runs this test
//! from the moment this feature lands.
//!
//! An integration test (`crates/ui/tests/`, per docs/standards/TESTING.md:
//! "Integration tests live in `tests/` of the owning crate") rather than a
//! `#[cfg(test)]` unit module colocated with any one i18n submodule: this
//! test's subject is the whole crate's source tree (`src/` and `qml/`), not
//! one module's own behavior.
//!
//! ## What today's true, minimal state is
//!
//! At the time this gate was first wired (task 5), nothing in
//! `crates/ui/src` or `crates/ui/qml` called the bridge's `tr(key)`
//! invokable (task 6, not yet built) or `Resolver::resolve` (task 4,
//! already in tree, but with zero production call sites — only its own
//! unit tests exercised it) with a real message key.
//! [`every_referenced_key_exists_in_the_english_baseline_catalog`] passed
//! *then* because [`rust_referenced_keys`] and [`qml_referenced_keys`] both
//! returned an empty set — there was nothing yet to check against a
//! baseline that did not exist yet either (task 11 not landed). This was a
//! true, honest green, not a gate that had been disabled or special-cased
//! for "not implemented yet" — [`missing_keys`] is deliberately vacuous
//! when nothing is referenced (see its own doc), which is what made that
//! honesty possible.
//!
//! **Since task 8**, this is no longer the vacuous case: the error mapper
//! (`crate::i18n::error_mapping`) contributes a third, always-non-empty
//! source into `referenced` (see the "Forward obligations" section's Task 8
//! entry below), and task 8 also seeded `resources/i18n/en.ftl` — this gate
//! reads a real, present baseline file today, not a not-yet-existing one.
//! [`missing_keys`]'s vacuous-empty-set path remains reachable only in a
//! hypothetical build with the error mapper removed; it is exercised
//! directly by this file's own unit tests below, not by the crate's real
//! tree. As tasks 6 and 10 land further real `tr(...)`/`resolve(...)` call
//! sites, this same test keeps enforcing them automatically — no rewiring
//! required.
//!
//! ## Extraction mechanism and its static reach
//!
//! Two independent scanners, one per source language, both looking for the
//! exact calling conventions plan.md itself names:
//!
//! - **Rust UI code** (`crates/ui/src/**/*.rs`, [`rust_referenced_keys`]):
//!   parses each file with `syn` and walks its AST (`syn::visit::Visit`,
//!   [`KeyCollector`]) for method-call expressions named `resolve` (the
//!   [`super::i18n::resolver::Resolver::resolve`]-shaped convention:
//!   `receiver.resolve(registry, active_identifier, key, args)` — the key
//!   is argument index 2) or `tr` (in case a future task exposes a
//!   Rust-side `tr`-named convenience wrapping `resolve` the same way the
//!   QML-facing bridge invokable is named — the key is argument index 0).
//!   Only a call whose key-position argument is a plain string literal
//!   (`Expr::Lit`/`Lit::Str`) is recorded; a computed key
//!   (`format!(...)`, a `const`, a variable, string concatenation) is
//!   silently skipped — exactly `docs/reference/translations.md`'s "outside
//!   the gate's static reach" case, reachable in practice only for a key
//!   assembled outside what static extraction can see. This is an
//!   AST-based scan, not a text search: prose that merely mentions
//!   "resolve" or "tr" in a doc comment or string literal is structurally
//!   invisible to it, since comments and non-call string literals never
//!   parse as an `ExprMethodCall` in the first place. A further, undisclosed
//!   gap the cascade review surfaced (latent, no live occurrence today):
//!   [`rust_referenced_keys`]'s module-tree walker only inspects each
//!   visited file's *top-level* items to find file-based child modules to
//!   enqueue next; [`KeyCollector`]'s AST walk still reaches every call
//!   inside an *inline* `mod name { ... }` block in that same file, but a
//!   file-based grandchild declared *inside* that inline block (`mod outer
//!   { mod inner; }`, where `inner.rs` holds the real call) is never
//!   enqueued at all, so its key references go completely unseen — a
//!   silent-miss, same direction as every other gap in this section.
//!   Verified against today's tree: every file-based `mod name;` in this
//!   crate is a top-level item (`lib.rs`, `i18n/mod.rs`); the only inline
//!   `mod { ... }` blocks are the `cxx-qt` bridge modules, one `mod role`
//!   in `definitions_model.rs`, and `#[cfg(test)]` test modules, and none
//!   of those contains a file-based `mod` declaration.
//!
//! - **QML** (`crates/ui/qml/*.qml`, [`qml_referenced_keys`]): QML has no
//!   Rust-ecosystem parser available here, so this is a small,
//!   purpose-built lexical scanner ([`extract_tr_calls`]), not a full QML
//!   parser. It looks for the literal token sequence `tr(` preceded by a
//!   non-identifier character (or start of file) — so `attr(`, `Str(`, or
//!   any other identifier merely ending in "tr" never matches — then reads
//!   a single- or double-quoted string as the call's first argument. A call
//!   whose first argument is not immediately a quote (an interpolated JS
//!   template, a variable, a ternary) is skipped the same way the Rust
//!   scanner skips a computed key. Known, accepted imprecision (unlike the
//!   Rust scanner, this one is not AST-based): a `tr(` token sequence
//!   coincidentally appearing inside a QML string literal or `//`/`/* */`
//!   comment would be misread as a real call. [`qml_referenced_keys`] is
//!   also non-recursive, an undisclosed gap the cascade review surfaced
//!   (latent, no live occurrence today): it lists `crates/ui/qml/` itself
//!   and never descends into a subdirectory, so a `.qml` file placed in a
//!   subdirectory of `qml/` would be invisible to it — a silent-miss, same
//!   direction as every other gap in this section. Verified against
//!   today's tree: every `.qml` file in this crate sits flat, directly
//!   under `qml/`; no subdirectory exists. Given every `.qml` file directly
//!   under `crates/ui/qml/` (not "every `.qml` file in this crate" in any
//!   deeper, recursive sense) references zero keys today (verified: this
//!   gate's own green run is the proof), all of the above are documented,
//!   accepted risks rather than blocking concerns — a future false positive
//!   here only ever forces a real catalog key to exist, never silently
//!   hides a missing one; the two silent-miss gaps above (inline-module
//!   grandchild files on the Rust side, subdirectory `.qml` files here) are
//!   the ones that would actually hide a missing key, and are accepted for
//!   the same KISS/YAGNI reasoning as every other gap in this section,
//!   given they are unreached by anything in the tree today.
//!
//! Both scanners deliberately exclude test code: [`rust_referenced_keys`]
//! walks the module tree starting at `lib.rs` and never descends into an
//! item carrying `#[cfg(test)]` ([`is_cfg_test`]), which is this crate's
//! exclusive test-module convention (`grep -rn "#\[cfg(test)\]"
//! crates/ui/src` — always immediately followed by `mod tests { ... }` or,
//! for `test_support.rs`, a `mod test_support;` declaration in `lib.rs`).
//! Without this exclusion, [`resolver.rs`](../src/i18n/resolver.rs)'s own
//! unit tests (fixture keys like `"greeting"`, `"ghost-key"`, `"items"`,
//! none of which are real catalog keys) would be misread as real
//! references, breaking this gate's true-today green state. There is no
//! equivalent "test QML" concept to exclude on the QML side.
//!
//! ## Where the English baseline is read from (task 11's plug-in point)
//!
//! [`ENGLISH_BASELINE_RELATIVE_PATH`] fixes the canonical location, relative
//! to this crate's root, that task 11 (specs/i18n/tasks.md: "Resources:
//! English baseline catalog") must ship its `en.ftl` source at:
//! `resources/i18n/en.ftl`. `docs/reference/translations.md` deliberately
//! leaves "the exact resource path inside `crates/ui`'s source tree" as "an
//! implementation detail owned by the catalog-registry and resources
//! tasks" — this is that detail, decided here so this gate has a concrete
//! file to read starting now, before task 11 exists. Task 11's own
//! embedding mechanism (e.g. `include_str!` for compiling the catalog into
//! the binary, per `catalog.rs`'s module doc) is free to read the exact
//! same file at the exact same path for its own, separate purpose — nothing
//! about this gate constrains *how* task 11 embeds the catalog into the
//! shipped binary, only *where* its source file lives on disk, so task 11
//! plugs in without rewiring this test. If a later task genuinely needs a
//! different path, update [`ENGLISH_BASELINE_RELATIVE_PATH`] in that same
//! task's commit.
//!
//! [`missing_keys`] treats "at least one key is referenced, but no file
//! exists at that path" as a hard failure (not a vacuous pass) — the
//! documented, deliberate design choice: a real reference with nothing to
//! check it against is exactly the invariant this gate exists to enforce,
//! not a reason to stay quiet.
//!
//! ## Forward obligations (read this before landing tasks 6, 8, 10, or 11)
//!
//! - **Task 6** (bridge `tr(key)`/`tr(key, args)` invokables): as long as
//!   QML calls the singleton literally as `<expr>.tr("some-key")` — exactly
//!   plan.md's own stated convention — this gate sees it with no changes
//!   here. Do not assemble the key from a JS expression at the call site
//!   (e.g. `tr(baseKey + suffix)`); that becomes invisible to this gate's
//!   static reach (see above).
//! - **Task 8** (error-code → message-key mapper, landed): the mapper
//!   (`crate::i18n::error_mapping`) is shaped exactly as the pure lookup
//!   function this note anticipated — every key returns through a
//!   variable, invisible to the two literal-scanning extractors above.
//!   Task 8 took this note's "accept revisiting this file's extraction
//!   pattern" branch:
//!   [`every_referenced_key_exists_in_the_english_baseline_catalog`] now
//!   folds a third source into `referenced` — `error_mapping::all_message_keys()`,
//!   an exhaustive enumeration (compile-checked per variant via
//!   `error_mapping`'s own per-type `match` blocks; see that module's own
//!   doc for exactly what is, and is not, compiler-enforced) rather than a
//!   literal call site. No change was needed to
//!   [`rust_referenced_keys`]/[`qml_referenced_keys`] themselves.
//! - **Task 10** (migrate connection-management QML/dialogs to catalog
//!   keys, landed): the same literal-argument rule above applied to every
//!   call site it introduced, in both QML (a shared `function tr(key,
//!   args)` wrapper in `ConnectionEditorForm.qml`/`ConnectPasswordDialog.qml`
//!   — see `crate::i18n_bridge`'s own module doc, "QML calling convention",
//!   for why that wrapper's declaration line is itself invisible to
//!   [`extract_tr_calls`]) and Rust (`crates/ui/src/{definitions_model,
//!   connection_manager}.rs` route every mutation/connection-failure/lookup
//!   rejection through the *key* the error mapper already assigns —
//!   `error_mapping::connection_definition_message_key`/
//!   `definitions_message_key`/`connection_failure_message_key`/
//!   `definition_store_message_key` — never a hand-built string; the key
//!   travels to QML through a `qproperty`/signal argument and is resolved
//!   there via `translationBridge.tr(...)`, which is what the two
//!   `Rust-side extraction functions above never see: every one of these
//!   sites is a variable-key lookup on the QML side, already covered by
//!   `error_mapping::all_message_keys()`'s enumeration, exactly like task
//!   8's own gate-coverage mechanism). **`error-generic` stays unreached by
//!   task 10**: every core error type task 10's surfaces can produce
//!   (`ConnectionDefinitionError`, `DefinitionsError`, `ConnectionFailure`,
//!   `DefinitionStoreError`) is exhaustively matched by its own per-type
//!   mapper function, so no call site in this task ever calls
//!   `generic_error_message_key` — the "whoever first renders
//!   `error-generic` must pass a `code` `FluentArgs` argument" obligation
//!   (recorded at task 8's landing, commit 97b1e72) is judged, not closed,
//!   by task 10: it stays open for whichever future surface first threads
//!   an untyped/string error code (not one of the four enums above) into
//!   the UI. The unthrottled `tracing::error!` in
//!   `generic_error_message_key` is judged the same way: still unreached in
//!   production by task 10's own call sites, so still not a live throttling
//!   concern this task's own stateful code introduces.
//! - **Task 11** (resources: baseline catalog): ship `en.ftl`'s source at
//!   `crates/ui/resources/i18n/en.ftl` (see above).
//!
//! ## A sequencing note for cascade review
//!
//! `specs/i18n/tasks.md` orders task 8 (error mapper) *before* task 11 (the
//! task originally expected to ship the baseline catalog this gate reads).
//! This note originally flagged an intended red window between those two
//! tasks' commits, once task 8 landed a real key-referencing call site with
//! no baseline yet to check it against. Task 8 closed that window instead
//! of leaving it open, per its own binding cascade obligation (recorded in
//! commits 6bf897b and a0808dd): it seeds `resources/i18n/en.ftl` with
//! `catalog-language-name` plus exactly the `error-*` keys (and the
//! `error-generic` fallback key) `error_mapping::all_message_keys()`
//! references — nothing more — so this gate stays green through task 8's
//! own landing. Task 11 still owns growing that same file into the full
//! English baseline (every `settings-`/`connection-`/... UI-surface key
//! task 10's migration and this crate's other surfaces will reference); it
//! inherits an already-present, already-valid file rather than an empty
//! one.

use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use syn::visit::Visit;
use syn::{Attribute, Expr, ExprLit, ExprMethodCall, File, Item, ItemFn, ItemMod, Lit};
use ui::i18n::catalog::{CatalogBundle, CatalogRegistry, ShippedCatalogSource};
use ui::i18n::error_mapping;
use ui::import_wizard_state;
use ui::workspace_model_state;

/// Canonical, relative-to-crate-root location of the shipped English
/// baseline catalog's `.ftl` source. See the module documentation's
/// "Where the English baseline is read from" section for the rationale and
/// task 11's obligation to land its file exactly here.
const ENGLISH_BASELINE_RELATIVE_PATH: &str = "resources/i18n/en.ftl";

/// The gate itself: every key referenced anywhere in this crate's `src/`
/// (production Rust, per [`rust_referenced_keys`]'s test exclusion) or
/// `qml/` must exist in the shipped English baseline catalog.
#[test]
fn every_referenced_key_exists_in_the_english_baseline_catalog() {
    let ui_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut referenced = rust_referenced_keys(&ui_root.join("src"));
    referenced.extend(qml_referenced_keys(&ui_root.join("qml")));
    // Task 8's error mapper returns every key through a variable, invisible
    // to the two literal-scanning extractors above — see this file's own
    // "Task 8" forward-obligation note and `error_mapping`'s own module doc
    // ("Gate coverage") for why this exhaustive enumeration is the chosen
    // option (a) plug-in point instead.
    referenced.extend(error_mapping::all_message_keys().map(str::to_string));
    // Reverse-engineering task 21's import wizard: `ImportWizard.qml`
    // resolves its current-phase label via `root.tr(root.currentPhaseKey)`
    // — a computed key sourced from a Rust signal argument
    // (`crate::import_wizard_state::extraction_phase_message_key`), the
    // exact same "returns a key through a variable" shape task 8's error
    // mapper already established this gate's own enumeration plug-in point
    // for. `import_wizard_state::all_phase_message_keys` is that same
    // option (a), applied to this module's own small, pure enumeration.
    referenced.extend(import_wizard_state::all_phase_message_keys().map(str::to_string));
    // Reverse-engineering task 22's entity tree: `SchemaWorkspace.qml`
    // resolves each group header's label via
    // `root.tr(treeDelegateRoot.model.groupKey)` — a computed key sourced
    // from a Rust bridge role value
    // (`crate::workspace_model_state::group_message_key`), the identical
    // "returns a key through a variable" shape task 8's/task 21's own gate
    // enumeration plug-in points already established.
    referenced.extend(workspace_model_state::all_group_message_keys().map(str::to_string));

    let baseline_path = ui_root.join(ENGLISH_BASELINE_RELATIVE_PATH);
    match missing_keys(&referenced, &baseline_path) {
        Ok(missing) => assert!(
            missing.is_empty(),
            "i18n completeness gate: key(s) referenced in QML/Rust UI code are missing from \
             the English baseline catalog ({}): {missing:?}",
            baseline_path.display(),
        ),
        Err(reason) => panic!("i18n completeness gate: {reason}"),
    }
}

/// Checks `referenced` against the English baseline catalog read from
/// `baseline_path`, returning the subset that is missing.
///
/// Deliberately vacuous when `referenced` is empty: with nothing to check,
/// a missing or invalid baseline file is not itself a failure — this is
/// what keeps [`every_referenced_key_exists_in_the_english_baseline_catalog`]
/// truthfully green before any of tasks 6/8/10 land a real call site and
/// before task 11 ships the baseline (see the module documentation).
/// Once `referenced` is non-empty, a missing or invalid baseline file *is*
/// a failure (`Err`), by design: a real reference with nothing to check it
/// against is exactly the invariant this gate exists to enforce.
fn missing_keys<'a>(
    referenced: &'a BTreeSet<String>,
    baseline_path: &Path,
) -> Result<Vec<&'a str>, String> {
    if referenced.is_empty() {
        return Ok(Vec::new());
    }
    let source = fs::read_to_string(baseline_path).map_err(|error| {
        format!(
            "{} key(s) are referenced but the English baseline catalog is missing at {} \
             ({error}); ship it (task 11 of specs/i18n/tasks.md) before landing key references",
            referenced.len(),
            baseline_path.display(),
        )
    })?;
    let registry = CatalogRegistry::discover(
        &[ShippedCatalogSource {
            identifier: "en".to_string(),
            source,
        }],
        None,
    );
    let catalog = registry.catalog("en").ok_or_else(|| {
        format!(
            "the English baseline catalog at {} failed validation: {:?}",
            baseline_path.display(),
            registry.issues(),
        )
    })?;
    Ok(referenced
        .iter()
        .filter(|key| !key_exists_in_bundle(catalog.bundle(), key))
        .map(String::as_str)
        .collect())
}

/// Whether `key` resolves to something in `bundle` — a plain message value,
/// or, for a `message-id.attribute-id` key
/// (`docs/reference/translations.md`'s "Fluent attributes and terms"), that
/// specific attribute on that message.
fn key_exists_in_bundle(bundle: &CatalogBundle, key: &str) -> bool {
    match key.split_once('.') {
        Some((message_id, attribute)) => bundle
            .get_message(message_id)
            .and_then(|message| message.get_attribute(attribute))
            .is_some(),
        None => bundle
            .get_message(key)
            .and_then(|message| message.value())
            .is_some(),
    }
}

// ---------------------------------------------------------------------------
// Rust UI code extraction
// ---------------------------------------------------------------------------

/// Every literal key referenced from a `resolve(...)`/`tr(...)` call
/// anywhere in the production (non-`#[cfg(test)]`) Rust module tree rooted
/// at `src_dir/lib.rs`. See the module documentation's "Extraction
/// mechanism" section.
fn rust_referenced_keys(src_dir: &Path) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(src_dir.join("lib.rs"));

    while let Some(path) = queue.pop_front() {
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let parsed: File = syn::parse_file(&source)
            .unwrap_or_else(|error| panic!("cannot parse {}: {error}", path.display()));

        let mut collector = KeyCollector::default();
        collector.visit_file(&parsed);
        keys.extend(collector.keys);

        let module_dir = module_directory_for(&path);
        for item in &parsed.items {
            let Item::Mod(item_mod) = item else { continue };
            // `content.is_some()` is an inline `mod foo { ... }` -- no
            // separate file to enqueue; `KeyCollector` above already walked
            // its body as part of this same file's AST.
            if is_cfg_test(&item_mod.attrs) || item_mod.content.is_some() {
                continue;
            }
            if let Some(child) = resolve_module_file(&module_dir, &item_mod.ident.to_string()) {
                queue.push_back(child);
            }
        }
    }
    keys
}

/// The directory a `mod name;` declaration inside `file` resolves child
/// modules against, per rustc's own module-resolution rule: a `mod.rs`,
/// `lib.rs`, or `main.rs` resolves siblings from its own directory; any
/// other named file `foo.rs` resolves its own children from a `foo/`
/// subdirectory.
fn module_directory_for(file: &Path) -> PathBuf {
    let stem = file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let parent = file.parent().unwrap_or_else(|| Path::new("."));
    if matches!(stem, "mod" | "lib" | "main") {
        parent.to_path_buf()
    } else {
        parent.join(stem)
    }
}

/// Resolves a `mod name;` declaration to its file, trying the flat
/// `dir/name.rs` form before the nested `dir/name/mod.rs` form -- `None` if
/// neither exists (not expected for this crate's own valid source tree;
/// callers only reach this for a `mod` item that already compiled).
fn resolve_module_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let flat = dir.join(format!("{name}.rs"));
    if flat.is_file() {
        return Some(flat);
    }
    let nested = dir.join(name).join("mod.rs");
    nested.is_file().then_some(nested)
}

/// Whether any of `attrs` is exactly `#[cfg(test)]` (or a `cfg(...)` whose
/// argument tokens contain the bare identifier `test`, e.g.
/// `cfg(any(test, ...))`). A deliberately crude token-containment check,
/// not a full `cfg` predicate evaluator: this crate's only actual
/// convention is the plain `#[cfg(test)]` form (verified: every
/// `#[cfg(test)]` in `crates/ui/src` today is exactly that), so a form like
/// `cfg(not(test))` would be misread as test-only here -- an accepted,
/// documented imprecision, since this crate does not use that form.
fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| match &attr.meta {
        syn::Meta::List(list) if list.path.is_ident("cfg") => list
            .tokens
            .to_string()
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|token| token == "test"),
        _ => false,
    })
}

/// Walks a parsed file's AST for `resolve(...)`/`tr(...)` method-call
/// expressions, collecting the key-position argument whenever it is a
/// plain string literal. Skips `#[cfg(test)]`-attributed modules and
/// functions entirely (never descends into them), which is what keeps this
/// crate's own i18n unit-test fixture keys (`"greeting"`, `"ghost-key"`,
/// ...) out of the extracted set.
#[derive(Default)]
struct KeyCollector {
    keys: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for KeyCollector {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if is_cfg_test(&node.attrs) {
            return;
        }
        syn::visit::visit_item_mod(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if is_cfg_test(&node.attrs) {
            return;
        }
        syn::visit::visit_item_fn(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        // `Resolver::resolve(&self, registry, active_identifier, key,
        // args)` called as `receiver.resolve(registry, active, key, args)`
        // -- `key` is argument index 2 (the receiver is not itself an
        // argument). A Rust-side `tr`-named convenience, if one is ever
        // added, is assumed to mirror the QML bridge invokable's own
        // `tr(key)`/`tr(key, args)` shape -- `key` at index 0.
        let key_arg_index = match node.method.to_string().as_str() {
            "resolve" => Some(2),
            "tr" => Some(0),
            _ => None,
        };
        if let Some(index) = key_arg_index
            && let Some(Expr::Lit(ExprLit {
                lit: Lit::Str(literal),
                ..
            })) = node.args.iter().nth(index)
        {
            self.keys.insert(literal.value());
        }
        syn::visit::visit_expr_method_call(self, node);
    }
}

// ---------------------------------------------------------------------------
// QML extraction
// ---------------------------------------------------------------------------

/// Every literal key referenced from a `tr(...)` call in any `.qml` file
/// directly under `qml_dir`. See the module documentation's "Extraction
/// mechanism" section for this scanner's lexical (not AST-based) nature and
/// its accepted imprecision.
fn qml_referenced_keys(qml_dir: &Path) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let Ok(entries) = fs::read_dir(qml_dir) else {
        return keys;
    };
    for entry in entries {
        let path = entry
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", qml_dir.display()))
            .path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("qml") {
            continue;
        }
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        extract_tr_calls(&source, &mut keys);
    }
    keys
}

/// True for characters that can appear inside a plain identifier -- used to
/// enforce a word boundary immediately before a candidate `tr(` token
/// sequence, so `attr(` or `Str(` never match.
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Scans `source` for every `tr(` token sequence that starts a fresh
/// identifier (see [`is_ident_char`]) and reads a quoted string literal
/// immediately as its first argument, inserting each into `keys`. A `tr(`
/// call whose first argument is not immediately a quote (a variable, a
/// template expression) is silently skipped -- outside this scanner's
/// static reach, exactly like a computed key on the Rust side.
fn extract_tr_calls(source: &str, keys: &mut BTreeSet<String>) {
    let chars: Vec<char> = source.chars().collect();
    for idx in 0..chars.len() {
        if chars[idx..].starts_with(&['t', 'r', '(']) {
            let boundary_ok = idx == 0 || !is_ident_char(chars[idx - 1]);
            if boundary_ok && let Some(key) = read_first_quoted_argument(&chars, idx + 3) {
                keys.insert(key);
            }
        }
    }
}

/// Starting at `idx` (just past a call's opening `(`), skips whitespace and
/// reads a single- or double-quoted string literal if that is the first
/// non-whitespace thing found. Backslash escapes the next character
/// verbatim (adequate to avoid misreading an escaped quote as the closing
/// one; this scanner does not decode QML/Fluent escape sequences beyond
/// that). Returns `None` when the first token is not a quote, or the
/// string is unterminated.
fn read_first_quoted_argument(chars: &[char], mut idx: usize) -> Option<String> {
    while chars.get(idx).is_some_and(|c| c.is_whitespace()) {
        idx += 1;
    }
    let quote = *chars.get(idx)?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    idx += 1;
    let mut key = String::new();
    while let Some(&c) = chars.get(idx) {
        if c == '\\' {
            let next = *chars.get(idx + 1)?;
            key.push(next);
            idx += 2;
            continue;
        }
        if c == quote {
            return Some(key);
        }
        key.push(c);
        idx += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// Unit tests for the extraction and checking helpers above
// ---------------------------------------------------------------------------

#[test]
fn cfg_test_attribute_is_recognized_and_an_ordinary_attribute_is_not() {
    let file: File = syn::parse_str(
        "#[cfg(test)]\nmod tests {}\n#[cfg(feature = \"x\")]\nmod other {}\nmod plain {}\n",
    )
    .expect("parse");
    let mods: Vec<&ItemMod> = file
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Mod(item_mod) => Some(item_mod),
            _ => None,
        })
        .collect();

    assert!(is_cfg_test(&mods[0].attrs), "mod tests must be recognized");
    assert!(
        !is_cfg_test(&mods[1].attrs),
        "an unrelated cfg attribute must not be recognized"
    );
    assert!(
        !is_cfg_test(&mods[2].attrs),
        "a module with no attributes at all must not be recognized"
    );
}

#[test]
fn rust_extraction_finds_a_literal_resolve_key_in_production_code_but_ignores_cfg_test_fixtures() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("lib.rs"),
        r#"
        pub fn render(resolver: &Resolver) -> String {
            resolver.resolve(&registry, active, "settings-language-picker-label", None)
        }

        #[cfg(test)]
        mod tests {
            #[test]
            fn a_fixture_key_must_never_leak_into_the_gate() {
                let rendered = resolver.resolve(&registry, "de", "greeting", None);
                assert_eq!(rendered, "Hallo!");
            }
        }
        "#,
    )
    .expect("write lib.rs");

    let keys = rust_referenced_keys(dir.path());

    assert_eq!(
        keys,
        BTreeSet::from(["settings-language-picker-label".to_string()])
    );
}

#[test]
fn rust_extraction_follows_a_file_based_child_module_and_skips_a_cfg_test_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("lib.rs"),
        "pub mod feature;\n#[cfg(test)]\nmod test_support;\n",
    )
    .expect("write lib.rs");
    fs::write(
        dir.path().join("feature.rs"),
        r#"pub fn render() -> String { bridge.tr("connection-dialog-title") }"#,
    )
    .expect("write feature.rs");
    fs::write(
        dir.path().join("test_support.rs"),
        r#"pub(crate) fn fixture() -> String { bridge.tr("never-checked") }"#,
    )
    .expect("write test_support.rs");

    let keys = rust_referenced_keys(dir.path());

    assert_eq!(
        keys,
        BTreeSet::from(["connection-dialog-title".to_string()])
    );
}

#[test]
fn rust_extraction_ignores_a_dynamically_assembled_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("lib.rs"),
        r#"
        pub fn render(resolver: &Resolver, computed_key: &str) -> String {
            resolver.resolve(&registry, active, computed_key, None)
        }
        "#,
    )
    .expect("write lib.rs");

    let keys = rust_referenced_keys(dir.path());

    assert!(
        keys.is_empty(),
        "a variable key must stay outside the gate's static reach, not panic or false-match"
    );
}

#[test]
fn qml_extraction_finds_double_and_single_quoted_keys_and_ignores_a_word_boundary_false_positive() {
    let mut keys = BTreeSet::new();
    let source = r#"
        Text { text: bridge.tr("connection-dialog-title") }
        Text { text: bridge.tr('settings-language-picker-label') }
        // "attr(" and "Str(" must never be mistaken for a tr( call.
        function attr(value) { return value }
        property string s: Str("also not a call")
    "#;

    extract_tr_calls(source, &mut keys);

    assert_eq!(
        keys,
        BTreeSet::from([
            "connection-dialog-title".to_string(),
            "settings-language-picker-label".to_string(),
        ])
    );
}

#[test]
fn qml_extraction_ignores_a_call_whose_first_argument_is_not_a_literal() {
    let mut keys = BTreeSet::new();
    let source = r#"Text { text: bridge.tr(dynamicKey) }"#;

    extract_tr_calls(source, &mut keys);

    assert!(keys.is_empty());
}

#[test]
fn qml_extraction_reads_the_key_argument_before_an_interpolation_args_object() {
    let mut keys = BTreeSet::new();
    let source = r#"Text { text: bridge.tr("connection-count", { count: model.count }) }"#;

    extract_tr_calls(source, &mut keys);

    assert_eq!(keys, BTreeSet::from(["connection-count".to_string()]));
}

#[test]
fn key_exists_in_bundle_checks_plain_keys_and_fluent_attribute_keys() {
    let registry = CatalogRegistry::discover(
        &[ShippedCatalogSource {
            identifier: "en".to_string(),
            source: "catalog-language-name = English\n\
                     greeting = Hello!\n\
                     confirm-modal = Are you sure?\n    .confirm = Yes\n    .cancel = No\n"
                .to_string(),
        }],
        None,
    );
    let bundle = registry.catalog("en").expect("must register").bundle();

    assert!(key_exists_in_bundle(bundle, "greeting"));
    assert!(key_exists_in_bundle(bundle, "confirm-modal.confirm"));
    assert!(!key_exists_in_bundle(bundle, "confirm-modal.missing"));
    assert!(!key_exists_in_bundle(bundle, "never-defined"));
}

#[test]
fn missing_keys_is_vacuously_satisfied_when_nothing_is_referenced() {
    let referenced = BTreeSet::new();
    let nonexistent = Path::new("/no/such/baseline/en.ftl");

    let result = missing_keys(&referenced, nonexistent);

    assert_eq!(result, Ok(Vec::new()));
}

#[test]
fn missing_keys_fails_when_keys_are_referenced_but_no_baseline_file_exists() {
    let referenced = BTreeSet::from(["some-key".to_string()]);
    let nonexistent = Path::new("/no/such/baseline/en.ftl");

    let result = missing_keys(&referenced, nonexistent);

    assert!(
        result.is_err(),
        "a real reference with no baseline to check it against must fail, not pass vacuously"
    );
}

/// The red-phase demonstration at the unit level (see the module
/// documentation's forward obligations and the task's own red/green
/// evidence): a referenced key that is genuinely absent from a present,
/// valid baseline is reported as missing, not silently accepted.
#[test]
fn missing_keys_reports_a_referenced_key_absent_from_a_present_baseline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let baseline_path = dir.path().join("en.ftl");
    fs::write(
        &baseline_path,
        "catalog-language-name = English\ngreeting = Hello!\n",
    )
    .expect("write en.ftl");
    let referenced = BTreeSet::from(["greeting".to_string(), "never-shipped-key".to_string()]);

    let missing = missing_keys(&referenced, &baseline_path).expect("baseline is present");

    assert_eq!(missing, vec!["never-shipped-key"]);
}

#[test]
fn missing_keys_passes_when_every_referenced_key_exists_including_an_attribute_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let baseline_path = dir.path().join("en.ftl");
    fs::write(
        &baseline_path,
        "catalog-language-name = English\n\
         greeting = Hello!\n\
         confirm-modal = Are you sure?\n    .confirm = Yes\n",
    )
    .expect("write en.ftl");
    let referenced = BTreeSet::from(["greeting".to_string(), "confirm-modal.confirm".to_string()]);

    let missing = missing_keys(&referenced, &baseline_path).expect("baseline is present");

    assert!(missing.is_empty());
}

#[test]
fn missing_keys_fails_when_the_baseline_file_is_not_valid_fluent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let baseline_path = dir.path().join("en.ftl");
    fs::write(&baseline_path, "g@rb@ge = #\n").expect("write en.ftl");
    let referenced = BTreeSet::from(["some-key".to_string()]);

    let result = missing_keys(&referenced, &baseline_path);

    assert!(
        result.is_err(),
        "a baseline file that fails catalog validation must not be silently treated as complete"
    );
}
