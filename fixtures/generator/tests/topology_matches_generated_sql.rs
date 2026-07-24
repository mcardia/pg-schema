//! Drift guard between [`fixtures_generator::topology`]'s own typed
//! node/edge claims and the SQL text [`fixtures_generator::generate`]
//! actually emits — `specs/diagram-layout/tasks.md` task 15's own
//! live-investigated design: `topology()` duplicates `generate()`'s
//! per-shape FK pattern as data rather than deriving it from `generate()`'s
//! own SQL text (the crate module doc's own "`topology()`" section explains
//! why: `generate()`'s SQL-writing functions are templated string-building,
//! not amenable to also emitting structured data without a much larger
//! refactor). Duplication invites drift, so this file re-derives the exact
//! same independent evidence `tests/coverage.rs` already uses (substring
//! counts over the real generated SQL) and cross-checks `topology()`'s own
//! counts against them — the same technique `tests/drift.rs` uses to keep
//! `generate()` honest against the committed file, applied one level over
//! to keep `topology()` honest against `generate()`.

use fixtures_generator::{TopologyNodeKind, generate, topology};
use std::collections::HashSet;

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

#[test]
fn node_counts_by_kind_match_the_generated_create_statements() {
    let sql = generate();
    let topo = topology();

    let tables = topo
        .nodes
        .iter()
        .filter(|node| node.kind == TopologyNodeKind::Table)
        .count();
    let views = topo
        .nodes
        .iter()
        .filter(|node| node.kind == TopologyNodeKind::View)
        .count();
    let materialized_views = topo
        .nodes
        .iter()
        .filter(|node| node.kind == TopologyNodeKind::MaterializedView)
        .count();

    assert_eq!(tables, count(&sql, "CREATE TABLE "), "table node count");
    assert_eq!(views, count(&sql, "CREATE VIEW "), "view node count");
    assert_eq!(
        materialized_views,
        count(&sql, "CREATE MATERIALIZED VIEW "),
        "materialized view node count"
    );
    assert_eq!(
        topo.nodes.len(),
        tables + views + materialized_views,
        "no other node kind exists"
    );
}

#[test]
fn edge_count_matches_the_generated_references_count() {
    let sql = generate();
    let topo = topology();

    assert_eq!(
        topo.edges.len(),
        count(&sql, "REFERENCES"),
        "every REFERENCES clause in the generated SQL is exactly one topology edge"
    );
}

#[test]
fn edges_into_core_parties_match_the_documented_hub_count() {
    let sql = generate();
    let topo = topology();

    let into_parties = topo
        .edges
        .iter()
        .filter(|edge| edge.to == "core.parties")
        .count();

    assert_eq!(
        into_parties,
        count(&sql, "REFERENCES core.parties"),
        "topology edges into core.parties vs generated REFERENCES core.parties"
    );
    assert_eq!(
        into_parties, 13,
        "10 business _link tables + core.api_keys + ops.events + ops.notifications \
         (tests/coverage.rs's own documented count)"
    );
}

#[test]
fn self_referencing_hierarchy_edges_match_one_per_business_schema() {
    let topo = topology();

    let self_referencing = topo
        .edges
        .iter()
        .filter(|edge| edge.from == edge.to)
        .count();

    assert_eq!(
        self_referencing, 10,
        "one _hierarchy self-FK per business schema (tests/coverage.rs's own \
         '_hierarchy (\\n' count)"
    );
}

#[test]
fn every_edge_endpoint_resolves_to_a_known_node() {
    let topo = topology();
    let known: HashSet<&str> = topo
        .nodes
        .iter()
        .map(|node| node.qualified_name.as_str())
        .collect();

    for edge in &topo.edges {
        assert!(
            known.contains(edge.from.as_str()),
            "edge source {} is not a topology node",
            edge.from
        );
        assert!(
            known.contains(edge.to.as_str()),
            "edge target {} is not a topology node",
            edge.to
        );
    }
}

#[test]
fn node_qualified_names_are_unique() {
    let topo = topology();
    let mut seen: HashSet<&str> = HashSet::new();

    for node in &topo.nodes {
        assert!(
            seen.insert(node.qualified_name.as_str()),
            "duplicate topology node {}",
            node.qualified_name
        );
    }
}

#[test]
fn topology_is_deterministic_across_calls() {
    let first = topology();
    let second = topology();

    assert_eq!(
        first.nodes.len(),
        second.nodes.len(),
        "node count must not vary across calls"
    );
    for (a, b) in first.nodes.iter().zip(second.nodes.iter()) {
        assert_eq!(a.qualified_name, b.qualified_name);
        assert_eq!(a.kind, b.kind);
    }
    for (a, b) in first.edges.iter().zip(second.edges.iter()) {
        assert_eq!(a.from, b.from);
        assert_eq!(a.to, b.to);
    }
}
