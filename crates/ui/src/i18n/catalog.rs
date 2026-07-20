//! The catalog registry (task 2 of `specs/i18n/tasks.md`): discovers
//! shipped and drop-in Fluent (`.ftl`) catalogs, validates each against
//! `docs/reference/translations.md`'s three validation-failure modes, and
//! registers the survivors by language identifier. Built once, at startup
//! ([`CatalogRegistry::discover`] / [`CatalogRegistry::discover_from_xdg`]):
//! that document is explicit that "discovery runs once, at application
//! startup" — nothing here re-scans later.
//!
//! ADR-012 names `fluent-rs` as the mechanism; this module wraps
//! `fluent`'s [`FluentResource`]/[`CatalogBundle`] directly rather than
//! through any further indirection, per
//! `docs/reference/translations.md`'s own "no adapter indirection" for the
//! drop-in directory scan.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use fluent::FluentError;
use fluent::FluentResource;
use fluent::concurrent::FluentBundle;
use unic_langid::LanguageIdentifier;

/// The Fluent bundle type every registered [`Catalog`] wraps: the
/// thread-safe (`Send + Sync`) specialization over [`FluentResource`]
/// (`fluent::concurrent::FluentBundle`). Nothing in this task requires
/// concurrency, but choosing the concurrent specialization now costs
/// nothing and keeps the door open for a later task to share a [`Catalog`]
/// behind an `Arc` without revisiting this choice.
pub type CatalogBundle = FluentBundle<FluentResource>;

/// The reserved key every valid catalog must define
/// (`docs/reference/translations.md`'s Drop-in contract, item 3).
const LANGUAGE_NAME_KEY: &str = "catalog-language-name";

/// One shipped catalog's raw `.ftl` source, exactly as the resources task
/// (task 11 of `specs/i18n/tasks.md`) will feed one per embedded file
/// (e.g. via `include_str!`) and as this task's own unit tests feed from
/// literals. `docs/reference/translations.md` deliberately leaves the
/// embedding mechanism itself to that task ("an implementation detail
/// owned by the catalog-registry and resources tasks") — this struct is
/// the whole of what this task commits to: an identifier plus the source
/// text, nothing about how the text got embedded into the binary.
#[derive(Debug, Clone)]
pub struct ShippedCatalogSource {
    /// The language identifier this source is keyed by (e.g. `"en"`,
    /// `"pt-BR"`) — the same string a drop-in file's stem must match for
    /// `docs/reference/translations.md`'s override rule to apply.
    pub identifier: String,
    /// The catalog's full Fluent (`.ftl`) source text.
    pub source: String,
}

/// Every shipped catalog, embedded into the binary at compile time via
/// `include_str!` — the composition root's (`crates/app`, task 9 of
/// `specs/i18n/tasks.md`) source for [`CatalogRegistry::discover_from_xdg`].
/// `docs/reference/translations.md` leaves the embedding mechanism to "the
/// catalog-registry and resources tasks"; this is that mechanism, decided
/// here so task 9's live registry has a concrete source before task 11
/// exists (a sanctioned advance per that task's own recorded forward
/// obligation: "Shipped-catalog embedding: the `ShippedCatalogSource` DTO
/// was designed for `include_str!` feeding ... embedding `en.ftl` now via
/// `include_str!` is sanctioned; task 11 adds pt-BR and completes the
/// baseline"). Reads the exact same file
/// `crates/ui/tests/i18n_completeness_gate.rs`'s
/// `ENGLISH_BASELINE_RELATIVE_PATH` names as the gate's own baseline —
/// `resources/i18n/en.ftl`, relative to this crate's root — so growing that
/// one file (as task 11, and this task's own settings-picker keys, do)
/// grows what ships in the real binary too, with nothing else to keep in
/// sync.
///
/// Task 11 appends `pt-BR` here — this is the single append point
/// `resources/i18n/en.ftl`'s own module comment and
/// `docs/reference/translations.md`'s "Shipped catalogs" section both name
/// ("one `.ftl` file per shipped language: `en` ... and `pt-BR`"): a
/// complete, hand-translated reference catalog
/// (`resources/i18n/pt-BR.ftl`), covering every key `en.ftl` defines
/// (mechanically verified equal by this task's own red/green evidence — no
/// completeness gate at the catalog-content level is owed beyond English
/// itself, `docs/reference/translations.md`'s "Only the shipped English
/// catalog must be complete", but a *reference* translation earns full
/// coverage by construction rather than by contractual obligation).
pub fn shipped_catalogs() -> Vec<ShippedCatalogSource> {
    vec![
        ShippedCatalogSource {
            identifier: "en".to_string(),
            source: include_str!("../../resources/i18n/en.ftl").to_string(),
        },
        ShippedCatalogSource {
            identifier: "pt-BR".to_string(),
            source: include_str!("../../resources/i18n/pt-BR.ftl").to_string(),
        },
    ]
}

/// A successfully validated, registered catalog: its Fluent bundle plus
/// the identifier it is keyed by and the display name it declared for
/// itself. `docs/reference/translations.md`: catalogs are "shown by its
/// self-declared language name" — [`Catalog::display_name`] is exactly
/// that string, already resolved out of the `catalog-language-name` key,
/// so callers never need to look that key up themselves.
pub struct Catalog {
    identifier: String,
    display_name: String,
    bundle: CatalogBundle,
}

impl Catalog {
    /// The language identifier this catalog is registered under.
    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    /// The self-declared display name from this catalog's own
    /// `catalog-language-name` key.
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// The underlying Fluent bundle — every key besides
    /// `catalog-language-name` lives here, for a later task's resolver to
    /// look up.
    pub fn bundle(&self) -> &CatalogBundle {
        &self.bundle
    }
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `CatalogBundle` carries no `Debug` impl of its own — the
        // identifier and display name are what test failures and
        // diagnostics actually need to see.
        f.debug_struct("Catalog")
            .field("identifier", &self.identifier)
            .field("display_name", &self.display_name)
            .finish_non_exhaustive()
    }
}

/// Why a candidate catalog (shipped or drop-in) was excluded from the
/// registry — the three, and only three, validation-failure modes
/// `docs/reference/translations.md` fixes ("Validation on load
/// distinguishes three ways a candidate catalog fails").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogIssueKind {
    /// The file does not parse as Fluent. `line`/`column` are 1-indexed,
    /// pointing at the parser's own error position; `reason` is the
    /// parser's own message.
    InvalidSyntax {
        line: usize,
        column: usize,
        reason: String,
    },
    /// The file parses cleanly but never defines the reserved
    /// `catalog-language-name` key.
    MissingLanguageName,
    /// The file parses cleanly but defines the same message or term
    /// identifier more than once within itself. Fluent's grammar permits
    /// this (`FluentResource::try_new` still returns `Ok`); only
    /// registering the parsed entries into a bundle catches the
    /// collision, so — like [`CatalogIssueKind::MissingLanguageName`] —
    /// there is no parser position to report. `keys` lists every
    /// duplicated identifier, in report order; `reason` is the
    /// underlying `FluentError`'s own message(s), joined.
    DuplicateKey { keys: Vec<String>, reason: String },
}

/// One excluded candidate catalog, carrying everything
/// `docs/reference/translations.md` requires a report to carry: the file
/// (or, for a shipped catalog with no real path on disk, the synthetic
/// label `shipped_label` produces) and the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogIssue {
    pub identifier: String,
    pub path: String,
    pub kind: CatalogIssueKind,
}

/// A drop-in catalog replaced an already-registered (shipped) catalog of
/// the same identifier — reported as a notice, not a warning
/// (`docs/reference/translations.md`: "an intentional, sanctioned
/// override ... not a defect").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverrideNotice {
    pub identifier: String,
    pub path: String,
}

/// Discovers, validates, and registers Fluent catalogs by language
/// identifier — shipped catalogs plus drop-ins from the user catalog
/// directory (`docs/reference/translations.md`'s Catalog locations
/// section; plan.md's "catalog registry").
#[derive(Debug, Default)]
pub struct CatalogRegistry {
    catalogs: BTreeMap<String, Catalog>,
    issues: Vec<CatalogIssue>,
    notices: Vec<OverrideNotice>,
}

impl CatalogRegistry {
    /// Builds a registry from `shipped` sources plus, if `drop_in_dir` is
    /// given, every valid `.ftl` file directly under it (non-recursive,
    /// flat — `docs/reference/translations.md`). A missing `drop_in_dir`
    /// (e.g. a fresh install with no drop-ins yet) is not an error: it is
    /// treated exactly like an empty directory. Pass `None` when no
    /// drop-in directory could be resolved at all (see
    /// [`CatalogRegistry::discover_from_xdg`]).
    #[tracing::instrument(
        name = "i18n.catalog_registry.discover",
        skip(shipped, drop_in_dir),
        fields(
            shipped_count = shipped.len(),
            drop_in_dir = ?drop_in_dir.map(|dir| dir.display().to_string()),
        ),
    )]
    pub fn discover(shipped: &[ShippedCatalogSource], drop_in_dir: Option<&Path>) -> Self {
        let mut registry = Self::default();
        for source in shipped {
            registry.register_shipped(source);
        }
        if let Some(dir) = drop_in_dir {
            registry.register_drop_ins(dir);
        }
        tracing::info!(
            registered = registry.catalogs.len(),
            issues = registry.issues.len(),
            notices = registry.notices.len(),
            "catalog discovery complete",
        );
        registry
    }

    /// [`CatalogRegistry::discover`] wired to the real process
    /// environment: resolves `catalogdir` (`$XDG_DATA_HOME/pg-schema/
    /// catalogs`, falling back to `~/.local/share/pg-schema/catalogs`)
    /// and scans it. An unresolvable environment (neither
    /// `$XDG_DATA_HOME` nor `$HOME` set) degrades to shipped catalogs
    /// only, reported at WARN — this can never block the app from
    /// starting (spec.md: "the app stays fully usable").
    pub fn discover_from_xdg(shipped: &[ShippedCatalogSource]) -> Self {
        let xdg_data_home = std::env::var("XDG_DATA_HOME").ok();
        let home = std::env::var("HOME").ok();
        let drop_in_dir = match resolve_catalog_dir(xdg_data_home, home) {
            Ok(dir) => Some(dir),
            Err(XdgResolutionError) => {
                tracing::warn!(
                    "cannot resolve the user catalog directory: neither \
                     $XDG_DATA_HOME nor $HOME is set; continuing with \
                     shipped catalogs only",
                );
                None
            }
        };
        Self::discover(shipped, drop_in_dir.as_deref())
    }

    /// Every registered language identifier, in a stable order.
    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.catalogs.keys().map(String::as_str)
    }

    /// The registered catalog for `identifier`, if any.
    pub fn catalog(&self, identifier: &str) -> Option<&Catalog> {
        self.catalogs.get(identifier)
    }

    /// How many catalogs are currently registered.
    pub fn len(&self) -> usize {
        self.catalogs.len()
    }

    /// Whether no catalog is registered at all.
    pub fn is_empty(&self) -> bool {
        self.catalogs.is_empty()
    }

    /// Every validation failure from the most recent discovery.
    pub fn issues(&self) -> &[CatalogIssue] {
        &self.issues
    }

    /// Every drop-in-overrides-shipped notice from the most recent
    /// discovery.
    pub fn notices(&self) -> &[OverrideNotice] {
        &self.notices
    }

    fn register_shipped(&mut self, source: &ShippedCatalogSource) {
        if self.catalogs.contains_key(&source.identifier) {
            // Two shipped sources sharing an identifier is not one of
            // `docs/reference/translations.md`'s contractual failure
            // modes (that document governs catalog *content*, not
            // caller-supplied duplication) — it is an internal
            // precondition violation on the caller's part (the
            // composition root, task 11, is expected to supply each
            // shipped language exactly once). First *registration* wins,
            // deliberately: checking `self.catalogs` here, rather than a
            // separate "already attempted" set, means a shipped source
            // that failed validation earlier does not lock out a later,
            // valid one for the same identifier (see
            // `a_failed_first_shipped_attempt_lets_a_later_valid_one_register`).
            // Reported at WARN, not folded into `issues()` — like the
            // unreadable-drop-in-file case, this is a caller-precondition
            // anomaly, not a catalog validation failure.
            tracing::warn!(
                identifier = %source.identifier,
                "duplicate shipped catalog identifier; keeping the first one registered",
            );
            return;
        }
        let label = shipped_label(&source.identifier);
        match build_catalog(&source.identifier, &source.source, &label) {
            Ok(catalog) => {
                self.catalogs.insert(source.identifier.clone(), catalog);
            }
            Err(issue) => {
                report_issue(&issue);
                self.issues.push(issue);
            }
        }
    }

    fn register_drop_ins(&mut self, dir: &Path) {
        for (identifier, path) in scan_drop_in_dir(dir) {
            match fs::read_to_string(&path) {
                Ok(source) => self.register_drop_in(identifier, &path, source),
                Err(error) => {
                    // Not one of the two validation-failure modes above
                    // (both presuppose a *readable* candidate) — a file
                    // the directory scan just listed becoming unreadable
                    // by the time we open it (permissions, a delete
                    // race) is a plain I/O hiccup, not a malformed
                    // catalog. Degraded, not fatal
                    // (docs/standards/logging-errors.md: "Degraded paths
                    // are WARN"): skip it and keep going, like any other
                    // excluded candidate.
                    tracing::warn!(
                        identifier = %identifier,
                        path = %path.display(),
                        error = %error,
                        "cannot read drop-in catalog file; skipping",
                    );
                }
            }
        }
    }

    fn register_drop_in(&mut self, identifier: String, path: &Path, source: String) {
        let label = path.display().to_string();
        match build_catalog(&identifier, &source, &label) {
            Ok(catalog) => {
                if self.catalogs.contains_key(&identifier) {
                    let notice = OverrideNotice {
                        identifier: identifier.clone(),
                        path: label,
                    };
                    report_override_notice(&notice);
                    self.notices.push(notice);
                }
                // Replaces wholesale — every key comes from the drop-in
                // file, never a per-key merge with a prior shipped entry
                // (`docs/reference/translations.md`: "not a per-key
                // merge with the shipped one").
                self.catalogs.insert(identifier, catalog);
            }
            Err(issue) => {
                // `self.catalogs` is only ever mutated on the `Ok` branch
                // above, so whatever catalog was already registered for
                // this identifier (shipped or an earlier drop-in) stays
                // untouched — `docs/reference/translations.md`: "an
                // invalid override attempt never removes a working
                // shipped language."
                report_issue(&issue);
                self.issues.push(issue);
            }
        }
    }
}

/// The label an excluded/registered shipped catalog is reported under —
/// shipped catalogs are embedded resources, not files an end user finds on
/// disk (`docs/reference/translations.md`), so there is no real path to
/// report; this synthetic label still names the catalog and its source
/// unambiguously, echoing the shape a real drop-in path
/// (`{catalogdir}/{identifier}.ftl`) would have.
fn shipped_label(identifier: &str) -> String {
    format!("<shipped>/{identifier}.ftl")
}

/// Lists `dir` for `.ftl` files directly inside it — "one flat listing,
/// non-recursive" (`docs/reference/translations.md`): a subdirectory is
/// simply never descended into, and a missing or unreadable directory
/// produces an empty list rather than an error (mirrors
/// `adapter_config`'s `JsonDefinitionStore::load` "missing path -> empty"
/// idiom). Returned in identifier order, so registration — and therefore
/// override detection — is deterministic.
fn scan_drop_in_dir(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("ftl") {
            continue;
        }
        let Some(identifier) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        found.push((identifier.to_string(), path));
    }
    found.sort_by(|(a, _), (b, _)| a.cmp(b));
    found
}

/// Validates one candidate catalog's source against
/// `docs/reference/translations.md`'s two failure modes and, on success,
/// builds the [`Catalog`] the registry stores. `identifier` seeds the
/// bundle's own [`LanguageIdentifier`] when it parses as one; an
/// identifier `unic-langid` cannot parse — which the drop-in contract does
/// not itself validate, only file naming and Fluent syntax are
/// contractual — falls back to the default, unspecified locale rather
/// than rejecting the catalog outright, since a strange identifier is not
/// one of the two documented failure modes.
fn build_catalog(identifier: &str, source: &str, label: &str) -> Result<Catalog, CatalogIssue> {
    let resource = match FluentResource::try_new(source.to_string()) {
        Ok(resource) => resource,
        Err((_, errors)) => {
            let first = errors
                .first()
                .expect("FluentResource::try_new only returns Err with a non-empty error list");
            let (line, column) = line_col(source, first.pos.start);
            return Err(CatalogIssue {
                identifier: identifier.to_string(),
                path: label.to_string(),
                kind: CatalogIssueKind::InvalidSyntax {
                    line,
                    column,
                    reason: first.to_string(),
                },
            });
        }
    };

    let langid = LanguageIdentifier::from_str(identifier).unwrap_or_default();
    let mut bundle: CatalogBundle = FluentBundle::new_concurrent(vec![langid]);
    if let Err(errors) = bundle.add_resource(resource) {
        // `add_resource` walks every entry of the *incoming* resource and
        // rejects (without inserting) any message/term identifier that
        // repeats one already seen earlier in that same resource — this
        // is an intra-file collision, not a conflict with a prior
        // catalog: `build_catalog` always adds exactly one resource to a
        // freshly built, otherwise-empty bundle. Fluent's grammar permits
        // a repeated identifier to parse cleanly (`FluentResource::try_new`
        // above already returned `Ok`), so this is genuinely a third,
        // distinct failure mode from `InvalidSyntax` and
        // `MissingLanguageName` — not a "true invariant" an `.expect()`
        // could ever hold, empirically confirmed by cascade review against
        // the exact `fluent`/`unic-langid` versions this crate depends on.
        let keys: Vec<String> = errors
            .iter()
            .filter_map(|error| match error {
                FluentError::Overriding { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let reason = errors
            .iter()
            .map(std::string::ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(CatalogIssue {
            identifier: identifier.to_string(),
            path: label.to_string(),
            kind: CatalogIssueKind::DuplicateKey { keys, reason },
        });
    }

    let display_name = match bundle
        .get_message(LANGUAGE_NAME_KEY)
        .and_then(|message| message.value())
    {
        Some(pattern) => {
            let mut errors = Vec::new();
            let rendered = bundle
                .format_pattern(pattern, None, &mut errors)
                .into_owned();
            if !errors.is_empty() {
                // Fluent's resolver is fault-tolerant (unlike F1's
                // `add_resource` conflict, this never panics): a garbled
                // reference inside `catalog-language-name` itself (e.g.
                // an undefined term or a missing argument) renders a
                // placeholder rather than rejecting the catalog — not
                // one of `docs/reference/translations.md`'s contractual
                // failure modes, which never require validating the
                // *rendered* content of that key. Logged rather than
                // silently discarded (docs/standards/logging-errors.md:
                // errors are "logged once, where they are handled"), so
                // a garbled display name reaching a later task's
                // settings picker leaves a diagnostic trail.
                let reason = errors
                    .iter()
                    .map(std::string::ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                tracing::warn!(
                    identifier = %identifier,
                    path = %label,
                    reason = %reason,
                    "catalog-language-name resolved with a Fluent formatting error; \
                     the display name may be garbled",
                );
            }
            rendered
        }
        None => {
            return Err(CatalogIssue {
                identifier: identifier.to_string(),
                path: label.to_string(),
                kind: CatalogIssueKind::MissingLanguageName,
            });
        }
    };

    Ok(Catalog {
        identifier: identifier.to_string(),
        display_name,
        bundle,
    })
}

/// Converts a byte offset in `source` to a 1-indexed `(line, column)`
/// pair, counting characters (not bytes) so a catalog containing
/// non-ASCII text still reports an accurate column
/// (`docs/reference/translations.md`: "reported with the file path and
/// the position (line and column)").
fn line_col(source: &str, byte_offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for (idx, ch) in source.char_indices() {
        if idx >= byte_offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

/// Failure resolving the XDG data directory: neither `$XDG_DATA_HOME` nor
/// `$HOME` is set (or non-empty) in the environment. Mirrors
/// `adapter_config`'s `XdgResolutionError` (for `$XDG_CONFIG_HOME`)
/// exactly in shape and rationale — duplicated here rather than shared
/// across the crate boundary, since pulling in `adapter-config` for one
/// marker type would be a heavier dependency than the type is worth
/// (KISS), and the two crates resolve genuinely different XDG base
/// directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct XdgResolutionError;

/// Resolves `catalogdir` (`docs/reference/translations.md`'s Catalog
/// locations section; `docs/c4/platform/naming-registry.md`'s
/// `catalogdir` row): `$XDG_DATA_HOME/pg-schema/catalogs`, falling back to
/// `~/.local/share/pg-schema/catalogs` when `$XDG_DATA_HOME` is unset or
/// empty (freedesktop.org XDG Base Directory Specification: "If
/// $XDG_DATA_HOME is either not set or empty, a default equal to
/// $HOME/.local/share should be used"). A pure function over explicit
/// `xdg_data_home`/`home` values rather than the process environment
/// directly, so tests can exercise the fallback deterministically without
/// mutating real environment variables under a parallel test runner —
/// mirrors `adapter_config::connections::resolve_config_dir`'s identical
/// rationale. [`CatalogRegistry::discover_from_xdg`] is the thin wrapper
/// that reads the real environment and calls this.
fn resolve_catalog_dir(
    xdg_data_home: Option<String>,
    home: Option<String>,
) -> Result<PathBuf, XdgResolutionError> {
    let base = match xdg_data_home.filter(|value| !value.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = home
                .filter(|value| !value.is_empty())
                .ok_or(XdgResolutionError)?;
            PathBuf::from(home).join(".local/share")
        }
    };
    Ok(base.join("pg-schema").join("catalogs"))
}

/// Logs one excluded candidate at WARN — a malformed or incomplete
/// catalog is a degraded-but-survived path
/// (docs/standards/logging-errors.md: "Degraded paths are WARN, not
/// ERROR ... the app keeps working and says why"), exactly what spec.md
/// means by "the app stays fully usable through the fallback chain."
/// Structured fields throughout, never an interpolated string, per that
/// standard's Logging conventions.
fn report_issue(issue: &CatalogIssue) {
    match &issue.kind {
        CatalogIssueKind::InvalidSyntax {
            line,
            column,
            reason,
        } => {
            tracing::warn!(
                identifier = %issue.identifier,
                path = %issue.path,
                line,
                column,
                reason = %reason,
                "excluding catalog: invalid Fluent syntax",
            );
        }
        CatalogIssueKind::MissingLanguageName => {
            tracing::warn!(
                identifier = %issue.identifier,
                path = %issue.path,
                "excluding catalog: missing the required catalog-language-name key",
            );
        }
        CatalogIssueKind::DuplicateKey { keys, reason } => {
            tracing::warn!(
                identifier = %issue.identifier,
                path = %issue.path,
                keys = %keys.join(", "),
                reason = %reason,
                "excluding catalog: duplicate message or term key",
            );
        }
    }
}

/// Logs a drop-in-overrides-shipped notice at INFO — deliberately not
/// WARN, per `docs/reference/translations.md`: "reported as a notice, not
/// a warning: an intentional, sanctioned override ... not a defect."
/// `docs/standards/logging-errors.md` reserves INFO for lifecycle
/// milestones; a catalog-registration outcome at startup fits that
/// category, unlike the excluded-candidate case above, which is a
/// degraded path.
fn report_override_notice(notice: &OverrideNotice) {
    tracing::info!(
        identifier = %notice.identifier,
        path = %notice.path,
        "drop-in catalog overrides the shipped catalog for this language",
    );
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    const VALID_EN: &str = "catalog-language-name = English\nhello = Hi!\n";
    const VALID_DE: &str = "catalog-language-name = Deutsch\nhello = Hallo!\n";

    fn shipped(identifier: &str, source: &str) -> ShippedCatalogSource {
        ShippedCatalogSource {
            identifier: identifier.to_string(),
            source: source.to_string(),
        }
    }

    #[test]
    fn discover_registers_a_valid_shipped_catalog_by_identifier() {
        let registry = CatalogRegistry::discover(&[shipped("en", VALID_EN)], None);

        let catalog = registry
            .catalog("en")
            .expect("the valid shipped catalog must be registered");
        assert_eq!(catalog.identifier(), "en");
        assert_eq!(catalog.display_name(), "English");
        assert_eq!(registry.languages().collect::<Vec<_>>(), vec!["en"]);
        assert!(registry.issues().is_empty());
    }

    #[test]
    fn discover_registers_a_valid_drop_in_catalog_from_the_directory() {
        let dir = tempdir().expect("tempdir");
        fs::write(
            dir.path().join("fr.ftl"),
            "catalog-language-name = Français\n",
        )
        .expect("write fr.ftl");

        let registry = CatalogRegistry::discover(&[], Some(dir.path()));

        let catalog = registry
            .catalog("fr")
            .expect("the valid drop-in catalog must be registered");
        assert_eq!(catalog.display_name(), "Français");
    }

    #[test]
    fn invalid_fluent_syntax_is_excluded_and_reported_with_position() {
        let broken = "hello = Hi!\ng@rb@ge = #\n";
        let registry = CatalogRegistry::discover(&[shipped("en", broken)], None);

        assert!(registry.catalog("en").is_none());
        let issue = registry
            .issues()
            .first()
            .expect("the malformed shipped catalog must be reported");
        assert_eq!(issue.identifier, "en");
        match &issue.kind {
            CatalogIssueKind::InvalidSyntax { line, column, .. } => {
                assert_eq!((*line, *column), (2, 2));
            }
            other => panic!("expected InvalidSyntax, got {other:?}"),
        }
    }

    #[test]
    fn missing_catalog_language_name_is_excluded_and_reported() {
        let no_name = "hello = Hi!\n";
        let registry = CatalogRegistry::discover(&[shipped("en", no_name)], None);

        assert!(registry.catalog("en").is_none());
        let issue = registry
            .issues()
            .first()
            .expect("the incomplete shipped catalog must be reported");
        assert_eq!(issue.identifier, "en");
        assert_eq!(issue.kind, CatalogIssueKind::MissingLanguageName);
    }

    #[test]
    fn duplicate_message_key_is_excluded_and_reported() {
        let dup = "catalog-language-name = English\nhello = A\nhello = B\n";
        let registry = CatalogRegistry::discover(&[shipped("en", dup)], None);

        assert!(registry.catalog("en").is_none());
        let issue = registry
            .issues()
            .first()
            .expect("the catalog with a duplicate message key must be reported");
        assert_eq!(issue.identifier, "en");
        match &issue.kind {
            CatalogIssueKind::DuplicateKey { keys, .. } => {
                assert_eq!(keys, &["hello".to_string()]);
            }
            other => panic!("expected DuplicateKey, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_term_key_is_excluded_and_reported() {
        let dup = "catalog-language-name = English\n-brand = Foo\n-brand = Bar\n";
        let registry = CatalogRegistry::discover(&[shipped("en", dup)], None);

        assert!(registry.catalog("en").is_none());
        let issue = registry
            .issues()
            .first()
            .expect("the catalog with a duplicate term key must be reported");
        match &issue.kind {
            CatalogIssueKind::DuplicateKey { keys, .. } => {
                assert_eq!(keys, &["brand".to_string()]);
            }
            other => panic!("expected DuplicateKey, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_catalog_language_name_key_is_excluded_and_reported() {
        let dup = "catalog-language-name = English\ncatalog-language-name = French\n";
        let registry = CatalogRegistry::discover(&[shipped("en", dup)], None);

        assert!(registry.catalog("en").is_none());
        let issue = registry
            .issues()
            .first()
            .expect("the catalog with a duplicate catalog-language-name key must be reported");
        match &issue.kind {
            CatalogIssueKind::DuplicateKey { keys, .. } => {
                assert_eq!(keys, &["catalog-language-name".to_string()]);
            }
            other => panic!("expected DuplicateKey, got {other:?}"),
        }
    }

    #[test]
    fn invalid_override_attempt_via_duplicate_key_leaves_the_shipped_catalog_active() {
        let dir = tempdir().expect("tempdir");
        let dup = "catalog-language-name = Overridden\nhello = A\nhello = B\n";
        fs::write(dir.path().join("en.ftl"), dup).expect("write en.ftl");

        let registry = CatalogRegistry::discover(&[shipped("en", VALID_EN)], Some(dir.path()));

        let catalog = registry
            .catalog("en")
            .expect("the shipped catalog must stay registered");
        assert_eq!(catalog.display_name(), "English");
        assert!(registry.notices().is_empty());
        assert_eq!(registry.issues().len(), 1);
        match &registry.issues()[0].kind {
            CatalogIssueKind::DuplicateKey { .. } => {}
            other => panic!("expected DuplicateKey, got {other:?}"),
        }
    }

    #[test]
    fn valid_drop_in_overrides_shipped_catalog_and_emits_a_notice() {
        let dir = tempdir().expect("tempdir");
        fs::write(
            dir.path().join("en.ftl"),
            "catalog-language-name = Overridden English\n",
        )
        .expect("write en.ftl");

        let registry = CatalogRegistry::discover(&[shipped("en", VALID_EN)], Some(dir.path()));

        let catalog = registry.catalog("en").expect("en must still be registered");
        assert_eq!(catalog.display_name(), "Overridden English");
        let notice = registry
            .notices()
            .first()
            .expect("the override must be reported as a notice");
        assert_eq!(notice.identifier, "en");
        assert!(registry.issues().is_empty());
    }

    #[test]
    fn invalid_override_attempt_leaves_the_shipped_catalog_active() {
        let dir = tempdir().expect("tempdir");
        fs::write(dir.path().join("en.ftl"), "g@rb@ge = #\n").expect("write en.ftl");

        let registry = CatalogRegistry::discover(&[shipped("en", VALID_EN)], Some(dir.path()));

        let catalog = registry
            .catalog("en")
            .expect("the shipped catalog must stay registered");
        assert_eq!(catalog.display_name(), "English");
        assert!(registry.notices().is_empty());
        assert_eq!(registry.issues().len(), 1);
    }

    #[test]
    fn missing_drop_in_directory_is_not_an_error() {
        let registry =
            CatalogRegistry::discover(&[shipped("en", VALID_EN)], Some(Path::new("/no/such/dir")));

        assert!(registry.catalog("en").is_some());
        assert!(registry.issues().is_empty());
    }

    #[test]
    fn unreadable_drop_in_file_is_skipped_without_becoming_an_issue() {
        use std::fs::Permissions;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("de.ftl");
        fs::write(&path, "catalog-language-name = Ignored, unreadable\n").expect("write de.ftl");
        fs::set_permissions(&path, Permissions::from_mode(0o000)).expect("chmod 000");

        if fs::read_to_string(&path).is_ok() {
            // `chmod 000` does not stop root (or an equivalent bypass —
            // capabilities, ACLs) from reading a file, so this
            // environment cannot exercise the behavior this test exists
            // to pin down. Restore permissions so the tempdir cleans up
            // normally, and return without asserting anything below —
            // this must read as "not applicable here", never as a
            // silent pass of the real assertions.
            fs::set_permissions(&path, Permissions::from_mode(0o644)).ok();
            eprintln!(
                "skipping unreadable_drop_in_file_is_skipped_without_becoming_an_issue: \
                 this process can still read a chmod 000 file (likely running as root); \
                 the unreadable-file path cannot be exercised in this environment",
            );
            return;
        }

        let registry = CatalogRegistry::discover(&[shipped("de", VALID_DE)], Some(dir.path()));

        // The shipped catalog for the same identifier survives untouched —
        // mirrors `invalid_override_attempt_leaves_the_shipped_catalog_active`,
        // but for the I/O-error path rather than the validation-error path.
        let catalog = registry
            .catalog("de")
            .expect("the shipped catalog must survive an unreadable drop-in of the same id");
        assert_eq!(catalog.display_name(), "Deutsch");
        // Deliberately not one of the two contractual validation-failure
        // modes (`docs/reference/translations.md` governs catalog
        // *content*, not a mid-scan I/O race) — WARN-and-skip, never
        // folded into `issues()`.
        assert!(registry.issues().is_empty());
        assert!(registry.notices().is_empty());
    }

    #[test]
    fn drop_in_scan_is_flat_and_ignores_non_ftl_files_and_subdirectories() {
        let dir = tempdir().expect("tempdir");
        fs::write(dir.path().join("notes.txt"), "not a catalog").expect("write notes.txt");
        let nested = dir.path().join("nested");
        fs::create_dir(&nested).expect("mkdir nested");
        fs::write(nested.join("de.ftl"), "catalog-language-name = Deutsch\n")
            .expect("write nested de.ftl");

        let registry = CatalogRegistry::discover(&[], Some(dir.path()));

        assert!(registry.is_empty());
    }

    #[test]
    fn line_col_counts_characters_not_bytes_before_the_error() {
        // "café" has a two-byte UTF-8 char ('é') before the error position,
        // so a naive byte-offset column would overcount.
        let source = "name = café\nbad@ = #\n";
        let error_byte_offset = source.find("bad@").unwrap() + 3;

        assert_eq!(line_col(source, error_byte_offset), (2, 4));
    }

    #[test]
    fn an_identifier_unic_langid_cannot_parse_still_builds_a_catalog() {
        // The drop-in contract validates Fluent syntax and the
        // catalog-language-name key, never the identifier's own shape —
        // an odd identifier must not turn into a third, undocumented
        // failure mode.
        let registry = CatalogRegistry::discover(&[shipped("not_a_bcp47_tag!!", VALID_EN)], None);

        let catalog = registry
            .catalog("not_a_bcp47_tag!!")
            .expect("an odd identifier is still registered");
        assert_eq!(catalog.display_name(), "English");
    }

    #[test]
    fn a_duplicate_shipped_identifier_keeps_the_first_registration() {
        // Not one of `docs/reference/translations.md`'s contractual
        // failure modes (those govern catalog *content*) — an internal
        // precondition violation on the caller's part (a future
        // resources-task regression that embeds a language twice).
        // First registration wins, deliberately, so a later duplicate can
        // never silently clobber an already-good one.
        let first = shipped("en", VALID_EN);
        let second = shipped("en", "catalog-language-name = Second English\n");

        let registry = CatalogRegistry::discover(&[first, second], None);

        let catalog = registry.catalog("en").expect("must be registered");
        assert_eq!(catalog.display_name(), "English");
        assert_eq!(registry.languages().count(), 1);
    }

    #[test]
    fn a_failed_first_shipped_attempt_lets_a_later_valid_one_register() {
        // First-*registered*-wins, not first-*attempted*-wins: if the
        // first shipped source for an identifier never actually made it
        // into the registry (excluded as malformed), a later, valid
        // shipped source for the same identifier is not locked out.
        let broken = shipped("en", "g@rb@ge = #\n");
        let valid = shipped("en", VALID_EN);

        let registry = CatalogRegistry::discover(&[broken, valid], None);

        let catalog = registry
            .catalog("en")
            .expect("the later, valid shipped source must still register");
        assert_eq!(catalog.display_name(), "English");
        assert_eq!(registry.issues().len(), 1);
    }

    #[test]
    fn catalog_language_name_with_a_resolution_error_still_registers_a_best_effort_value() {
        // Fluent's resolver is fault-tolerant: a reference to an
        // undefined term is a syntactically valid placeable, so
        // `try_new` and `add_resource` both succeed; `format_pattern`
        // degrades to a placeholder instead of panicking. This is not
        // one of `docs/reference/translations.md`'s contractual failure
        // modes (it never requires validating the *rendered* content of
        // `catalog-language-name`) — the catalog still registers, with
        // whatever best-effort text Fluent produced.
        let garbled = "catalog-language-name = { -undefined-term }\n";
        let registry = CatalogRegistry::discover(&[shipped("en", garbled)], None);

        let catalog = registry
            .catalog("en")
            .expect("a resolution error in catalog-language-name must not reject the catalog");
        assert!(!catalog.display_name().is_empty());
    }

    mod xdg {
        use super::*;

        #[test]
        fn prefers_xdg_data_home_when_set() {
            let dir = resolve_catalog_dir(Some("/custom/data".to_string()), None).unwrap();

            assert_eq!(dir, PathBuf::from("/custom/data/pg-schema/catalogs"));
        }

        #[test]
        fn falls_back_to_home_local_share_when_xdg_data_home_is_unset() {
            let dir = resolve_catalog_dir(None, Some("/home/alice".to_string())).unwrap();

            assert_eq!(
                dir,
                PathBuf::from("/home/alice/.local/share/pg-schema/catalogs")
            );
        }

        #[test]
        fn treats_an_empty_xdg_data_home_as_unset() {
            let dir =
                resolve_catalog_dir(Some(String::new()), Some("/home/alice".to_string())).unwrap();

            assert_eq!(
                dir,
                PathBuf::from("/home/alice/.local/share/pg-schema/catalogs")
            );
        }

        #[test]
        fn errs_when_neither_is_set() {
            let result = resolve_catalog_dir(None, None);

            assert_eq!(result, Err(XdgResolutionError));
        }
    }

    #[test]
    fn shipped_catalogs_embeds_a_valid_english_baseline_that_registers_cleanly() {
        let sources = shipped_catalogs();

        assert_eq!(
            sources
                .iter()
                .map(|s| s.identifier.as_str())
                .collect::<Vec<_>>(),
            vec!["en", "pt-BR"],
            "task 11 ships both the English baseline and the pt-BR reference catalog"
        );

        let registry = CatalogRegistry::discover(&sources, None);

        let catalog = registry
            .catalog("en")
            .expect("the embedded en.ftl must parse and register cleanly");
        assert_eq!(catalog.display_name(), "English");
        assert!(
            registry.issues().is_empty(),
            "the shipped baseline must never fail its own validation: {:?}",
            registry.issues()
        );
    }

    #[test]
    fn shipped_catalogs_embeds_a_valid_pt_br_reference_catalog_that_registers_cleanly() {
        let sources = shipped_catalogs();

        let registry = CatalogRegistry::discover(&sources, None);

        let catalog = registry
            .catalog("pt-BR")
            .expect("the embedded pt-BR.ftl must parse and register cleanly");
        assert_eq!(catalog.display_name(), "Português (Brasil)");
        assert!(
            registry.issues().is_empty(),
            "the shipped pt-BR reference catalog must never fail its own validation: {:?}",
            registry.issues()
        );
    }

    #[test]
    fn shipped_pt_br_catalog_translates_every_key_the_english_baseline_defines() {
        // The completeness gate (crates/ui/tests/i18n_completeness_gate.rs)
        // only ever requires English to be complete
        // (docs/reference/translations.md: "Only the shipped English
        // catalog must be complete") -- a partial pt-BR would still pass
        // that gate via the fallback chain. This test pins down the
        // stronger promise this task's own deliverable makes: pt-BR is a
        // *complete* reference translation, not merely a valid one. Compares
        // message identifiers directly off each parsed `FluentResource`
        // (not `Catalog`'s own bundle, which has no key-enumeration API) so
        // this stays a mechanized, exhaustive check rather than a hardcoded
        // key list that could silently drift from the real files.
        let en_source = include_str!("../../resources/i18n/en.ftl");
        let pt_br_source = include_str!("../../resources/i18n/pt-BR.ftl");

        let en_keys = message_identifiers(en_source);
        let pt_br_keys = message_identifiers(pt_br_source);

        assert!(
            !en_keys.is_empty(),
            "sanity check: the English baseline must define at least one key"
        );
        let missing_from_pt_br: Vec<_> = en_keys.difference(&pt_br_keys).collect();
        assert!(
            missing_from_pt_br.is_empty(),
            "pt-BR is missing translations for: {missing_from_pt_br:?}"
        );
        let extra_in_pt_br: Vec<_> = pt_br_keys.difference(&en_keys).collect();
        assert!(
            extra_in_pt_br.is_empty(),
            "pt-BR defines key(s) absent from the English baseline (stability rule violation \
             -- docs/reference/translations.md forbids a catalog inventing keys English does \
             not also define): {extra_in_pt_br:?}"
        );
    }

    /// Every top-level message identifier a Fluent source defines: a line
    /// starting at column 0 (Fluent requires a message identifier to start
    /// there; an attribute line starts with a leading `.`, and this
    /// project's own catalogs never wrap a value across multiple physical
    /// lines — verified against both `en.ftl` and `pt-BR.ftl` as they stand
    /// today) with an identifier immediately followed by `=`. A plain text
    /// scan rather than a full Fluent parse: this only needs to prove key
    /// *parity* between two source files, not validate their syntax (that is
    /// `CatalogRegistry::discover`'s job, already exercised by the two
    /// registration tests above) — pulling in `fluent-syntax` directly as a
    /// dev-dependency for one AST walk would be a heavier tool than this
    /// check needs (KISS), and this mirrors the same line-based spirit
    /// `crates/ui/tests/i18n_completeness_gate.rs`'s own QML scanner already
    /// uses for an analogous "prove structure without a full parser" job.
    fn message_identifiers(source: &str) -> std::collections::BTreeSet<String> {
        source
            .lines()
            .filter_map(|line| {
                let is_identifier_char =
                    |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
                let identifier_end = line
                    .char_indices()
                    .find(|&(_, c)| !is_identifier_char(c))
                    .map_or(line.len(), |(idx, _)| idx);
                if identifier_end == 0 {
                    return None;
                }
                let (identifier, rest) = line.split_at(identifier_end);
                if !identifier.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    return None;
                }
                rest.trim_start()
                    .starts_with('=')
                    .then(|| identifier.to_string())
            })
            .collect()
    }
}
