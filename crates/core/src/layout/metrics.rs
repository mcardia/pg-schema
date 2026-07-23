//! Quality metrics — crossing count, bend count, total path length — the
//! exact triple spec.md's acceptance criterion names: "quality metrics
//! (crossing count, bend count, total path length) stay within the
//! regression harness thresholds (ADR-010)."
//!
//! ## Independent of [`super::graph::LayoutGraph`] and node positions
//!
//! ADR-010 names this module's own reason to exist ahead of either
//! algorithm it will eventually measure: "layout output is plain data
//! with assertable quality metrics ... unusually TDD-compatible for a
//! hard problem." A metric is a pure function of the *routed geometry* —
//! the connector paths a routing engine (tasks 7-10, not built yet)
//! would eventually produce — not of the graph or node positions that
//! informed how those paths were routed. Threading a [`super::graph::LayoutGraph`]
//! or node-position map through these functions would add parameters
//! nothing here uses: crossing/bend/length are computable from a set of
//! already-routed [`ConnectorPath`]s alone, which is exactly what makes
//! them independently testable against small, hand-constructed synthetic
//! paths now, before any real router exists. The regression harness
//! (task 16) is what will supply paths a real router produced instead of
//! a test's hand-built ones; nothing about these functions' own
//! signatures needs to change for that.
//!
//! ## Metric definitions this module commits to
//!
//! - **Crossing count**: the number of segment-pairs, drawn from two
//!   *different* [`ConnectorPath`]s, that cross at a single interior
//!   point — the standard graph-drawing notion of an edge crossing.
//!   Two segments merely touching at a shared endpoint (two connectors
//!   that happen to end at the same point on a node's boundary) do not
//!   count; nor does a path crossing itself. Since every segment in a
//!   right-angle-routed path is axis-aligned (ADR-010), only a
//!   horizontal/vertical pair can produce a proper crossing at all — two
//!   parallel (both horizontal, or both vertical) segments are either
//!   disjoint or collinear-overlapping, never crossing at a single
//!   point; overlap/parallel-run separation is nudging's own concern
//!   (ADR-010), not this metric.
//! - **Bend count**: the number of direction changes along a path —
//!   right-angle routing means every bend is a 90° turn. A
//!   [`ConnectorPath`] exposes its own [`ConnectorPath::bend_count`];
//!   [`total_bend_count`] sums it over a set of paths, the same way
//!   [`total_path_length`] sums [`ConnectorPath::length`].
//! - **Total path length**: the sum of every path's own geometric length
//!   (the sum of its segments' lengths).

/// One vertex of a routed connector's polyline, in the schema diagram's
/// own local coordinate space (logical units — matches model-files.md's
/// Node position `x`/`y` convention, not screen pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// One axis-aligned segment of a routed connector, normalized so its two
/// coordinate bounds are always ordered low-to-high — the shape
/// [`segments_cross`] tests against. Not itself part of this module's
/// public API: a caller only ever supplies [`Point`]s
/// ([`ConnectorPath::new`]); segments are this module's own internal
/// working representation.
#[derive(Debug, Clone, Copy)]
enum Segment {
    Horizontal { y: f64, x_min: f64, x_max: f64 },
    Vertical { x: f64, y_min: f64, y_max: f64 },
}

impl Segment {
    /// `None` for a degenerate (zero-length) or non-axis-aligned pair —
    /// right-angle routing (ADR-010) never legitimately produces the
    /// latter; this module tolerates it by simply not treating it as a
    /// segment, rather than panicking on routing-engine input it does not
    /// itself validate.
    fn between(a: Point, b: Point) -> Option<Self> {
        if a.y == b.y && a.x != b.x {
            Some(Segment::Horizontal {
                y: a.y,
                x_min: a.x.min(b.x),
                x_max: a.x.max(b.x),
            })
        } else if a.x == b.x && a.y != b.y {
            Some(Segment::Vertical {
                x: a.x,
                y_min: a.y.min(b.y),
                y_max: a.y.max(b.y),
            })
        } else {
            None
        }
    }
}

/// `true` when `a` and `b` cross at a single point strictly interior to
/// both segments (Metric definitions above). Two parallel segments
/// (Horizontal/Horizontal or Vertical/Vertical) never return `true`: at
/// different coordinates they cannot meet at all, and at the same
/// coordinate they would be collinear-overlapping, not crossing.
fn segments_cross(a: Segment, b: Segment) -> bool {
    match (a, b) {
        (
            Segment::Horizontal {
                y: hy,
                x_min,
                x_max,
            },
            Segment::Vertical {
                x: vx,
                y_min,
                y_max,
            },
        )
        | (
            Segment::Vertical {
                x: vx,
                y_min,
                y_max,
            },
            Segment::Horizontal {
                y: hy,
                x_min,
                x_max,
            },
        ) => vx > x_min && vx < x_max && hy > y_min && hy < y_max,
        _ => false,
    }
}

/// The sign of `delta` as one of `-1`, `0`, or `1` — deliberately not
/// [`f64::signum`], whose own contract returns `1.0` (never `0.0`) for a
/// positive-zero input, which would make an unmoved axis look like
/// forward motion on it.
fn axis_direction(delta: f64) -> i8 {
    if delta > 0.0 {
        1
    } else if delta < 0.0 {
        -1
    } else {
        0
    }
}

/// One routed connector's polyline geometry — an ordered sequence of
/// [`Point`] vertices. Right-angle routing (ADR-010) means every segment
/// between consecutive points is purely horizontal or purely vertical;
/// this module does not itself enforce that invariant (no routing engine
/// exists yet to violate or honor it, tasks 7-10) but its own metric
/// definitions above are stated in terms of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorPath {
    points: Vec<Point>,
}

impl ConnectorPath {
    pub fn new(points: Vec<Point>) -> Self {
        Self { points }
    }

    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// This path's own axis-aligned segments, skipping any degenerate
    /// zero-length or non-axis-aligned consecutive pair ([`Segment::between`]).
    fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        self.points
            .windows(2)
            .filter_map(|pair| Segment::between(pair[0], pair[1]))
    }

    /// The number of direction changes along this path (Metric
    /// definitions above). A degenerate zero-length consecutive pair is
    /// skipped rather than counted as a direction change of its own.
    pub fn bend_count(&self) -> usize {
        let mut count = 0;
        let mut previous_direction: Option<(i8, i8)> = None;
        for pair in self.points.windows(2) {
            let direction = (
                axis_direction(pair[1].x - pair[0].x),
                axis_direction(pair[1].y - pair[0].y),
            );
            if direction == (0, 0) {
                continue;
            }
            if let Some(previous) = previous_direction
                && previous != direction
            {
                count += 1;
            }
            previous_direction = Some(direction);
        }
        count
    }

    /// This path's own total geometric length: the sum of every
    /// consecutive-point segment's Euclidean length (equal to the segment's
    /// Manhattan length for the axis-aligned segments right-angle routing
    /// produces, but computed generally rather than assuming that shape).
    pub fn length(&self) -> f64 {
        self.points
            .windows(2)
            .map(|pair| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y))
            .sum()
    }
}

/// The number of proper crossings among every pair of *distinct* paths in
/// `paths` (Metric definitions above) — a path never crosses itself for
/// the purpose of this count.
pub fn crossing_count(paths: &[ConnectorPath]) -> usize {
    let mut count = 0;
    for i in 0..paths.len() {
        for j in (i + 1)..paths.len() {
            for segment_a in paths[i].segments() {
                for segment_b in paths[j].segments() {
                    if segments_cross(segment_a, segment_b) {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

/// The sum of [`ConnectorPath::bend_count`] over every path in `paths`.
pub fn total_bend_count(paths: &[ConnectorPath]) -> usize {
    paths.iter().map(ConnectorPath::bend_count).sum()
}

/// The sum of [`ConnectorPath::length`] over every path in `paths`.
pub fn total_path_length(paths: &[ConnectorPath]) -> f64 {
    paths.iter().map(ConnectorPath::length).sum()
}

/// The exact metric triple spec.md's acceptance criterion names, computed
/// together over one diagram's own set of routed connector paths — the
/// single entry point the regression harness (task 16) is expected to
/// call rather than assembling the three functions above itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QualityMetrics {
    pub crossing_count: usize,
    pub bend_count: usize,
    pub total_path_length: f64,
}

pub fn compute_quality_metrics(paths: &[ConnectorPath]) -> QualityMetrics {
    QualityMetrics {
        crossing_count: crossing_count(paths),
        bend_count: total_bend_count(paths),
        total_path_length: total_path_length(paths),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(points: &[(f64, f64)]) -> ConnectorPath {
        ConnectorPath::new(points.iter().map(|&(x, y)| Point::new(x, y)).collect())
    }

    // --- crossing_count -----------------------------------------------

    #[test]
    fn two_parallel_paths_never_cross() {
        let a = path(&[(0.0, 0.0), (10.0, 0.0)]);
        let b = path(&[(0.0, 5.0), (10.0, 5.0)]);
        assert_eq!(crossing_count(&[a, b]), 0);
    }

    #[test]
    fn a_horizontal_and_a_vertical_path_forming_a_plus_cross_once() {
        // Horizontal from (0,5) to (10,5); vertical from (5,0) to (5,10):
        // they cross at (5,5), strictly interior to both.
        let a = path(&[(0.0, 5.0), (10.0, 5.0)]);
        let b = path(&[(5.0, 0.0), (5.0, 10.0)]);
        assert_eq!(crossing_count(&[a, b]), 1);
    }

    #[test]
    fn segments_touching_only_at_an_endpoint_do_not_cross() {
        // The vertical segment's x (10.0) sits exactly at the horizontal
        // segment's own x_max boundary - a shared corner, not a crossing.
        let a = path(&[(0.0, 5.0), (10.0, 5.0)]);
        let b = path(&[(10.0, 5.0), (10.0, 10.0)]);
        assert_eq!(crossing_count(&[a, b]), 0);
    }

    #[test]
    fn a_path_never_crosses_itself() {
        // A single Z-shaped path whose own segments would otherwise be
        // checked against each other if self-crossing counted.
        let a = path(&[(0.0, 0.0), (0.0, 10.0), (10.0, 10.0)]);
        assert_eq!(crossing_count(&[a]), 0);
    }

    #[test]
    fn three_paths_count_every_crossing_pair_independently() {
        let horizontal = path(&[(0.0, 5.0), (10.0, 5.0)]);
        let vertical_one = path(&[(2.0, 0.0), (2.0, 10.0)]);
        let vertical_two = path(&[(8.0, 0.0), (8.0, 10.0)]);
        // horizontal crosses both verticals (2 crossings); the two
        // verticals are parallel and never cross each other.
        assert_eq!(crossing_count(&[horizontal, vertical_one, vertical_two]), 2);
    }

    #[test]
    fn a_multi_segment_path_can_cross_another_path_more_than_once() {
        // step_shaped has two horizontal legs: H1 (y=0, x in [0,10]) and
        // H2 (y=10, x in [10,20]), joined by a vertical riser. The probe
        // is a wide staple whose left leg (x=5) sits under H1's x-range
        // and whose right leg (x=15) sits under H2's x-range, so it
        // crosses each horizontal leg exactly once: two crossings total.
        let step_shaped = path(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (20.0, 10.0)]);
        let staple_probe = path(&[(5.0, -5.0), (5.0, 20.0), (15.0, 20.0), (15.0, -5.0)]);
        assert_eq!(crossing_count(&[step_shaped, staple_probe]), 2);
    }

    // --- bend_count ------------------------------------------------------

    #[test]
    fn a_straight_horizontal_path_has_no_bends() {
        let straight = path(&[(0.0, 0.0), (10.0, 0.0)]);
        assert_eq!(straight.bend_count(), 0);
    }

    #[test]
    fn a_straight_vertical_path_has_no_bends() {
        let straight = path(&[(0.0, 0.0), (0.0, 10.0)]);
        assert_eq!(straight.bend_count(), 0);
    }

    #[test]
    fn an_l_shaped_path_has_one_bend() {
        let l_shaped = path(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        assert_eq!(l_shaped.bend_count(), 1);
    }

    #[test]
    fn a_z_shaped_path_has_two_bends() {
        let z_shaped = path(&[(0.0, 0.0), (0.0, 10.0), (10.0, 10.0), (10.0, 20.0)]);
        assert_eq!(z_shaped.bend_count(), 2);
    }

    #[test]
    fn a_redundant_collinear_point_does_not_count_as_a_bend() {
        // (5, 0) lies on the straight line from (0,0) to (10,0): the
        // direction before and after it is identical.
        let redundant = path(&[(0.0, 0.0), (5.0, 0.0), (10.0, 0.0)]);
        assert_eq!(redundant.bend_count(), 0);
    }

    #[test]
    fn a_path_with_fewer_than_two_points_has_no_bends() {
        assert_eq!(path(&[]).bend_count(), 0);
        assert_eq!(path(&[(0.0, 0.0)]).bend_count(), 0);
    }

    #[test]
    fn a_u_shaped_path_has_two_bends_not_a_reversal() {
        let u_shaped = path(&[(0.0, 0.0), (0.0, 10.0), (10.0, 10.0), (10.0, 0.0)]);
        assert_eq!(u_shaped.bend_count(), 2);
    }

    // --- length / total_path_length --------------------------------------

    #[test]
    fn a_single_horizontal_segments_length_is_its_own_distance() {
        let straight = path(&[(0.0, 0.0), (10.0, 0.0)]);
        assert_eq!(straight.length(), 10.0);
    }

    #[test]
    fn an_l_shaped_paths_length_sums_both_segments() {
        let l_shaped = path(&[(0.0, 0.0), (3.0, 0.0), (3.0, 4.0)]);
        assert_eq!(l_shaped.length(), 7.0);
    }

    #[test]
    fn total_path_length_sums_every_path() {
        let a = path(&[(0.0, 0.0), (10.0, 0.0)]);
        let b = path(&[(0.0, 0.0), (0.0, 5.0)]);
        assert_eq!(total_path_length(&[a, b]), 15.0);
    }

    #[test]
    fn total_bend_count_sums_every_path() {
        let straight = path(&[(0.0, 0.0), (10.0, 0.0)]);
        let l_shaped = path(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        let z_shaped = path(&[(0.0, 0.0), (0.0, 10.0), (10.0, 10.0), (10.0, 20.0)]);
        assert_eq!(total_bend_count(&[straight, l_shaped, z_shaped]), 3);
    }

    // --- compute_quality_metrics ------------------------------------------

    #[test]
    fn compute_quality_metrics_combines_all_three_over_a_known_scene() {
        let horizontal = path(&[(0.0, 5.0), (10.0, 5.0)]);
        let vertical = path(&[(5.0, 0.0), (5.0, 10.0), (15.0, 10.0)]);

        let metrics = compute_quality_metrics(&[horizontal, vertical]);

        assert_eq!(metrics.crossing_count, 1);
        assert_eq!(metrics.bend_count, 1);
        assert_eq!(metrics.total_path_length, 10.0 + (10.0 + 10.0));
    }
}
