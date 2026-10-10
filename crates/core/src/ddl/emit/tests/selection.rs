//! Generation scopes ([`filter_selection`], `specs/ddl-generation/tasks.md`
//! task 15): each script is a full generation narrowed to a scope, then
//! ordered and emitted; each notice is labelled as its subject.

use super::*;
use crate::ddl::{EmptyScope, Scope, Warning, WarningKind, filter_selection};

/// `"<kind> <schema>.[<table>.]<name>"`.
fn identity_label(identity: &EntityIdentity) -> String {
    let table = identity
        .parent_table()
        .map(|table| format!("{}.", table.as_str()))
        .unwrap_or_default();
    format!(
        "{:?} {}.{table}{}",
        identity.kind(),
        identity.schema().as_str(),
        identity.name().as_str()
    )
}

fn notice_label(notice: &Warning) -> String {
    assert_eq!(notice.kind(), WarningKind::AssumedToExist);
    identity_label(notice.subject())
}

/// The script and notice labels of `scope` over the full generation of
/// `target` and `extensions`.
fn scoped(
    target: &[SchemaModel],
    extensions: &[Extension],
    scope: &Scope,
) -> Result<(String, Vec<String>), EmptyScope> {
    let full = diff(&[], &[], target, extensions);
    let (selected, notices) = filter_selection(full, scope, target, extensions)?;
    let ordered = order(selected, &[], &[], target, extensions).unwrap();
    Ok((
        emit(&ordered, &[], &[], target, extensions),
        notices.iter().map(notice_label).collect(),
    ))
}

/// The identities of the full generation's changes labelled `labels`.
fn selection(target: &[SchemaModel], extensions: &[Extension], labels: &[&str]) -> Scope {
    let full = diff(&[], &[], target, extensions);
    Scope::Selection(
        labels
            .iter()
            .map(|wanted| {
                full.changes()
                    .iter()
                    .map(Change::identity)
                    .find(|identity| identity_label(identity) == *wanted)
                    .unwrap_or_else(|| panic!("{wanted} is not in the full generation"))
                    .clone()
            })
            .collect(),
    )
}

fn customer() -> Table {
    keyed_table(
        "customer",
        vec![column("id", "integer")],
        vec![constraint(
            "customer_pkey",
            ConstraintKind::PrimaryKey {
                columns: strings(&["id"]),
                include: vec![],
                deferrability: Deferrability::NotDeferrable,
            },
        )],
        vec![],
    )
}

fn orders() -> Table {
    keyed_table(
        "orders",
        vec![column("id", "integer"), column("customer_id", "integer")],
        vec![constraint(
            "orders_customer_fk",
            foreign_key(
                &["customer_id"],
                "app.customer",
                &["id"],
                DeleteAction::NoAction,
                ReferentialAction::NoAction,
                MatchType::Simple,
            ),
        )],
        vec![index(
            "orders_customer_idx",
            false,
            "btree",
            vec![on("customer_id")],
        )],
    )
}

fn citext() -> Extension {
    citext_in("app")
}

fn citext_in(install_schema: &str) -> Extension {
    Extension::new(
        id("ext_citext"),
        name("citext"),
        ExtensionVersion::new("1.6").unwrap(),
        true,
        reference(install_schema),
        None,
    )
}

/// `app` holding `customer`, `orders` (a foreign key to `customer`, an
/// index), and a view `open_orders` reading `orders`; `audit` holding
/// `log`.
fn shop() -> Vec<SchemaModel> {
    vec![
        holding(
            "app",
            vec![customer(), orders()],
            vec![view(
                "open_orders",
                vec![view_column("id", "integer", None)],
                "SELECT orders.id FROM app.orders",
                &["app.orders"],
                (None, false, false),
                None,
            )],
            vec![],
            vec![],
            vec![],
        ),
        schema(
            "audit",
            None,
            vec![table("log", vec![column("id", "integer")])],
        ),
    ]
}

#[test]
fn a_selected_table_is_emitted_with_its_members_and_assumes_what_they_need() {
    let model = shop();
    let extensions = [citext()];
    let scope = selection(&model, &extensions, &["Table app.orders"]);
    let (script, notices) = scoped(&model, &extensions, &scope).unwrap();
    insta::assert_snapshot!(script, @r"
    CREATE TABLE app.orders (id integer, customer_id integer);
    ALTER TABLE app.orders ADD CONSTRAINT orders_customer_fk FOREIGN KEY (customer_id) REFERENCES app.customer(id);
    CREATE INDEX orders_customer_idx ON app.orders USING btree (customer_id);
    ");
    assert_eq!(
        notices,
        [
            "Schema app.app",
            "Constraint app.customer.customer_pkey",
            "Extension app.citext",
        ]
    );
}

#[test]
fn a_schema_scope_emits_the_schema_and_its_members_but_no_extension() {
    let model = shop();
    let extensions = [citext_in("audit")];
    let scope = Scope::Schema(name("audit"));
    let (script, notices) = scoped(&model, &extensions, &scope).unwrap();
    insta::assert_snapshot!(script, @r"
    CREATE SCHEMA IF NOT EXISTS audit;
    CREATE TABLE audit.log (id integer);
    ");
    assert_eq!(notices, ["Extension audit.citext"]);
}

#[test]
fn a_selected_member_alone_assumes_its_table_and_not_each_of_its_columns() {
    let model = shop();
    let scope = selection(&model, &[], &["Index app.orders.orders_customer_idx"]);
    let (script, notices) = scoped(&model, &[], &scope).unwrap();
    insta::assert_snapshot!(script, @"CREATE INDEX orders_customer_idx ON app.orders USING btree (customer_id);");
    assert_eq!(notices, ["Table app.orders"]);
}

#[test]
fn a_view_selected_with_what_it_reads_assumes_only_what_lies_outside() {
    let model = shop();
    let scope = selection(&model, &[], &["View app.open_orders", "Table app.orders"]);
    let (script, notices) = scoped(&model, &[], &scope).unwrap();
    insta::assert_snapshot!(script, @r"
    CREATE TABLE app.orders (id integer, customer_id integer);
    ALTER TABLE app.orders ADD CONSTRAINT orders_customer_fk FOREIGN KEY (customer_id) REFERENCES app.customer(id);
    CREATE INDEX orders_customer_idx ON app.orders USING btree (customer_id);
    CREATE VIEW app.open_orders AS
    SELECT orders.id FROM app.orders;
    ");
    assert_eq!(
        notices,
        ["Schema app.app", "Constraint app.customer.customer_pkey"]
    );
}

#[test]
fn a_selected_materialized_view_carries_its_indexes_and_an_index_alone_assumes_it() {
    let totals = MaterializedView::new(
        id("mv_totals"),
        name("totals"),
        vec![view_column("id", "integer", None)],
        definition("SELECT 1 AS id"),
        vec![],
        true,
        vec![index("totals_id_idx", true, "btree", vec![on("id")])],
        None,
    );
    let model = [holding("app", vec![], vec![], vec![totals], vec![], vec![])];
    let whole = selection(&model, &[], &["MaterializedView app.totals"]);
    let (script, notices) = scoped(&model, &[], &whole).unwrap();
    insta::assert_snapshot!(script, @r"
    CREATE MATERIALIZED VIEW app.totals AS
    SELECT 1 AS id;
    CREATE UNIQUE INDEX totals_id_idx ON app.totals USING btree (id);
    ");
    assert_eq!(notices, ["Schema app.app"]);
    let index_alone = selection(&model, &[], &["Index app.totals.totals_id_idx"]);
    let (script, notices) = scoped(&model, &[], &index_alone).unwrap();
    insta::assert_snapshot!(script, @"CREATE UNIQUE INDEX totals_id_idx ON app.totals USING btree (id);");
    assert_eq!(notices, ["MaterializedView app.totals"]);
}

#[test]
fn notices_name_each_prerequisite_once_in_change_order() {
    let model = shop();
    let scope = selection(
        &model,
        &[],
        &[
            "View app.open_orders",
            "Index app.orders.orders_customer_idx",
            "Column app.customer.id",
        ],
    );
    let (_, notices) = scoped(&model, &[], &scope).unwrap();
    assert_eq!(
        notices,
        ["Schema app.app", "Table app.customer", "Table app.orders"]
    );
}

#[test]
fn an_owned_sequence_and_its_owning_column_assume_each_other() {
    let item = table(
        "item",
        vec![ruled_column(
            "id",
            "bigint",
            ColumnGenerationRule::DefaultExpression(
                "nextval('app.item_id_seq'::regclass)".to_owned(),
            ),
        )],
    );
    let model = [typed_schema(
        "app",
        vec![standalone_sequence(
            "item_id_seq",
            Some("app.item.id"),
            None,
        )],
        vec![],
        vec![],
        vec![],
        vec![item],
    )];
    let sequence_alone = selection(&model, &[], &["Sequence app.item_id_seq"]);
    let (_, notices) = scoped(&model, &[], &sequence_alone).unwrap();
    assert_eq!(notices, ["Schema app.app", "Column app.item.id"]);
    let column_alone = selection(&model, &[], &["Column app.item.id"]);
    let (_, notices) = scoped(&model, &[], &column_alone).unwrap();
    assert_eq!(notices, ["Sequence app.item_id_seq", "Table app.item"]);
}

#[test]
fn the_whole_model_scope_keeps_every_change_and_assumes_nothing() {
    let model = shop();
    let extensions = [citext()];
    let full = diff(&[], &[], &model, &extensions);
    let (selected, notices) =
        filter_selection(full.clone(), &Scope::WholeModel, &model, &extensions).unwrap();
    assert_eq!(selected, full);
    assert!(notices.is_empty());
}

#[test]
fn a_scope_holding_no_change_is_an_empty_scope() {
    let model = shop();
    assert_eq!(scoped(&[], &[], &Scope::WholeModel), Err(EmptyScope));
    assert_eq!(
        scoped(&model, &[], &Scope::Selection(vec![])),
        Err(EmptyScope)
    );
    assert_eq!(
        scoped(&model, &[], &Scope::Schema(name("missing"))),
        Err(EmptyScope)
    );
    let stale =
        EntityIdentity::new(id("tbl_gone"), name("app"), name("gone"), EntityKind::Table).unwrap();
    assert_eq!(
        scoped(&model, &[], &Scope::Selection(vec![stale])),
        Err(EmptyScope)
    );
}

#[test]
fn an_extension_selected_alone_assumes_its_install_schema() {
    let model = shop();
    let extension_alone = selection(&model, &[citext()], &["Extension app.citext"]);
    let (script, notices) = scoped(&model, &[citext()], &extension_alone).unwrap();
    insta::assert_snapshot!(script, @"CREATE EXTENSION IF NOT EXISTS citext WITH SCHEMA app VERSION '1.6';");
    assert_eq!(notices, ["Schema app.app"]);
}

#[test]
fn a_kept_change_keeps_its_warnings_and_a_left_out_one_takes_its_own() {
    let renamed = |table_name: &str| {
        Table::new(
            id("tbl_shared"),
            name(table_name),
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
    };
    let base = [schema(
        "app",
        None,
        vec![renamed("before"), table("dropped", vec![])],
    )];
    let target = [schema(
        "app",
        None,
        vec![renamed("after"), table("added", vec![])],
    )];
    let full = diff(&base, &[], &target, &[]);
    let kinds = |change_set: &ChangeSet| -> Vec<(WarningKind, String)> {
        change_set
            .warnings()
            .iter()
            .map(|warning| (warning.kind(), identity_label(warning.subject())))
            .collect()
    };
    assert_eq!(
        kinds(&full),
        [
            (
                WarningKind::IdentityReconciled,
                "Table app.after".to_owned()
            ),
            (
                WarningKind::DropAddAmbiguity,
                "Table app.dropped".to_owned()
            ),
        ]
    );
    let pick = |wanted: &str| {
        let identity = full
            .changes()
            .iter()
            .map(Change::identity)
            .find(|identity| identity_label(identity) == wanted)
            .unwrap()
            .clone();
        let (selected, _) = filter_selection(
            full.clone(),
            &Scope::Selection(vec![identity]),
            &target,
            &[],
        )
        .unwrap();
        kinds(&selected)
    };
    assert_eq!(
        pick("Table app.after"),
        [(
            WarningKind::IdentityReconciled,
            "Table app.after".to_owned()
        )]
    );
    assert_eq!(
        pick("Table app.dropped"),
        [(
            WarningKind::DropAddAmbiguity,
            "Table app.dropped".to_owned()
        )]
    );
    assert_eq!(pick("Table app.added"), []);
}
