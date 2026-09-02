//! Pure Rust view-model logic behind the schema tabs + entity tree bridge
//! (`crate::workspace_model`, `specs/reverse-engineering/tasks.md` task 22):
//! retains the current workspace's imported model (the "genuine gap" this
//! task closes — see `crate::import_wizard`'s own module doc, which now
//! hands a successful `pg_schema_core::reverse_engineering::ImportOutcome`'s
//! real `Vec<SchemaModel>` here instead of letting it drop), and flattens it
//! into the rows the entity tree renders. Mirrors `crate::import_wizard_state`/
//! `crate::view_model`'s own shape and rationale (docs/standards/TESTING.md:
//! "logic lives in Rust view-models per CXX-QT.md") — no `cxx-qt`/Qt
//! dependency anywhere in this file, exactly like those two modules.
//!
//! ## Data-shape decision: one flattened row list, not a `QAbstractItemModel`
//! tree
//!
//! `docs/standards/QT-QML.md`'s own Performance section names the intended
//! shape for "large lists/trees (entity tree, data browsing)": "model/view
//! (`ListView`, `TreeView` with a `QAbstractItemModel` from the bridge) —
//! never `Repeater` over unbounded data." A genuine `QAbstractItemModel` —
//! the type `TreeView` itself requires — needs `index()`/`parent()`
//! overrides that mint fresh, non-root `QModelIndex` values carrying a
//! stable row/parent identity, which Qt's own C++ API provides through
//! `QAbstractItemModel::createIndex(row, column, id)` — a *protected*
//! member. Investigated live against this workspace's pinned `cxx-qt`
//! 0.9.1/`cxx-qt-lib` 0.9.1 (`Cargo.toml`): no `createIndex`/`create_index`
//! binding exists anywhere in either crate's source (confirmed by exhaustive
//! `grep` over both vendored crates — `cxx-qt-gen`'s own generator test
//! corpus, `test_inputs/inheritance.rs`, demonstrates only that
//! `#[base = QAbstractItemModel]` compiles, with stub `data()`/
//! `has_children()` overrides and no `index()`/`parent()` implementation at
//! all), and `crates/ui/src/definitions_model.rs`'s own `QAbstractListModel`
//! precedent exposes no such primitive either. Without `createIndex`, this
//! crate's pinned toolchain cannot construct a correct, non-root
//! `QModelIndex` from Rust, so a real multi-level `QAbstractItemModel` tree
//! is not cleanly buildable here today — exactly the toolchain question this
//! task's own brief asked to investigate live, not a hypothetical.
//!
//! The chosen shape instead: [`WorkspaceModelState`] flattens the whole
//! per-schema hierarchy (schema → entity-kind group → entity) into one
//! ordered [`Vec<TreeRow>`], each row carrying its own `depth` for QML-side
//! indentation. `crate::workspace_model::qobject::WorkspaceModel` exposes
//! this flat list through an ordinary `QAbstractListModel` — the same,
//! already-working mechanism `crate::definitions_model` already uses — bound
//! to a plain `ListView` in QML (`qml/SchemaWorkspace.qml`), never a
//! `Repeater`: this still satisfies QT-QML.md's actual concern (bounded,
//! virtualized rendering over a potentially large row count — a ~200-table
//! import, this feature's own performance target, tasks 18-19) even though
//! it is not the literal `QAbstractItemModel`/`TreeView` pairing that
//! standard's prose names as the default case. "Collapsible per schema"
//! (spec.md's own, only depth of collapse this criterion asks for) is
//! implemented by [`WorkspaceModelState::toggle_schema`] simply omitting a
//! collapsed schema's own child rows from the flattened list and rebuilding
//! it — cheap at this feature's own scale (a few hundred rows at most), and
//! needs no incremental row-diffing machinery YAGNI would not justify here.
//!
//! ## Row grouping: by entity kind, in `docs/reference/model-files.md`'s own
//! field order
//!
//! Each schema's rows are: one `Schema` row, then — for each of the nine
//! top-level entity-array fields the per-schema model file defines
//! (sequences, enum types, domain types, composite types, tables, views,
//! materialized views, functions, procedures), in that document's own field
//! order — one `Group` row (only when that array is non-empty) followed by
//! one `Entity` row per object, in the array's own order (which
//! `docs/reference/model-files.md`'s own "Canonical JSON and vocabulary"
//! convention already fixes as meaningful, so this module never re-sorts
//! it). Grouping by entity kind, rather than flat-alphabetical or ungrouped,
//! is what makes a ~200-table import navigable at all — matching how
//! `psql \d+`/most database tools already present one schema's objects to a
//! DBA. [`super::super::model::SchemaModel`]'s own nine array-accessor
//! methods (`sequences()`, `enum_types()`, …) are read directly, one call
//! per group, rather than introduced as a generic "for every kind" loop:
//! each accessor already exists on a concrete Rust type at compile time
//! (there is no `dyn`/reflection layer over
//! `docs/reference/model-files.md`'s nine entity kinds in this codebase), so
//! nine short, obviously-correct calls are both simpler and more literally
//! traceable back to that reference document than a generic abstraction
//! this module would otherwise have to invent just for its own sake.
//!
//! ## `ExtractionPhase` reused as the group-kind key, not a parallel enum
//!
//! [`pg_schema_core::reverse_engineering::ExtractionPhase`] already
//! enumerates exactly these same nine kinds, in this same order (the wizard
//! progress phases, `crate::import_wizard_state::extraction_phase_message_key`'s
//! own mapping) — reused here as [`group_message_key`]'s own match subject
//! instead of a second, parallel nine-variant enum this module would
//! otherwise have to invent and keep in sync by hand. The two mappings
//! resolve to *different* catalog keys (`import-wizard-phase-*` names a
//! wizard progress phase — "Importing tables…" in spirit; `workspace-tree-*`
//! names a static tree group label — "Tables") because they serve different
//! UI surfaces with different English wording, even though they share the
//! same underlying nine-way classification.

use pg_schema_core::model::SchemaModel;
use pg_schema_core::reverse_engineering::ExtractionPhase;

/// Which of [`TreeRow`]'s three shapes one flattened row is — see the
/// module documentation's "Row grouping" section. `#[repr(i32)]`-compatible
/// by construction (each variant's discriminant is used directly as the
/// bridge's `rowKind` role value, `crate::workspace_model`'s own `data()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// One imported schema — always visible, collapsible.
    Schema = 0,
    /// One non-empty entity-kind group within an expanded schema (e.g.
    /// "Tables").
    Group = 1,
    /// One named object within an expanded schema (a table, a view, …).
    Entity = 2,
}

/// One flattened entity-tree row (module documentation above). Fields
/// outside a row's own `kind` that are not meaningful for that kind (e.g.
/// `group_key` on a `Schema` row) carry a fixed, harmless default rather
/// than an `Option` — the bridge's own `data()` never reads a field the
/// QML delegate does not also branch on for that same `rowKind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub kind: RowKind,
    /// QML-side indentation level: `0` for a `Schema` row, `1` for a
    /// `Group` row, `2` for an `Entity` row.
    pub depth: i32,
    /// The schema or entity name, verbatim from the model — empty for a
    /// `Group` row (module documentation: raw catalog data, not
    /// app-authored prose, so this is never routed through `tr(...)`).
    pub text: String,
    /// The i18n catalog key naming this group's own entity kind
    /// ([`group_message_key`]'s output) — empty for `Schema`/`Entity` rows.
    pub group_key: &'static str,
    /// How many entities this group contains — only meaningful for a
    /// `Group` row.
    pub count: i32,
    /// Whether this schema is currently expanded — only meaningful for a
    /// `Schema` row.
    pub expanded: bool,
    /// Which schema (an index into the retained schema list, and the same
    /// index [`WorkspaceModelState::toggle_schema`] takes) this row
    /// belongs to, regardless of its own `kind`.
    pub schema_index: i32,
    /// Entity-kind slug for context menus (`"table"`, `"view"`, …,
    /// `"schema"` on a schema row) — empty only if a future row kind
    /// has no create/edit target. Matches
    /// `crate::edit_session_state`'s `entity_kind_slug` strings so QML
    /// can pass the value straight into `loadCreate*` / `analyzeDelete`.
    pub entity_kind: &'static str,
}

/// Maps one [`ExtractionPhase`] to the entity tree's own static group-label
/// catalog key — module documentation's "`ExtractionPhase` reused" section.
/// Exhaustive: adding an `ExtractionPhase` variant without adding an arm
/// here is a compile error, the same discipline
/// `crate::import_wizard_state::extraction_phase_message_key` already
/// applies to the identical enum for its own, differently-worded mapping.
pub fn group_message_key(phase: ExtractionPhase) -> &'static str {
    match phase {
        ExtractionPhase::Sequences => "workspace-tree-group-sequences",
        ExtractionPhase::EnumTypes => "workspace-tree-group-enum-types",
        ExtractionPhase::DomainTypes => "workspace-tree-group-domain-types",
        ExtractionPhase::CompositeTypes => "workspace-tree-group-composite-types",
        ExtractionPhase::Tables => "workspace-tree-group-tables",
        ExtractionPhase::Views => "workspace-tree-group-views",
        ExtractionPhase::MaterializedViews => "workspace-tree-group-materialized-views",
        ExtractionPhase::Functions => "workspace-tree-group-functions",
        ExtractionPhase::Procedures => "workspace-tree-group-procedures",
    }
}

/// Context-menu entity-kind slug for one [`ExtractionPhase`] — the same
/// strings `crate::edit_session_state` uses for `loadCreate*` /
/// `analyzeDelete`. Exhaustive over [`ExtractionPhase`] for the same
/// reason [`group_message_key`] is.
pub fn entity_kind_slug_for_phase(phase: ExtractionPhase) -> &'static str {
    match phase {
        ExtractionPhase::Sequences => "sequence",
        ExtractionPhase::EnumTypes => "enum",
        ExtractionPhase::DomainTypes => "domain",
        ExtractionPhase::CompositeTypes => "composite",
        ExtractionPhase::Tables => "table",
        ExtractionPhase::Views => "view",
        ExtractionPhase::MaterializedViews => "materializedView",
        ExtractionPhase::Functions => "function",
        ExtractionPhase::Procedures => "procedure",
    }
}

/// Every key [`group_message_key`] can produce — this module's own "Gate
/// coverage" plug-in point for `crates/ui/tests/i18n_completeness_gate.rs`,
/// mirroring `crate::import_wizard_state::all_phase_message_keys`'s
/// identical rationale: every real call site threads a *computed* key (a
/// bridge role value resolved via `root.tr(model.groupKey)` in QML) to the
/// translation bridge, invisible to that gate's literal-scanning
/// extractors, so this exhaustive enumeration is what the gate folds in
/// instead of a literal call site.
pub fn all_group_message_keys() -> impl Iterator<Item = &'static str> {
    [
        ExtractionPhase::Sequences,
        ExtractionPhase::EnumTypes,
        ExtractionPhase::DomainTypes,
        ExtractionPhase::CompositeTypes,
        ExtractionPhase::Tables,
        ExtractionPhase::Views,
        ExtractionPhase::MaterializedViews,
        ExtractionPhase::Functions,
        ExtractionPhase::Procedures,
    ]
    .into_iter()
    .map(group_message_key)
}

/// Backs the schema tabs + entity tree bridge
/// (`crate::workspace_model::qobject::WorkspaceModel`): the retained "current
/// workspace model" this task's own brief asked for, plus the flattened tree
/// rows and per-schema collapse state derived from it. Starts with no model
/// at all (`has_model() == false`) — this is what drives
/// `qml/main.qml`'s pre-import-empty-state-versus-loaded-workspace switch
/// (`crate::workspace_model`'s own module doc has the full hand-off
/// mechanism).
#[derive(Default)]
pub struct WorkspaceModelState {
    schemas: Vec<SchemaModel>,
    collapsed: std::collections::HashSet<usize>,
    rows: Vec<TreeRow>,
    has_model: bool,
}

impl WorkspaceModelState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the retained model with a freshly imported outcome's
    /// schemas, every schema starting expanded (`collapsed` reset), and
    /// rebuilds the flattened tree rows. Called exactly once per successful
    /// import (`crate::import_wizard`'s own `on_complete` hand-off) — a
    /// second successful import (a later re-import) simply replaces
    /// whatever was retained before, matching this task's own scope: the
    /// domain-level identity-preserving merge service
    /// (`specs/reverse-engineering/tasks.md` task 8,
    /// `pg_schema_core::reverse_engineering::merge`) already exists but is
    /// not wired into re-import UX by this task — that remains a later
    /// feature's concern.
    pub fn set_model(&mut self, schemas: Vec<SchemaModel>) {
        self.schemas = schemas;
        self.collapsed.clear();
        self.has_model = true;
        self.rebuild_rows();
    }

    /// Returns this state to the pre-import empty workspace — Close
    /// project (`specs/project-save-load/tasks.md` task 14).
    pub fn clear(&mut self) {
        self.schemas.clear();
        self.collapsed.clear();
        self.has_model = false;
        self.rebuild_rows();
    }

    /// Whether an import has ever populated this state — drives
    /// `crate::workspace_model::qobject::WorkspaceModel`'s own `hasModel`
    /// qproperty (module documentation).
    pub fn has_model(&self) -> bool {
        self.has_model
    }

    /// Every retained schema's own name, in import order — the tabs list's
    /// data source (`crate::workspace_model`'s own `schemaNames`
    /// qproperty).
    pub fn schema_names(&self) -> impl Iterator<Item = &str> {
        self.schemas.iter().map(|schema| schema.name().as_str())
    }

    /// Every retained schema's own full model, in import order — the "genuine
    /// gap" `specs/diagram-layout/tasks.md` task 24's own brief names (this
    /// state never exposed the `Vec<SchemaModel>` its own `set_model`
    /// consumes back out through any accessor until now): `crate::workspace_model`'s
    /// own `set_model` reads this back, right after storing it above, to
    /// build each schema's own `pg_schema_core::layout::LayoutGraph` via
    /// `LayoutGraph::from_schema_model` — a borrow, not a second, wasteful
    /// clone of potentially large import data.
    pub fn schemas(&self) -> &[SchemaModel] {
        &self.schemas
    }

    /// The flattened tree's current row count — the bridge's own
    /// `rowCount()` override.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The flattened tree's row at `index`, or `None` if out of range — the
    /// bridge's own `data()` override.
    pub fn row(&self, index: usize) -> Option<&TreeRow> {
        self.rows.get(index)
    }

    /// Flips the schema at `schema_index`'s expanded/collapsed state and
    /// rebuilds the flattened rows. Returns `false` (no-op, nothing
    /// rebuilt) for an out-of-range index — the bridge's own
    /// `toggleSchema(schemaIndex)` invokable only fires `beginResetModel`/
    /// `endResetModel` when this returns `true`.
    pub fn toggle_schema(&mut self, schema_index: usize) -> bool {
        if schema_index >= self.schemas.len() {
            return false;
        }
        if !self.collapsed.remove(&schema_index) {
            self.collapsed.insert(schema_index);
        }
        self.rebuild_rows();
        true
    }

    /// Rebuilds `self.rows` from `self.schemas`/`self.collapsed` from
    /// scratch — module documentation's own "cheap at this feature's own
    /// scale" note; called after every structural change
    /// ([`Self::set_model`]/[`Self::toggle_schema`]), never incrementally
    /// patched.
    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        for (schema_index, schema) in self.schemas.iter().enumerate() {
            let expanded = !self.collapsed.contains(&schema_index);
            rows.push(TreeRow {
                kind: RowKind::Schema,
                depth: 0,
                text: schema.name().as_str().to_string(),
                group_key: "",
                count: 0,
                expanded,
                schema_index: schema_index as i32,
                entity_kind: "schema",
            });
            if !expanded {
                continue;
            }
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::Sequences,
                schema.sequences(),
                |s| s.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::EnumTypes,
                schema.enum_types(),
                |e| e.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::DomainTypes,
                schema.domain_types(),
                |d| d.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::CompositeTypes,
                schema.composite_types(),
                |c| c.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::Tables,
                schema.tables(),
                |t| t.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::Views,
                schema.views(),
                |v| v.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::MaterializedViews,
                schema.materialized_views(),
                |m| m.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::Functions,
                schema.functions(),
                |f| f.name().as_str(),
            );
            push_group(
                &mut rows,
                schema_index,
                ExtractionPhase::Procedures,
                schema.procedures(),
                |p| p.name().as_str(),
            );
        }
        self.rows = rows;
    }
}

/// Appends one entity-kind group's rows (module documentation's "Row
/// grouping" section) to `rows`: nothing at all when `items` is empty (an
/// empty entity array never produces a dangling, always-empty group
/// header), otherwise one `Group` row carrying `items.len()` plus one
/// `Entity` row per item, in `items`' own order.
fn push_group<T>(
    rows: &mut Vec<TreeRow>,
    schema_index: usize,
    phase: ExtractionPhase,
    items: &[T],
    name_of: impl Fn(&T) -> &str,
) {
    if items.is_empty() {
        return;
    }
    rows.push(TreeRow {
        kind: RowKind::Group,
        depth: 1,
        text: String::new(),
        group_key: group_message_key(phase),
        count: items.len() as i32,
        expanded: false,
        schema_index: schema_index as i32,
        entity_kind: entity_kind_slug_for_phase(phase),
    });
    for item in items {
        rows.push(TreeRow {
            kind: RowKind::Entity,
            depth: 2,
            text: name_of(item).to_string(),
            group_key: "",
            count: 0,
            expanded: false,
            schema_index: schema_index as i32,
            entity_kind: entity_kind_slug_for_phase(phase),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_schema_core::model::{
        Argument, CompositeType, DataType, DomainType, EntityId, EnumType, Function, Language,
        MaterializedView, ObjectName, ParallelSafety, Procedure, RoutineSecurity, RowSecurity,
        Sequence, SourceCode, Table, View, ViewColumn, Volatility,
    };

    fn id(value: &str) -> EntityId {
        EntityId::new(value).unwrap()
    }

    fn name(value: &str) -> ObjectName {
        ObjectName::new(value).unwrap()
    }

    fn sequence(value: &str) -> Sequence {
        Sequence::new(
            id(&format!("seq_{value}")),
            name(value),
            DataType::new("bigint").unwrap(),
            false,
            1,
            1,
            1,
            9_223_372_036_854_775_807,
            1,
            false,
            None,
            None,
        )
    }

    fn enum_type(value: &str) -> EnumType {
        EnumType::new(
            id(&format!("enm_{value}")),
            name(value),
            vec!["a".to_string(), "b".to_string()],
            None,
        )
    }

    fn domain_type(value: &str) -> DomainType {
        DomainType::new(
            id(&format!("dom_{value}")),
            name(value),
            DataType::new("text").unwrap(),
            None,
            false,
            None,
            vec![],
            None,
        )
    }

    fn composite_type(value: &str) -> CompositeType {
        CompositeType::new(id(&format!("cmp_{value}")), name(value), vec![], None)
    }

    fn table(value: &str) -> Table {
        Table::new(
            id(&format!("tbl_{value}")),
            name(value),
            None,
            false,
            vec![],
            vec![],
            vec![],
            vec![],
            RowSecurity::new(false, false),
            vec![],
            None,
            None,
        )
    }

    fn view(value: &str) -> View {
        View::new(
            id(&format!("vw_{value}")),
            name(value),
            vec![ViewColumn::new(
                name("x"),
                DataType::new("integer").unwrap(),
                None,
            )],
            pg_schema_core::model::Definition::new("SELECT 1").unwrap(),
            vec![],
            None,
            false,
            false,
            None,
        )
    }

    fn materialized_view(value: &str) -> MaterializedView {
        MaterializedView::new(
            id(&format!("mvw_{value}")),
            name(value),
            vec![ViewColumn::new(
                name("x"),
                DataType::new("integer").unwrap(),
                None,
            )],
            pg_schema_core::model::Definition::new("SELECT 1").unwrap(),
            vec![],
            true,
            vec![],
            None,
        )
    }

    fn function(value: &str) -> Function {
        Function::new(
            id(&format!("fn_{value}")),
            name(value),
            Vec::<Argument>::new(),
            DataType::new("integer").unwrap(),
            false,
            Language::new("sql").unwrap(),
            Volatility::Immutable,
            RoutineSecurity::Invoker,
            vec![],
            false,
            ParallelSafety::Safe,
            false,
            100.0,
            0.0,
            SourceCode::new("SELECT 1").unwrap(),
            None,
        )
    }

    fn procedure(value: &str) -> Procedure {
        Procedure::new(
            id(&format!("prc_{value}")),
            name(value),
            Vec::<Argument>::new(),
            Language::new("plpgsql").unwrap(),
            RoutineSecurity::Invoker,
            vec![],
            SourceCode::new("BEGIN END;").unwrap(),
            None,
        )
    }

    // Flat test fixture, one field per `SchemaModel::new` argument this
    // module's own tests need to vary — the same "no cross-field
    // relationship to group away" rationale `crates/core/src/model/
    // table.rs`'s own `Table::new` `#[allow]` states, applied here to a
    // test-only builder mirroring `SchemaModel::new`'s own shape.
    #[allow(clippy::too_many_arguments)]
    fn schema(
        schema_name: &str,
        sequences: Vec<Sequence>,
        enum_types: Vec<EnumType>,
        domain_types: Vec<DomainType>,
        composite_types: Vec<CompositeType>,
        tables: Vec<Table>,
        views: Vec<View>,
        materialized_views: Vec<MaterializedView>,
        functions: Vec<Function>,
        procedures: Vec<Procedure>,
    ) -> SchemaModel {
        SchemaModel::new(
            id(&format!("sch_{schema_name}")),
            name(schema_name),
            None,
            sequences,
            enum_types,
            domain_types,
            composite_types,
            tables,
            views,
            materialized_views,
            functions,
            procedures,
        )
    }

    fn empty_schema(schema_name: &str) -> SchemaModel {
        schema(
            schema_name,
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        )
    }

    // --- Initial state ---------------------------------------------------

    #[test]
    fn a_fresh_state_has_no_model_and_no_rows() {
        let state = WorkspaceModelState::new();

        assert!(!state.has_model());
        assert_eq!(state.row_count(), 0);
        assert_eq!(state.schema_names().count(), 0);
    }

    // --- set_model ---------------------------------------------------------

    #[test]
    fn set_model_marks_has_model_true_and_exposes_schema_names_in_order() {
        let mut state = WorkspaceModelState::new();

        state.set_model(vec![empty_schema("hr"), empty_schema("sales")]);

        assert!(state.has_model());
        let names: Vec<&str> = state.schema_names().collect();
        assert_eq!(names, ["hr", "sales"]);
    }

    #[test]
    fn schemas_returns_the_full_retained_model_in_import_order() {
        let mut state = WorkspaceModelState::new();

        state.set_model(vec![empty_schema("hr"), empty_schema("sales")]);

        let names: Vec<&str> = state
            .schemas()
            .iter()
            .map(|schema| schema.name().as_str())
            .collect();
        assert_eq!(names, ["hr", "sales"]);
    }

    #[test]
    fn clear_returns_to_the_pre_import_empty_workspace() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![empty_schema("hr")]);
        assert!(state.has_model());

        state.clear();

        assert!(!state.has_model());
        assert!(state.schemas().is_empty());
        assert_eq!(state.row_count(), 0);
    }

    #[test]
    fn schemas_is_empty_on_a_fresh_state() {
        let state = WorkspaceModelState::new();

        assert!(state.schemas().is_empty());
    }

    #[test]
    fn an_empty_schema_produces_only_its_own_schema_row() {
        let mut state = WorkspaceModelState::new();

        state.set_model(vec![empty_schema("hr")]);

        assert_eq!(state.row_count(), 1);
        let row = state.row(0).unwrap();
        assert_eq!(row.kind, RowKind::Schema);
        assert_eq!(row.depth, 0);
        assert_eq!(row.text, "hr");
        assert!(row.expanded, "a freshly imported schema starts expanded");
        assert_eq!(row.schema_index, 0);
        assert_eq!(row.entity_kind, "schema");
    }

    #[test]
    fn entity_and_group_rows_carry_an_entity_kind_slug() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![schema(
            "hr",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table("t1")],
            vec![view("v1")],
            vec![],
            vec![],
            vec![],
        )]);

        let kinds: Vec<(&str, RowKind, &str)> = (0..state.row_count())
            .map(|i| {
                let row = state.row(i).unwrap();
                (row.entity_kind, row.kind, row.text.as_str())
            })
            .collect();

        assert_eq!(
            kinds,
            vec![
                ("schema", RowKind::Schema, "hr"),
                ("table", RowKind::Group, ""),
                ("table", RowKind::Entity, "t1"),
                ("view", RowKind::Group, ""),
                ("view", RowKind::Entity, "v1"),
            ]
        );
    }

    #[test]
    fn a_schema_with_every_entity_kind_produces_one_group_per_kind_in_model_files_order() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![schema(
            "hr",
            vec![sequence("s1")],
            vec![enum_type("e1")],
            vec![domain_type("d1")],
            vec![composite_type("c1")],
            vec![table("t1"), table("t2")],
            vec![view("v1")],
            vec![materialized_view("mv1")],
            vec![function("f1")],
            vec![procedure("p1")],
        )]);

        // 1 schema row + 9 group rows + (1+1+1+1+2+1+1+1+1) entity rows = 20.
        assert_eq!(state.row_count(), 20);

        let kinds_and_texts: Vec<(RowKind, i32, String, &'static str, i32)> = (0..state
            .row_count())
            .map(|i| {
                let row = state.row(i).unwrap();
                (
                    row.kind,
                    row.depth,
                    row.text.clone(),
                    row.group_key,
                    row.count,
                )
            })
            .collect();

        assert_eq!(
            kinds_and_texts,
            vec![
                (RowKind::Schema, 0, "hr".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-sequences",
                    1
                ),
                (RowKind::Entity, 2, "s1".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-enum-types",
                    1
                ),
                (RowKind::Entity, 2, "e1".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-domain-types",
                    1
                ),
                (RowKind::Entity, 2, "d1".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-composite-types",
                    1
                ),
                (RowKind::Entity, 2, "c1".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-tables",
                    2
                ),
                (RowKind::Entity, 2, "t1".to_string(), "", 0),
                (RowKind::Entity, 2, "t2".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-views",
                    1
                ),
                (RowKind::Entity, 2, "v1".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-materialized-views",
                    1
                ),
                (RowKind::Entity, 2, "mv1".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-functions",
                    1
                ),
                (RowKind::Entity, 2, "f1".to_string(), "", 0),
                (
                    RowKind::Group,
                    1,
                    "".to_string(),
                    "workspace-tree-group-procedures",
                    1
                ),
                (RowKind::Entity, 2, "p1".to_string(), "", 0),
            ]
        );
    }

    #[test]
    fn every_row_of_a_single_schema_import_carries_schema_index_zero() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![schema(
            "hr",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table("t1")],
            vec![],
            vec![],
            vec![],
            vec![],
        )]);

        for i in 0..state.row_count() {
            assert_eq!(state.row(i).unwrap().schema_index, 0);
        }
    }

    #[test]
    fn a_second_schema_rows_carry_schema_index_one() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![
            schema(
                "hr",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![table("t1")],
                vec![],
                vec![],
                vec![],
                vec![],
            ),
            schema(
                "sales",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![table("t2")],
                vec![],
                vec![],
                vec![],
                vec![],
            ),
        ]);

        // hr: schema row + table group + one table row = 3 rows (indices 0..3)
        assert_eq!(state.row(0).unwrap().schema_index, 0);
        assert_eq!(state.row(1).unwrap().schema_index, 0);
        assert_eq!(state.row(2).unwrap().schema_index, 0);
        assert_eq!(state.row(3).unwrap().kind, RowKind::Schema);
        assert_eq!(state.row(3).unwrap().text, "sales");
        assert_eq!(state.row(3).unwrap().schema_index, 1);
        assert_eq!(state.row(4).unwrap().schema_index, 1);
        assert_eq!(state.row(5).unwrap().schema_index, 1);
    }

    #[test]
    fn set_model_called_again_replaces_the_previous_retained_model_entirely() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![empty_schema("old")]);

        state.set_model(vec![empty_schema("new1"), empty_schema("new2")]);

        let names: Vec<&str> = state.schema_names().collect();
        assert_eq!(names, ["new1", "new2"]);
    }

    #[test]
    fn set_model_resets_any_prior_collapse_state() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![schema(
            "hr",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table("t1")],
            vec![],
            vec![],
            vec![],
            vec![],
        )]);
        state.toggle_schema(0);
        assert!(!state.row(0).unwrap().expanded);

        state.set_model(vec![schema(
            "hr",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table("t1")],
            vec![],
            vec![],
            vec![],
            vec![],
        )]);

        assert!(
            state.row(0).unwrap().expanded,
            "a fresh import must start every schema expanded again"
        );
    }

    // --- toggle_schema -------------------------------------------------

    #[test]
    fn toggling_a_schema_collapses_its_own_child_rows_but_keeps_its_own_row() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![schema(
            "hr",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table("t1"), table("t2")],
            vec![],
            vec![],
            vec![],
            vec![],
        )]);
        assert_eq!(state.row_count(), 4); // schema + group + 2 tables

        let changed = state.toggle_schema(0);

        assert!(changed);
        assert_eq!(state.row_count(), 1, "only the schema row itself remains");
        assert!(!state.row(0).unwrap().expanded);
    }

    #[test]
    fn toggling_a_collapsed_schema_again_re_expands_it() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![schema(
            "hr",
            vec![],
            vec![],
            vec![],
            vec![],
            vec![table("t1")],
            vec![],
            vec![],
            vec![],
            vec![],
        )]);
        state.toggle_schema(0);

        state.toggle_schema(0);

        assert_eq!(state.row_count(), 3); // schema + group + 1 table
        assert!(state.row(0).unwrap().expanded);
    }

    #[test]
    fn toggling_one_schema_never_affects_a_sibling_schemas_own_expansion() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![
            schema(
                "hr",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![table("t1")],
                vec![],
                vec![],
                vec![],
                vec![],
            ),
            schema(
                "sales",
                vec![],
                vec![],
                vec![],
                vec![],
                vec![table("t2")],
                vec![],
                vec![],
                vec![],
                vec![],
            ),
        ]);

        state.toggle_schema(0);

        // hr collapsed to just its own row (1); sales stays fully expanded
        // (schema + group + 1 table = 3).
        assert_eq!(state.row_count(), 4);
        assert!(!state.row(0).unwrap().expanded);
        let sales_row = (0..state.row_count())
            .map(|i| state.row(i).unwrap())
            .find(|row| row.kind == RowKind::Schema && row.text == "sales")
            .unwrap();
        assert!(sales_row.expanded);
    }

    #[test]
    fn toggling_an_out_of_range_schema_index_is_a_harmless_no_op() {
        let mut state = WorkspaceModelState::new();
        state.set_model(vec![empty_schema("hr")]);

        let changed = state.toggle_schema(5);

        assert!(!changed);
        assert_eq!(state.row_count(), 1);
    }

    // --- group_message_key / all_group_message_keys ---------------------

    #[test]
    fn group_message_key_covers_every_phase_with_a_distinct_key() {
        let keys: std::collections::BTreeSet<&str> = all_group_message_keys().collect();
        assert_eq!(keys.len(), 9, "nine entity kinds, nine distinct keys");
        assert_eq!(
            group_message_key(ExtractionPhase::Tables),
            "workspace-tree-group-tables"
        );
        assert_eq!(
            group_message_key(ExtractionPhase::Procedures),
            "workspace-tree-group-procedures"
        );
    }
}
