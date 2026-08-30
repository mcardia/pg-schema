//! Load-time migration (`docs/reference/model-files.md`'s own "Migration
//! of older supported versions" section, `specs/project-save-load/tasks.md`
//! task 8's remaining half — newer-`formatVersion` refusal is
//! `super::reader`'s, task 6). That section's contract: a file declaring
//! an older, still-supported `formatVersion` is "read against its own
//! version's schema, then passed through that version's migration
//! function(s) in sequence up to the current version, producing an
//! in-memory model shaped like the current version regardless of what the
//! file on disk still says" — the on-disk file itself is never rewritten
//! by this module; it "keeps declaring its original, older `formatVersion`
//! until the user performs an ordinary save."
//!
//! ## Why every real load today runs this as a pure no-op
//!
//! `super::reader::validate_project_file` (pass 1) already refuses any
//! `formatVersion` other than exactly `1` for every file kind — every one
//! of `docs/reference/{manifest,model-file,layout-file}.schema.json`
//! declares `formatVersion` as `{"type": "integer", "const": 1}`
//! (`super::reader`'s own module docs). A `serde_json::Value` that reaches
//! [`migrate`] from `super::semantic::load_project`'s own real callers has
//! therefore always already passed that check, so its `formatVersion` is
//! always already [`super::FORMAT_VERSION`] — [`migrate`] finds nothing to
//! do and returns `None` every time, in every build this crate can
//! actually produce today. This is exactly the state Migration of older
//! supported versions itself describes: "Each entity section's shape
//! above currently defines exactly one version (`1`) for every file
//! kind" — [`PRODUCTION_TRANSFORMS`] is empty for the same reason.
//!
//! The dispatch mechanism itself — looking up a transform by `(FileKind,
//! fromVersion)`, applying every hop in sequence up to the current
//! version, and reporting the file once at least one hop actually ran —
//! is still real, exercised code, not unreachable scaffolding held for a
//! version that does not exist yet: this module's own tests drive it end
//! to end against a synthetic, test-only transform registered for a
//! fabricated `formatVersion: 0` (never a public shape this crate
//! documents anywhere outside that test).
//!
//! ## Trap for whoever authors the first real transform
//!
//! This mechanism is unreachable through the real load pipeline *today,
//! regardless of what [`PRODUCTION_TRANSFORMS`] contains* — registering a
//! real transform there is not, by itself, enough to make an older file
//! actually load. `super::reader`'s pass 1 validates every file against a
//! schema that declares `formatVersion` as `{"type": "integer", "const":
//! 1}`; a file declaring an older version is refused by pass 1 and never
//! reaches [`migrate`], [`super::semantic::load_project`], or this
//! module at all. Whoever authors the first real v2 transform will also
//! need to introduce per-version schema selection in pass 1 —
//! `docs/reference/model-files.md`'s own "Migration of older supported
//! versions" section already requires exactly this ("a file declaring an
//! older supported `formatVersion` is read against its own version's
//! schema") — not just register a transform function here.

use serde_json::Value;

use super::reader::FileKind;

/// One file a load migrated forward — `docs/reference/model-files.md`:
/// "a migration report — one entry per migrated file, naming the file and
/// its `fromVersion`/`toVersion`". `from_version` is the file's own
/// original declared version; `to_version` is [`super::FORMAT_VERSION`]
/// at the moment this ran (module docs above: one entry per *file*, even
/// when reaching that version took more than one chained hop).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigratedFile {
    file_identity: String,
    kind: FileKind,
    from_version: u32,
    to_version: u32,
}

impl MigratedFile {
    /// Whatever the caller passed [`migrate`] to name this file (module
    /// docs on [`super::reader::validate_project_file`]'s own identical
    /// `file_identity` parameter — the same convention).
    pub fn file_identity(&self) -> &str {
        &self.file_identity
    }

    pub fn kind(&self) -> FileKind {
        self.kind
    }

    /// This file's own original declared `formatVersion`, before this
    /// migration ran.
    pub fn from_version(&self) -> u32 {
        self.from_version
    }

    /// The `formatVersion` this file was migrated to.
    pub fn to_version(&self) -> u32 {
        self.to_version
    }
}

/// The load-time migration report — one [`MigratedFile`] per file that
/// actually ran at least one migration hop (module docs above). Empty on
/// every real load this build can produce today (module docs above).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    migrated_files: Vec<MigratedFile>,
}

impl MigrationReport {
    /// Whether this load ran at least one migration step for at least one
    /// file (`docs/reference/model-files.md`: "reported to the user ... is
    /// a load-time outcome ... a load that ran at least one migration
    /// step for at least one file returns ... a migration report").
    pub fn is_empty(&self) -> bool {
        self.migrated_files.is_empty()
    }

    /// Every file this load migrated forward, in the order
    /// `super::semantic::load_project` visited them.
    pub fn migrated_files(&self) -> &[MigratedFile] {
        &self.migrated_files
    }

    fn push(&mut self, migrated: MigratedFile) {
        self.migrated_files.push(migrated);
    }
}

/// One `(FileKind, fromVersion)` hop's transform: mutates `value` in
/// place from that exact declared version to the very next one —
/// [`migrate_with`] chains as many of these as it takes to reach
/// [`super::FORMAT_VERSION`] (module docs above: "in sequence up to the
/// current version").
type Transform = fn(&mut Value);

/// This build's real, production migration table — empty today (module
/// docs above): every file kind currently defines exactly one
/// `formatVersion`, so there is nothing to migrate *from* yet.
const PRODUCTION_TRANSFORMS: &[((FileKind, u32), Transform)] = &[];

/// A plain, non-negative `u32` read off `value`'s own top-level
/// `formatVersion` field, or `None` for every other shape (missing, not
/// an integer, out of `u32` range).
fn declared_format_version(value: &Value) -> Option<u32> {
    u32::try_from(value.get("formatVersion")?.as_u64()?).ok()
}

/// The mechanism itself, parameterized over `transforms` so this
/// module's own tests can drive it against a synthetic table without
/// this build ever registering one for real (module docs above). Mutates
/// `value` in place, chaining every `(kind, version)` hop `transforms`
/// has registered starting from `value`'s own declared version, until
/// either [`super::FORMAT_VERSION`] is reached or no further hop is
/// registered for the version just reached.
///
/// Returns `None` whenever nothing actually changed: `value` has no
/// declared `formatVersion`, one already at or beyond
/// [`super::FORMAT_VERSION`] (the overwhelming common case against every
/// real file today, module docs above), or one for which not even the
/// first hop is registered.
fn migrate_with(
    file_identity: &str,
    kind: FileKind,
    value: &mut Value,
    transforms: &[((FileKind, u32), Transform)],
) -> Option<MigratedFile> {
    let from_version = declared_format_version(value)?;
    if from_version >= super::FORMAT_VERSION {
        return None;
    }

    let mut reached = from_version;
    while reached < super::FORMAT_VERSION {
        let hop = transforms
            .iter()
            .find(|((transform_kind, version), _)| *transform_kind == kind && *version == reached)
            .map(|(_, transform)| *transform);
        let Some(transform) = hop else {
            break;
        };
        transform(value);
        reached += 1;
    }

    if reached == from_version {
        // Not even the first hop was registered -- nothing actually ran,
        // so there is nothing to report (module docs above: "one entry
        // per migrated file").
        return None;
    }

    if let Some(object) = value.as_object_mut() {
        object.insert("formatVersion".to_string(), Value::from(reached));
    }

    Some(MigratedFile {
        file_identity: file_identity.to_string(),
        kind,
        from_version,
        to_version: reached,
    })
}

/// The entry point `super::semantic::load_project` calls for every file it
/// loads, always against [`PRODUCTION_TRANSFORMS`] (module docs above —
/// empty today, so this is always a pure no-op against a real file).
pub(super) fn migrate(
    file_identity: &str,
    kind: FileKind,
    value: &mut Value,
) -> Option<MigratedFile> {
    migrate_with(file_identity, kind, value, PRODUCTION_TRANSFORMS)
}

/// Folds every [`MigratedFile`] [`migrate`] returned across one load into
/// the final [`MigrationReport`] `super::semantic::LoadedProject`'s own
/// `migration_report` accessor exposes.
pub(super) fn build_report(migrated_files: Vec<MigratedFile>) -> MigrationReport {
    let mut report = MigrationReport::default();
    for migrated in migrated_files {
        report.push(migrated);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_current_format_version_is_not_migrated() {
        let mut value = json!({ "formatVersion": super::super::FORMAT_VERSION });
        assert!(migrate("schemas/hr.json", FileKind::ModelFile, &mut value).is_none());
    }

    #[test]
    fn a_missing_format_version_is_not_migrated() {
        let mut value = json!({});
        assert!(migrate("schemas/hr.json", FileKind::ModelFile, &mut value).is_none());
    }

    #[test]
    fn the_production_registry_never_migrates_any_real_file_today() {
        // Module docs above: PRODUCTION_TRANSFORMS is empty, so even an
        // (artificially) declared older version finds no registered hop
        // -- proving migrate() itself, not just this module's synthetic
        // test table, is a real no-op against every formatVersion this
        // build can define today.
        let mut value = json!({ "formatVersion": 0 });
        assert!(migrate("schemas/hr.json", FileKind::ModelFile, &mut value).is_none());
        assert_eq!(
            value["formatVersion"],
            json!(0),
            "an unmigrated file's own value is untouched"
        );
    }

    #[test]
    fn a_registered_transform_runs_and_stamps_the_current_format_version() {
        fn rename_legacy_field(value: &mut Value) {
            if let Some(object) = value.as_object_mut()
                && let Some(field) = object.remove("legacyName")
            {
                object.insert("name".to_string(), field);
            }
        }

        let synthetic_transforms: &[((FileKind, u32), Transform)] =
            &[((FileKind::ModelFile, 0), rename_legacy_field)];

        let mut value = json!({ "formatVersion": 0, "legacyName": "hr" });

        let migrated = migrate_with(
            "schemas/hr.json",
            FileKind::ModelFile,
            &mut value,
            synthetic_transforms,
        )
        .unwrap();

        assert_eq!(migrated.file_identity(), "schemas/hr.json");
        assert_eq!(migrated.kind(), FileKind::ModelFile);
        assert_eq!(migrated.from_version(), 0);
        assert_eq!(migrated.to_version(), super::super::FORMAT_VERSION);
        assert_eq!(value["name"], json!("hr"));
        assert!(value.get("legacyName").is_none());
        assert_eq!(value["formatVersion"], json!(super::super::FORMAT_VERSION));
    }

    #[test]
    fn a_transform_registered_on_a_different_file_kind_never_runs() {
        fn should_never_run(value: &mut Value) {
            if let Some(object) = value.as_object_mut() {
                object.insert("shouldNeverAppear".to_string(), json!(true));
            }
        }

        let synthetic_transforms: &[((FileKind, u32), Transform)] =
            &[((FileKind::Manifest, 0), should_never_run)];

        let mut value = json!({ "formatVersion": 0 });

        assert!(
            migrate_with(
                "schemas/hr.json",
                FileKind::ModelFile,
                &mut value,
                synthetic_transforms,
            )
            .is_none()
        );
        assert!(value.get("shouldNeverAppear").is_none());
    }

    #[test]
    fn build_report_is_empty_for_no_migrated_files() {
        assert!(build_report(Vec::new()).is_empty());
    }

    #[test]
    fn build_report_carries_every_migrated_file_through() {
        fn rename_legacy_field(value: &mut Value) {
            if let Some(object) = value.as_object_mut()
                && let Some(field) = object.remove("legacyName")
            {
                object.insert("name".to_string(), field);
            }
        }
        let synthetic_transforms: &[((FileKind, u32), Transform)] =
            &[((FileKind::ModelFile, 0), rename_legacy_field)];
        let mut value = json!({ "formatVersion": 0, "legacyName": "hr" });
        let migrated = migrate_with(
            "schemas/hr.json",
            FileKind::ModelFile,
            &mut value,
            synthetic_transforms,
        )
        .unwrap();

        let report = build_report(vec![migrated.clone()]);

        assert!(!report.is_empty());
        assert_eq!(report.migrated_files(), [migrated]);
    }
}
