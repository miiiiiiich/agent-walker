//! The animal art redrawn small enough to ride in a URL: cropped to a square
//! around the silhouette, simplified on a small integer grid, one path-only
//! `<path>`. The bundled art runs to kilobytes per animal. The grid and the
//! tolerance come from a sweep over every animal: coarser drops thin legs and
//! antennae at badge size, finer only lengthens the URL.

use anyhow::{Context as _, Result};

use crate::share::badge_art;

use super::flatten::{self, Point};
use super::path_data::{self, GridPoint};
use super::rdp;

const GRID: u8 = 128;
const EPSILON: f64 = 0.6;
const MARGIN: f64 = 0.04;
const MIN_RING_AREA: f64 = 0.5;

pub(in crate::share::profile_badge) fn svg(animal: &str, color: &str) -> Result<String> {
    let art = badge_art::badge_inner(animal).with_context(|| format!("no art for {animal}"))?;
    let rings = flatten::rings(art).with_context(|| format!("read the {animal} art"))?;
    let frame = Frame::around(&rings);
    let kept: Vec<Vec<GridPoint>> = rings
        .iter()
        .filter_map(|ring| simplify(ring, &frame))
        .collect();
    Ok(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {GRID} {GRID}"><path fill="{color}" d="{}"/></svg>"#,
        path_data::write(&kept)
    ))
}

fn simplify(ring: &[Point], frame: &Frame) -> Option<Vec<GridPoint>> {
    let scale = f64::from(GRID) / frame.side;
    let on_grid: Vec<Point> = ring
        .iter()
        .map(|point| [(point[0] - frame.x0) * scale, (point[1] - frame.y0) * scale])
        .collect();
    let snapped: Vec<GridPoint> = rdp::ring(&on_grid, EPSILON)
        .into_iter()
        .map(|point| point.map(snap))
        .collect();
    let points = drop_repeats(&snapped);
    // Point order is kept: holes are drawn by winding the other way under the
    // default nonzero fill.
    (points.len() >= 3 && signed_area(&points).abs() >= MIN_RING_AREA).then_some(points)
}

/// The square, in the art's 1024 space, that the logo's viewBox shows.
pub(in crate::share::profile_badge) struct Frame {
    pub(in crate::share::profile_badge) x0: f64,
    pub(in crate::share::profile_badge) y0: f64,
    pub(in crate::share::profile_badge) side: f64,
}

impl Frame {
    pub(in crate::share::profile_badge) fn around(rings: &[Vec<Point>]) -> Self {
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for point in rings.iter().flatten() {
            for ((lowest, highest), &value) in low.iter_mut().zip(&mut high).zip(point) {
                *lowest = lowest.min(value);
                *highest = highest.max(value);
            }
        }
        let side = (high[0] - low[0]).max(high[1] - low[1]) * (1.0 + 2.0 * MARGIN);
        Self {
            x0: low[0].midpoint(high[0]) - side / 2.0,
            y0: low[1].midpoint(high[1]) - side / 2.0,
            side,
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "Every point lies inside the frame, so on the small grid."
)]
const fn snap(value: f64) -> i32 {
    value.round_ties_even() as i32
}

fn drop_repeats(points: &[GridPoint]) -> Vec<GridPoint> {
    let previous = points.last().into_iter().chain(points);
    points
        .iter()
        .zip(previous)
        .filter(|(point, previous)| point != previous)
        .map(|(&point, _)| point)
        .collect()
}

fn signed_area(points: &[GridPoint]) -> f64 {
    let next = points.iter().skip(1).chain(points.first());
    let twice: f64 = points
        .iter()
        .zip(next)
        .map(|(&[x0, y0], &[x1, y1])| f64::from(x0) * f64::from(y1) - f64::from(x1) * f64::from(y0))
        .sum();
    twice / 2.0
}
