//! Regression harness — `specs/diagram-layout/tasks.md` task 16: the
//! actual CI-facing gate a future change to the placement/routing/nudging
//! engines has to pass, built on top of task 15's own calibration module
//! ([`super::calibration`]). Where [`super::calibration`]'s own
//! self-verifying test
//! (`calibration_run_matches_the_recorded_calibrated_values`) asserts a
//! live pipeline run against the *exact* recorded numbers — proving
//! today's engines still reproduce the frozen baseline, on this machine,
//! this toolchain, right now, and nothing more — this module asserts
//! something different and additive: that a live run does not get *worse*
//! than that baseline, tolerating the kinds of harmless noise an
//! exact-equality check cannot: floating-point rounding, cross-platform
//! or cross-toolchain summation-order differences, and a legitimately
//! improved algorithm that produces fewer crossings or bends than the
//! baseline recorded.
//!
//! ## Why a sibling module, not more code in `calibration.rs`
//!
//! [`super::calibration`]'s own job is "what did we measure and record";
//! this module's job is "does a fresh run still pass the bar" — related
//! but distinct concerns, matching this project's own one-task-one-file
//! precedent (every prior `specs/diagram-layout/tasks.md` task landed in
//! its own module). This module reuses [`super::calibration`]'s graph
//! builders, [`super::calibration::run_pipeline`], and the four calibrated
//! constants directly rather than duplicating any of that logic.
//!
//! ## Why `pub(super)` on the calibration items this module needs
//!
//! [`super::calibration`]'s own items this module reuses (the four graph
//! builders, `run_pipeline`, `CalibratedRun`, and the four calibrated
//! constants) were private to that module before this task. The minimal,
//! additive change that lets a sibling module reuse them without
//! restructuring or duplicating `calibration.rs`'s own logic is
//! `pub(super)`: visible to `calibration`'s parent module (`super`, i.e.
//! `crate::layout`) and every descendant of it — exactly
//! `crate::layout::calibration` and `crate::layout::regression_harness`
//! (this module), nothing wider. `pub(crate)` would also compile, but
//! `pub(super)` is the tighter, least-privilege choice: nothing outside
//! `crate::layout` has any business reaching into a fixture-calibration
//! helper module, so there is no reason to make these items crate-wide.
//!
//! ## The gating policy — "must not exceed" for the two integer metrics,
//! ## a percentage tolerance for path length
//!
//! [`QualityMetrics`] has three fields, and this module gates each one
//! independently — spec.md's own acceptance criterion is plural ("quality
//! metrics ... stay within the regression harness thresholds"), not a
//! single combined score, and this harness honors that literally:
//!
//! - **`crossing_count` / `bend_count`** (plain `usize`): both are exact
//!   integer counts of a deterministic pipeline over a fixed graph —
//!   [`super::calibration`]'s own `*_pipeline_is_deterministic` tests
//!   already establish that re-running the same graph through the same
//!   pipeline reproduces the same count every time, since integer
//!   counting has no rounding or platform-dependent associativity to
//!   introduce noise. There is therefore no tolerance to reason about:
//!   the policy is simply "the candidate run's count must not exceed the
//!   calibrated baseline's count" — equal or lower always passes (a
//!   genuinely improved algorithm that finds fewer crossings or bends is
//!   welcome, not penalized), and strictly higher is, by definition, the
//!   quality regression this gate exists to catch.
//! - **`total_path_length`** (`f64`, summed from axis-aligned segment
//!   lengths via [`super::metrics::ConnectorPath::length`]'s own
//!   [`f64::hypot`] calls): no transcendentals beyond `hypot` itself, so
//!   exact bit-for-bit reproduction is plausible on one machine/toolchain
//!   (task 15's own module docs, "Calibrated values") but is exactly what
//!   task 15's own cascade review flagged as unsafe to gate on with exact
//!   equality across different ones — `hypot`'s internal overflow-
//!   avoidance scaling can differ by a handful of ULPs between libm
//!   implementations, and summation order across a few hundred segments
//!   can shift the last bit or two of the total. This module gates
//!   `total_path_length` with [`TOTAL_PATH_LENGTH_TOLERANCE`]: the
//!   candidate run's total must not exceed
//!   `baseline * (1.0 + TOTAL_PATH_LENGTH_TOLERANCE)`. See that constant's
//!   own doc comment for the specific figure and why it was chosen.
//!
//! ## If this harness ever needs recalibrating
//!
//! A deliberate, reviewed algorithm improvement (e.g. a smarter nudging
//! heuristic that legitimately produces shorter or straighter routes, or
//! a placement change that reduces genuine crossings) will change what a
//! live [`super::calibration::run_pipeline`] run produces, and that is a
//! desired outcome this gate must not block. When that happens, the fix
//! is to re-run task 15's own calibration and update
//! [`super::calibration::ACME_CALIBRATED`] and its three siblings (and
//! the "Calibrated values" doc table alongside them) to the new, better
//! numbers — never to loosen [`TOTAL_PATH_LENGTH_TOLERANCE`] or relax the
//! integer "must not exceed" policy to paper over a result this module
//! flags. A tolerance widened to silence a real finding stops being a
//! regression gate at all; recalibration belongs with the numbers it
//! changes, not with the harness that checks them.

use super::calibration::{
    ACME_CALIBRATED, LARGE_CALIBRATED, MEDIUM_CALIBRATED, RLS_HEAVY_CALIBRATED, acme_graph,
    large_graph, medium_graph, rls_heavy_graph, run_pipeline,
};
use super::metrics::QualityMetrics;

/// The maximum fraction by which a live run's `total_path_length` may
/// exceed the calibrated baseline before this harness treats it as a
/// regression (module docs, "The gating policy"). 0.1% (`0.001`).
///
/// Chosen to sit far above realistic floating-point noise and far below
/// any realistic routing-quality regression, at both ends of this
/// harness's own calibrated range ([`super::calibration`]'s own
/// "Calibrated values" table: `fixtures/acme.sql`'s 2824.7965249199824 up
/// to `fixtures/large.sql`'s 212083.8059613063):
///
/// - **Noise floor**: a sum of a few hundred [`f64::hypot`] calls
///   accumulates at most a handful of ULPs of relative error (`f64`'s own
///   machine epsilon is ~2.22e-16; even a generous 1000x amplification
///   from summation-order and libm `hypot` implementation differences
///   across platforms stays around 1e-13 relative) — roughly nine orders
///   of magnitude below `0.001`.
/// - **Regression floor**: this calibration's own uniform node footprint
///   (160.0 wide, 100.0 tall) and separation constants (220.0 between
///   same-layer node centres, 160.0 between layers) mean even the
///   smallest realistic extra detour a genuine routing regression could
///   introduce is on the order of tens to hundreds of logical units. On
///   the smallest fixture (`acme`, 2824.7965249199824 total), `0.1%` is
///   ~2.82 units — far tighter than any single realistic detour, so a
///   real regression on even one connector is very unlikely to hide
///   inside this margin. On the largest fixture (`large`,
///   212083.8059613063 total), `0.1%` is ~212 units, a low-single-digit
///   fraction of one node's own footprint — and a genuine algorithm-level
///   regression realistically shifts many connectors at once, not one, so
///   its cumulative effect on the total comfortably clears this margin.
///
/// A percentage rather than a fixed absolute epsilon, because the four
/// fixtures' baselines span nearly two orders of magnitude (2824.80 to
/// 212083.81): a single fixed epsilon tight enough for `acme` would be far
/// too loose for `large`, and one loose enough to clear noise on `large`
/// would swallow a real regression on `acme`.
const TOTAL_PATH_LENGTH_TOLERANCE: f64 = 0.001;

/// Every human-readable reason `candidate` regresses past `baseline` under
/// this harness's own gating policy (module docs, "The gating policy") —
/// empty when `candidate` is at or better than `baseline` on every metric.
/// A `Vec` rather than a first-failure `Result` so a single regression run
/// reports every offending metric at once, not just whichever is checked
/// first.
fn quality_gate_violations(baseline: QualityMetrics, candidate: QualityMetrics) -> Vec<String> {
    let mut violations = Vec::new();

    if candidate.crossing_count > baseline.crossing_count {
        violations.push(format!(
            "crossing_count regressed: baseline {}, got {}",
            baseline.crossing_count, candidate.crossing_count
        ));
    }
    if candidate.bend_count > baseline.bend_count {
        violations.push(format!(
            "bend_count regressed: baseline {}, got {}",
            baseline.bend_count, candidate.bend_count
        ));
    }

    let allowed_path_length = baseline.total_path_length * (1.0 + TOTAL_PATH_LENGTH_TOLERANCE);
    if candidate.total_path_length > allowed_path_length {
        violations.push(format!(
            "total_path_length regressed beyond the {:.1}% tolerance: baseline {}, allowed up \
             to {}, got {}",
            TOTAL_PATH_LENGTH_TOLERANCE * 100.0,
            baseline.total_path_length,
            allowed_path_length,
            candidate.total_path_length
        ));
    }

    violations
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(crossing_count: usize, bend_count: usize, total_path_length: f64) -> QualityMetrics {
        QualityMetrics {
            crossing_count,
            bend_count,
            total_path_length,
        }
    }

    // --- quality_gate_violations: the gate's own decision logic, proven
    // --- directly against synthetic metrics before it is ever trusted
    // --- against a real pipeline run below. This is the load-bearing,
    // --- non-vacuity proof this task's own brief calls for: each
    // --- "regressed" test below constructs a candidate that is genuinely
    // --- worse than the baseline and confirms the gate actually reports
    // --- it, not just that the pass-case tests happen to see an empty
    // --- Vec.

    #[test]
    fn identical_metrics_pass_with_no_violations() {
        let baseline = metrics(5, 7, 1000.0);
        assert!(quality_gate_violations(baseline, baseline).is_empty());
    }

    #[test]
    fn strictly_better_metrics_on_every_axis_pass_with_no_violations() {
        let baseline = metrics(5, 7, 1000.0);
        let candidate = metrics(4, 6, 900.0);
        assert!(quality_gate_violations(baseline, candidate).is_empty());
    }

    #[test]
    fn one_extra_crossing_is_flagged_as_a_violation() {
        let baseline = metrics(5, 7, 1000.0);
        let candidate = metrics(6, 7, 1000.0);
        let violations = quality_gate_violations(baseline, candidate);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("crossing_count"));
    }

    #[test]
    fn one_extra_bend_is_flagged_as_a_violation() {
        let baseline = metrics(5, 7, 1000.0);
        let candidate = metrics(5, 8, 1000.0);
        let violations = quality_gate_violations(baseline, candidate);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("bend_count"));
    }

    #[test]
    fn total_path_length_exceeding_the_tolerance_is_flagged_as_a_violation() {
        let baseline = metrics(5, 7, 1000.0);
        // 1% growth: ten times over the 0.1% tolerance.
        let candidate = metrics(5, 7, 1010.0);
        let violations = quality_gate_violations(baseline, candidate);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains("total_path_length"));
    }

    #[test]
    fn total_path_length_within_the_tolerance_passes() {
        let baseline = metrics(5, 7, 1000.0);
        // 0.05% growth: half the 0.1% tolerance.
        let candidate = metrics(5, 7, 1000.5);
        assert!(quality_gate_violations(baseline, candidate).is_empty());
    }

    #[test]
    fn total_path_length_exactly_at_the_tolerance_boundary_passes() {
        let baseline = metrics(5, 7, 1000.0);
        let candidate = metrics(5, 7, 1000.0 * (1.0 + TOTAL_PATH_LENGTH_TOLERANCE));
        assert!(quality_gate_violations(baseline, candidate).is_empty());
    }

    #[test]
    fn regressions_on_every_metric_are_all_reported_together() {
        // A candidate that is genuinely worse than the baseline on all
        // three axes at once must fail the gate with all three reasons,
        // not silently pass or stop at the first offender.
        let baseline = metrics(5, 7, 1000.0);
        let candidate = metrics(6, 8, 1010.0);
        let violations = quality_gate_violations(baseline, candidate);
        assert_eq!(
            violations.len(),
            3,
            "expected one violation per regressed metric: {violations:?}"
        );
        assert!(violations.iter().any(|v| v.contains("crossing_count")));
        assert!(violations.iter().any(|v| v.contains("bend_count")));
        assert!(violations.iter().any(|v| v.contains("total_path_length")));
    }

    // --- the actual regression gate: a live pipeline run over each
    // --- reference fixture (reusing super::calibration's own graph
    // --- builders and run_pipeline, module docs) must not regress past
    // --- that fixture's own calibrated baseline. On its own this test
    // --- would pass even against a vacuous always-empty gate (the
    // --- calibrated values are, by construction, exactly what a live run
    // --- reproduces) — the synthetic tests above are what prove the gate
    // --- actually detects a regression; this test proves the real,
    // --- shipped engines currently clear the bar it enforces.

    #[test]
    fn every_reference_fixture_passes_its_own_quality_gate() {
        for (name, graph, calibrated) in [
            ("acme", acme_graph(), ACME_CALIBRATED),
            ("medium", medium_graph(), MEDIUM_CALIBRATED),
            ("rls_heavy", rls_heavy_graph(), RLS_HEAVY_CALIBRATED),
            ("large", large_graph(), LARGE_CALIBRATED),
        ] {
            let (_routed_count, live_metrics) = run_pipeline(&graph);
            let violations = quality_gate_violations(calibrated.metrics, live_metrics);
            assert!(
                violations.is_empty(),
                "{name} regressed past its calibrated baseline: {violations:?}"
            );
        }
    }
}
