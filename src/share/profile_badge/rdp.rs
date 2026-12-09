//! Ramer–Douglas–Peucker simplification of a closed ring.

use super::flatten::Point;

/// Below this the chord is a point, and distance is measured from `p`.
const DEGENERATE_CHORD: f64 = 1e-9;

/// A ring has no endpoints for RDP to anchor on, so split it at the point
/// farthest from its first, simplify both halves, and rejoin them.
pub(in crate::share::profile_badge) fn ring(ring: &[Point], epsilon: f64) -> Vec<Point> {
    let Some(&origin) = ring.first() else {
        return Vec::new();
    };
    let (far, _) = first_max(
        ring.iter()
            .map(|point| (point[0] - origin[0]).hypot(point[1] - origin[1])),
    );
    let head: Vec<Point> = ring.iter().take(far + 1).copied().collect();
    let back: Vec<Point> = ring.iter().skip(far).copied().chain([origin]).collect();
    let mut out = polyline(&head, epsilon);
    out.pop();
    let mut tail = polyline(&back, epsilon);
    tail.pop();
    out.append(&mut tail);
    out
}

#[expect(
    clippy::indexing_slicing,
    reason = "Spans stay inside 0..=last and each split lies strictly between a span's ends; both callers pass at least one point."
)]
fn polyline(points: &[Point], epsilon: f64) -> Vec<Point> {
    let last = points.len() - 1;
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[last] = true;
    let mut spans = vec![(0, last)];
    while let Some((a, b)) = spans.pop() {
        if b - a < 2 {
            continue;
        }
        let (p, q) = (points[a], points[b]);
        let chord = [q[0] - p[0], q[1] - p[1]];
        let length = chord[0].hypot(chord[1]);
        let (offset, distance) = first_max(points[a + 1..b].iter().map(|point| {
            let from = [point[0] - p[0], point[1] - p[1]];
            let along = chord[0] * from[0] + chord[1] * from[1];
            // Distance to the segment, not the infinite line: a point that
            // projects past either end measured short against the line and
            // was dropped while beyond the tolerance.
            if length <= DEGENERATE_CHORD || along <= 0.0 {
                from[0].hypot(from[1])
            } else if along >= length * length {
                (point[0] - q[0]).hypot(point[1] - q[1])
            } else {
                (chord[0] * from[1] - chord[1] * from[0]).abs() / length
            }
        }));
        if distance > epsilon {
            let split = a + 1 + offset;
            keep[split] = true;
            spans.push((a, split));
            spans.push((split, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(point, kept)| kept.then_some(*point))
        .collect()
}

/// Ties keep the first index, so the same ring always splits the same way.
fn first_max(values: impl Iterator<Item = f64>) -> (usize, f64) {
    values
        .enumerate()
        .fold((0, f64::NEG_INFINITY), |best, (index, value)| {
            if value > best.1 { (index, value) } else { best }
        })
}
