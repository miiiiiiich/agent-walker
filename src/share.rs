mod actions;
mod badge_art;
mod card;
mod profile_badge;
mod raster;
mod svg;

#[cfg(test)]
pub(crate) mod fixtures;
#[cfg(test)]
mod tests;

pub(crate) use actions::{copy_image, default_save_path, save};
pub(crate) use card::ShareCard;
pub(crate) use profile_badge::markdown as profile_badge_markdown;
pub(crate) use raster::render_png;
pub(crate) use svg::{ops_color, svg as card_svg};

pub(crate) const REPO_URL: &str = "github.com/miiiiiiich/agent-walker";
