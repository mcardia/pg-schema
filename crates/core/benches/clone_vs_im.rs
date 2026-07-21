//! ADR-011's delegated clone-vs-`im` measurement procedure
//! (specs/undo-history/tasks.md task 4; specs/undo-history/plan.md
//! "Memory strategy"): "implement over plain `Clone` first (KISS); a
//! benchmark task clones a synthetic workspace state sized like the
//! PRD's ~200-table reference model and records time and resident-size
//! figures. If p95 clone time exceeds 5 ms or history at full depth
//! exceeds 200 MB, switch the paired state's collections to the `im`
//! crate ... The benchmark is re-run against the real model when the
//! reverse-engineering performance task lands, and the thresholds
//! re-checked."
//!
//! This file is that re-runnable harness. It is dev-only (`benches/`,
//! `criterion` dev-dependency, `harness = false` — crates/core/Cargo.toml)
//! and never ships in a release build; the synthetic-state builder below
//! is bench-local and built entirely from `WorkspaceState`'s existing
//! public API (`AggregateId`, `Stamp`, `ModelVersion`, `LayoutVersion`),
//! so no production surface was added merely to enable benchmarking.
//!
//! ## Synthetic state
//!
//! [`synthetic_workspace_state`] builds [`MODEL_AGGREGATE_COUNT`] model
//! aggregates (stand-ins for tables/views/functions/…, per the PRD's
//! ~200-table reference database) and a proportional
//! [`LAYOUT_NODE_COUNT`] + [`LAYOUT_EDGE_COUNT`] of layout aggregates
//! (one diagram node per model aggregate, plus roughly 1.5 edges per
//! aggregate — a realistic foreign-key-relationship density for a schema
//! of this size), with realistic-length qualified-name-shaped ids.
//!
//! ## Two measurements, two methodologies
//!
//! - **Time** (the 5 ms p95 threshold): `criterion` measures this — it is
//!   the sanctioned benchmark tool (TESTING.md) and produces the usual
//!   mean/stddev/outlier report. Alongside it, [`sample_clone_p95`] draws
//!   its own raw `Instant`-timed samples and computes a literal p95, since
//!   criterion's standard console report does not itself surface a p95
//!   percentile.
//! - **Memory** (the 200 MB full-history-depth threshold): criterion
//!   measures time only, so this is a separate, self-measured figure.
//!   [`estimate_full_depth_resident_bytes`] documents the methodology
//!   chosen and why — see that function's doc comment. No memory-profiler
//!   crate was added; the estimate is built entirely from
//!   `/proc/self/status` (Linux procfs, already present on every target
//!   machine per AGENTS.md's Wayland-only Linux-desktop scope) and the
//!   standard library.
//!
//! ## Recorded results
//!
//! Measured on the implementing machine, `cargo bench -p pg-schema-core
//! --bench clone_vs_im`, two consecutive runs:
//!
//! | Figure | Threshold | Run 1 | Run 2 |
//! |---|---|---|---|
//! | p95 clone time (300 raw samples) | 5 ms | 22.9 µs | 17.8 µs |
//! | criterion mean (100 samples) | -- | 22.2 µs [22.0, 22.4] µs, 2% outliers | 25.5 µs [24.4, 26.8] µs, 14% outliers |
//! | estimated resident size at 100 entries (full history depth) | 200 MB | 9.45 MB | 9.45 MB |
//!
//! Both figures land roughly two orders of magnitude (time) and about 20x
//! (memory) under their thresholds, consistently across runs. **Decision:
//! both thresholds pass, so the paired state stays over plain `Clone`
//! (ADR-011's KISS-first default) — the `im` crate is not adopted, and no
//! production code changes as a result of this task.** `cargo bench` also
//! prints both figures against their thresholds every time this harness
//! runs, so these numbers are not the only record of a given run; the
//! re-run against the real reverse-engineering model re-checks them.

use std::fs;
use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use pg_schema_core::history::DEFAULT_CAPACITY;
use pg_schema_core::workspace_state::{
    AggregateId, LayoutVersion, ModelVersion, Stamp, WorkspaceState,
};

/// Model aggregates in the synthetic state — the PRD's ~200-table
/// reference model (docs/prd.md: "Reverse-engineer a reference database
/// (~200 tables, ...)").
const MODEL_AGGREGATE_COUNT: usize = 200;

/// One layout node per model aggregate (every table gets a diagram box).
const LAYOUT_NODE_COUNT: usize = MODEL_AGGREGATE_COUNT;

/// Roughly 1.5 edges per model aggregate — a realistic
/// foreign-key-relationship density for a ~200-table schema.
const LAYOUT_EDGE_COUNT: usize = MODEL_AGGREGATE_COUNT * 3 / 2;

/// Number of raw samples [`sample_clone_p95`] draws.
const P95_SAMPLE_COUNT: usize = 300;

/// plan.md's Memory strategy paragraph: "If p95 clone time exceeds 5 ms
/// ... switch ... to the `im` crate."
const CLONE_TIME_THRESHOLD: Duration = Duration::from_millis(5);

/// plan.md's Memory strategy paragraph: "... or history at full depth
/// exceeds 200 MB, switch ...".
const RESIDENT_SIZE_THRESHOLD_BYTES: u64 = 200 * 1024 * 1024;

/// Builds the synthetic `WorkspaceState` this harness measures. See the
/// module docs' "Synthetic state" section for the sizing rationale.
/// Realistic-length ids (qualified-name-shaped strings, not bare
/// integers) so the per-`AggregateId` `String` heap allocation is
/// representative of real table/view/function and diagram node/edge
/// identities rather than under-counting it.
fn synthetic_workspace_state() -> WorkspaceState {
    let model = (0..MODEL_AGGREGATE_COUNT).fold(ModelVersion::new(), |version, i| {
        let id = AggregateId::new(format!(
            "public.customer_order_line_item_detail_table_{i:04}"
        ));
        // A handful of stamp bumps per aggregate, representative of a
        // table that has been edited more than once since the workspace
        // was opened rather than a freshly imported, never-touched one.
        let stamp = Stamp::new(1).next().next();
        version.set(id, stamp)
    });

    let node_ids = (0..LAYOUT_NODE_COUNT).map(|i| {
        AggregateId::new(format!(
            "layout.node.customer_order_line_item_detail_table_{i:04}"
        ))
    });
    let edge_ids = (0..LAYOUT_EDGE_COUNT).map(|i| {
        AggregateId::new(format!(
            "layout.edge.fk_customer_order_line_item_detail_table_{i:04}_to_referenced_table"
        ))
    });
    let layout = node_ids
        .chain(edge_ids)
        .fold(LayoutVersion::new(), |version, id| {
            version.set(id, Stamp::new(1))
        });

    WorkspaceState { model, layout }
}

/// Reads the process's resident set size in bytes from Linux procfs (the
/// `VmRSS` line of `/proc/self/status`). Returns `None` if the file
/// cannot be read or parsed — the caller degrades to reporting the
/// estimate as unavailable rather than failing the benchmark run.
fn resident_size_bytes() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// Estimates the resident-memory cost of retaining a full-depth history
/// of [`DEFAULT_CAPACITY`] entries under the plain-`Clone` strategy.
///
/// **Methodology — RSS delta, not `std::mem::size_of`.** A
/// `std::mem::size_of`-based analytic estimate would only capture the
/// stack-resident portion of a `WorkspaceState` (a handful of pointers,
/// lengths and capacities) and would have to separately reverse-engineer
/// two things it cannot get from `size_of` alone: the heap byte length
/// of every `AggregateId`'s owned `String` buffer, and
/// `BTreeMap<AggregateId, Stamp>`'s internal node-allocation overhead per
/// entry — the latter is not part of `BTreeMap`'s public API or its
/// documented layout, so any analytic multiplier for it would be a guess.
/// Reading the kernel-reported resident set size before and after
/// populating a pre-sized `Vec` with `DEFAULT_CAPACITY` clones of the
/// same synthetic base state sidesteps both problems: it measures what
/// the allocator and kernel actually did, including allocator bookkeeping
/// and fragmentation, which is what "200 MB resident" in the plan
/// actually means. The trade-off is some run-to-run noise from allocator
/// arena behavior (a single-sample RSS delta is not as tight as an
/// allocation-counting profiler would be), which is acceptable here
/// because the comparison is against a threshold an order of magnitude
/// away (200 MB), not a tight budget.
///
/// This uses only `std::fs` and `/proc/self/status` — no memory-profiler
/// crate was added (none is sanctioned for this procedure; see the task
/// brief's "STOP and report the gap" instruction, which does not apply
/// here because this procfs-based approach is sufficient and needs no
/// new dependency).
fn estimate_full_depth_resident_bytes(base: &WorkspaceState) -> Option<u64> {
    let before = resident_size_bytes()?;
    let mut retained = Vec::with_capacity(DEFAULT_CAPACITY);
    for _ in 0..DEFAULT_CAPACITY {
        retained.push(base.clone());
    }
    let after = resident_size_bytes()?;
    // `black_box` stops the release-profile optimizer from treating this
    // loop as dead code and eliding its allocations: nothing here
    // observably reads `retained` otherwise, since the procfs RSS read is
    // opaque to the compiler.
    black_box(&retained);
    Some(after.saturating_sub(before))
}

/// Draws `sample_count` independent, `Instant`-timed clone samples of
/// `state` and returns the 95th-percentile duration (nearest-rank method:
/// 0-based index `ceil(0.95 * sample_count) - 1`) — the literal p95
/// figure the plan's threshold names. Criterion's own report (registered
/// separately below, over the same synthetic state) supplies the
/// mean/stddev/outlier figures; this function exists because criterion's
/// standard console output does not itself surface a p95 percentile.
fn sample_clone_p95(state: &WorkspaceState, sample_count: usize) -> Duration {
    let mut samples: Vec<Duration> = (0..sample_count)
        .map(|_| {
            let start = Instant::now();
            let cloned = black_box(state.clone());
            let elapsed = start.elapsed();
            drop(black_box(cloned));
            elapsed
        })
        .collect();
    samples.sort_unstable();
    let index = ((samples.len() as f64) * 0.95).ceil() as usize;
    samples[(index.max(1) - 1).min(samples.len() - 1)]
}

fn bench_clone(c: &mut Criterion) {
    let state = synthetic_workspace_state();

    // -- Time: p95 sample against the 5 ms threshold --------------------
    let p95 = sample_clone_p95(&state, P95_SAMPLE_COUNT);
    println!(
        "\n[clone-vs-im] p95 clone time over {P95_SAMPLE_COUNT} samples: {p95:?} \
         (threshold: {CLONE_TIME_THRESHOLD:?}) -- {}",
        if p95 <= CLONE_TIME_THRESHOLD {
            "PASSED"
        } else {
            "EXCEEDED"
        }
    );

    // -- Memory: RSS delta at full history depth against 200 MB ---------
    match estimate_full_depth_resident_bytes(&state) {
        Some(delta_bytes) => {
            let delta_mb = delta_bytes as f64 / (1024.0 * 1024.0);
            println!(
                "[clone-vs-im] estimated resident size at {DEFAULT_CAPACITY} entries: \
                 {delta_mb:.2} MB (threshold: 200 MB) -- {}",
                if delta_bytes <= RESIDENT_SIZE_THRESHOLD_BYTES {
                    "PASSED"
                } else {
                    "EXCEEDED"
                }
            );
        }
        None => {
            println!(
                "[clone-vs-im] resident-size estimate unavailable \
                 (could not read /proc/self/status)"
            );
        }
    }

    // -- Criterion's own time report (mean, stddev, outliers) -----------
    c.bench_function("clone_workspace_state_200_tables", |b| {
        b.iter(|| black_box(state.clone()))
    });
}

criterion_group!(benches, bench_clone);
criterion_main!(benches);
