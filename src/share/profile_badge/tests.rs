use resvg::{tiny_skia, usvg};

use crate::codename::{Codename, Rank, all_animals, for_summary};
use crate::share::badge_art::badge_inner;
use crate::share::fixtures::sample_summary;
use crate::share::ops_color;
use crate::share::tests::assert_path_only;

use super::encode::{base64, percent};
use super::logo::{self, Frame};
use super::{flatten, markdown, path_data, url};

const OPS: [&str; 4] = ["Aurora", "Sol", "Luna", "Eclipse"];

/// shields.io draws the logo at 14px; compare at three times that.
const PX: u16 = 42;
const OVERSAMPLE: u16 = 4;
const SIDE: usize = PX as usize;
const FACTOR: usize = OVERSAMPLE as usize;
const BIG: usize = SIDE * FACTOR;
const MAX_RELATIVE_ERROR: f64 = 0.08;
const MAX_LOCAL_ERROR: f64 = 0.20;
const MAX_URL_LEN: usize = 2_500;

fn animals() -> Vec<&'static str> {
    all_animals().collect()
}

fn codename(ops: &'static str, animal: &'static str) -> Codename {
    Codename {
        ops,
        animal,
        rank: Rank::Unranked,
    }
}

/// Coverage per pixel on a `PX` square, from a render at `OVERSAMPLE` times
/// that averaged down. At 1x resvg's antialiasing steps alone pushed one
/// animal past the bound with an unchanged path; the averaged render
/// measures the shape, not the antialiasing.
fn alpha(svg: &str) -> Vec<f64> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .expect("parse SVG");
    let view = tree.size();
    let big = PX * OVERSAMPLE;
    let mut pixmap = tiny_skia::Pixmap::new(u32::from(big), u32::from(big)).expect("pixmap");
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(
            f32::from(big) / view.width(),
            f32::from(big) / view.height(),
        ),
        &mut pixmap.as_mut(),
    );
    let weight = 255.0 * f64::from(OVERSAMPLE * OVERSAMPLE);
    let mut coverage = vec![0.0; SIDE * SIDE];
    for (index, pixel) in pixmap.pixels().iter().enumerate() {
        let (row, column) = (index / BIG / FACTOR, index % BIG / FACTOR);
        coverage[row.saturating_mul(SIDE).saturating_add(column)] +=
            f64::from(pixel.alpha()) / weight;
    }
    coverage
}

/// The largest 3x3 mean, zero outside the image: a lost leg or antenna shows
/// here even when the total error is small.
fn local_error(diff: &[f64]) -> f64 {
    let mut worst = 0.0_f64;
    for row in 0..SIDE {
        for column in 0..SIDE {
            let mut sum = 0.0;
            for neighbor_row in row.saturating_sub(1)..=row.saturating_add(1).min(SIDE - 1) {
                for neighbor_column in
                    column.saturating_sub(1)..=column.saturating_add(1).min(SIDE - 1)
                {
                    sum += diff[neighbor_row
                        .saturating_mul(SIDE)
                        .saturating_add(neighbor_column)];
                }
            }
            worst = worst.max(sum / 9.0);
        }
    }
    worst
}

#[test]
fn logo_is_path_only() {
    for animal in animals() {
        let color = ops_color("Eclipse");
        let svg = logo::svg(animal, color).unwrap();
        assert_path_only(animal, &svg);
        let data = svg
            .strip_prefix(&format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><path fill="{color}" d=""#
            ))
            .and_then(|rest| rest.strip_suffix(r#""/></svg>"#))
            .unwrap_or_else(|| panic!("{animal}: {svg}"));
        assert!(
            data.bytes()
                .all(|byte| byte.is_ascii_digit() || b"MmZz -".contains(&byte)),
            "{animal}: {data}"
        );
    }
}

#[test]
fn logo_stays_close_to_the_art() {
    for animal in animals() {
        let art = badge_inner(animal).unwrap();
        let frame = Frame::around(&flatten::rings(art).unwrap());
        let original = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {side} {side}">{}</svg>"#,
            frame.x0,
            frame.y0,
            art.replace("currentColor", "#000000"),
            side = frame.side,
        );
        let original = alpha(&original);
        let light = alpha(&logo::svg(animal, "#000000").unwrap());
        let diff: Vec<f64> = original
            .iter()
            .zip(&light)
            .map(|(left, right)| (left - right).abs())
            .collect();
        let relative = diff.iter().sum::<f64>() / original.iter().sum::<f64>();
        let local = local_error(&diff);
        assert!(relative < MAX_RELATIVE_ERROR, "{animal}: {relative:.4}");
        assert!(local < MAX_LOCAL_ERROR, "{animal}: {local:.4}");
    }
}

#[test]
fn logo_takes_the_ops_color() {
    for ops in OPS {
        let svg = logo::svg("Lion", ops_color(ops)).unwrap();
        assert!(
            svg.contains(&format!(r#"fill="{}""#, ops_color(ops))),
            "{svg}"
        );
    }
}

#[test]
fn badge_url_stays_short() {
    for animal in animals() {
        for ops in OPS {
            let url = url(&codename(ops, animal)).unwrap();
            assert!(url.len() < MAX_URL_LEN, "{ops} {animal}: {}", url.len());
        }
    }
}

#[test]
fn badge_is_deterministic() {
    for animal in animals() {
        let codename = codename("Eclipse", animal);
        assert_eq!(markdown(&codename).unwrap(), markdown(&codename).unwrap());
    }
}

#[test]
fn badge_is_one_markdown_line_without_rank_or_numbers() {
    let line = markdown(&codename("Luna", "Wolf")).unwrap();
    let logo = percent(&format!(
        "data:image/svg+xml;base64,{}",
        base64(logo::svg("Wolf", ops_color("Luna")).unwrap().as_bytes())
    ));
    assert_eq!(
        line,
        format!(
            "[![agent-walker](https://img.shields.io/badge/agent--walker-000000?style=for-the-badge&logo={logo})](https://github.com/miiiiiiich/agent-walker)"
        )
    );
    assert!(!line.contains('\n'));
}

#[test]
fn unranked_still_gets_a_badge() {
    let mut summary = sample_summary();
    summary.recent_window_active_days = 0;
    let codename = for_summary(&summary);
    assert_eq!(codename.rank, Rank::Unranked);
    markdown(&codename).expect("an unranked codename should still get a badge");
}

#[test]
fn unknown_animal_is_an_error() {
    markdown(&codename("Eclipse", "Nope")).expect_err("an unknown animal should be refused");
}

#[test]
fn base64_pads_each_tail_length() {
    for (input, encoded) in [
        ("", ""),
        ("a", "YQ=="),
        ("ab", "YWI="),
        ("abc", "YWJj"),
        ("abcd", "YWJjZA=="),
        ("abcde", "YWJjZGU="),
        ("abcdef", "YWJjZGVm"),
        ("\u{ff}\u{fe}", "w7/Dvg=="),
    ] {
        assert_eq!(base64(input.as_bytes()), encoded, "{input:?}");
    }
}

#[test]
fn percent_keeps_only_unreserved_bytes() {
    assert_eq!(
        percent("Az09-._~ +/=:;,%é"),
        "Az09-._~%20%2B%2F%3D%3A%3B%2C%25%C3%A9"
    );
}

#[test]
fn a_relative_ring_starts_from_the_previous_ring_start() {
    let rings = vec![
        vec![[100, 100], [101, 100], [101, 101]],
        vec![[110, 110], [111, 110], [111, 111]],
    ];
    assert_eq!(path_data::write(&rings), "m100 100 1 0 0 1zm10 10 1 0 0 1z");
    let three_rings = vec![
        vec![[1, 2], [3, 4], [5, 6]],
        vec![[100, 100], [101, 100], [101, 101]],
        vec![[90, 95], [91, 95], [91, 94]],
    ];
    assert_eq!(
        path_data::write(&three_rings),
        "M1 2 3 4 5 6Zm99 98 1 0 0 1zm-10-5 1 0 0-1z"
    );
}

#[test]
fn a_relative_moveto_after_closepath_starts_from_the_subpath_start() {
    let art = r#"<g transform="translate(0,0) scale(1,1)"><path d="M10 10 l10 0 0 10 z m0 20 l5 0 0 5 z"/></g>"#;
    let rings = flatten::rings(art).unwrap();
    assert_eq!(rings.len(), 2);
    assert_eq!(rings[1][0], [10.0, 30.0]);
}

#[test]
fn art_outside_the_supported_subset_is_an_error() {
    for art in [
        r#"<g><path d="M0 0 L10 0 L10 10 Z"/></g>"#,
        r#"<g transform="rotate(30)"><path d="M0 0 L10 0 L10 10 Z"/></g>"#,
        r#"<g transform="translate(0,0) scale(1,1)"><path d="M0 0 Q10 0 10 10 Z"/></g>"#,
        r#"<g transform="translate(0,0) scale(1,1)"><path d="M0 0 L10 0 L10 10 Z 5 5"/></g>"#,
        r#"<g transform="translate(0,0) scale(1,1)"><path d="M0 0 C10 0 10 10"/></g>"#,
        r#"<g transform="translate(0,0) scale(1,1)"><path d="0 0 L10 0 L10 10 Z"/></g>"#,
        r#"<g transform="translate(0,0) scale(1,1)"><path d="M0 0 L10 0 L+10 10 Z"/></g>"#,
        r#"<g transform="translate(0,0) scale(1,1)"><path d="M0 0 Z"/></g>"#,
        r#"<g transform="translate(0,0) scale(1,1)"><path transform="scale(2,2)" d="M0 0 L10 0 L10 10 Z"/></g>"#,
    ] {
        assert!(flatten::rings(art).is_err(), "{art}");
    }
}
