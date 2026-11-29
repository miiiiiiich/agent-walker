//! `agent-walker badge`: the codename's animal as a shields.io badge for a
//! README. agent-walker only prints the Markdown; shields.io draws the badge
//! when someone opens the page.

mod encode;
mod flatten;
mod logo;
mod path_data;
mod rdp;
#[cfg(test)]
mod tests;

use anyhow::Result;

use crate::codename::Codename;

use super::{REPO_URL, ops_color};

pub(crate) fn markdown(codename: &Codename) -> Result<String> {
    Ok(format!(
        "[![agent-walker]({})](https://{REPO_URL})",
        url(codename)?
    ))
}

fn url(codename: &Codename) -> Result<String> {
    let logo = logo::svg(codename.animal, ops_color(codename.ops))?;
    let data = format!(
        "data:image/svg+xml;base64,{}",
        encode::base64(logo.as_bytes())
    );
    Ok(format!(
        "https://img.shields.io/badge/agent--walker-000000?style=for-the-badge&logo={}",
        encode::percent(&data)
    ))
}
