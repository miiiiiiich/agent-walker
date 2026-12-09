//! Integer rings as SVG path data, each ring in the shorter of absolute and
//! relative form — both draw the same shape.

use std::fmt::Write as _;

pub(in crate::share::profile_badge) type GridPoint = [i32; 2];

pub(in crate::share::profile_badge) fn write(rings: &[Vec<GridPoint>]) -> String {
    let mut out = String::new();
    let mut start: GridPoint = [0, 0];
    for ring in rings {
        let Some(&first) = ring.first() else {
            continue;
        };
        let absolute = format!("M{}Z", numbers(ring.iter().flatten().copied()));
        let moves =
            [
                first[0].saturating_sub(start[0]),
                first[1].saturating_sub(start[1]),
            ]
            .into_iter()
            .chain(ring.iter().zip(ring.iter().skip(1)).flat_map(|(from, to)| {
                [to[0].saturating_sub(from[0]), to[1].saturating_sub(from[1])]
            }));
        let relative = format!("m{}z", numbers(moves));
        out.push_str(if relative.len() < absolute.len() {
            &relative
        } else {
            &absolute
        });
        // After `z` the pen is back at this ring's start, so the next ring's
        // `m` is relative to it. Measuring from the ring's last point instead
        // shifted every later ring.
        start = first;
    }
    out
}

fn numbers(values: impl Iterator<Item = i32>) -> String {
    let mut out = String::new();
    for value in values {
        if !out.is_empty() && value >= 0 {
            out.push(' ');
        }
        _ = write!(out, "{value}");
    }
    out
}
