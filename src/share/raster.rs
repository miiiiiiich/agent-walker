use anyhow::{Context as _, Result};
use resvg::tiny_skia;

use super::card::ShareCard;
use super::svg::svg;

pub(crate) fn render_pixmap(card: &ShareCard) -> Result<tiny_skia::Pixmap> {
    use std::sync::LazyLock;

    use resvg::usvg;

    // Scanning system font directories is slow; do it once and reuse the index.
    static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(usvg::FontdbResolver::system);

    let svg = svg(card);
    let resolvers = usvg::Resolvers {
        font: &*FONTS,
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &resolvers)
        .context("parse generated SVG")?;

    let scale = 2.0_f32;
    let size = tree.size();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Card dimensions are fixed and small."
    )]
    let (width, height) = (
        (size.width() * scale) as u32,
        (size.height() * scale) as u32,
    );
    let mut pixmap = tiny_skia::Pixmap::new(width, height).context("allocate pixmap for card")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

pub(crate) fn render_png(card: &ShareCard) -> Result<Vec<u8>> {
    render_pixmap(card)?.encode_png().context("encode card PNG")
}
