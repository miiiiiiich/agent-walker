use crate::paths;

/// Normalize Windows separators so native and npm/Node cwds share one project key.
/// Render a home-directory cwd as "~" so the project label is not empty.
/// `None` for a path too long to be one (`ident::path`).
pub(crate) fn project_from_cwd(cwd: &str) -> Option<String> {
    let cwd = super::ident::path(cwd)?;
    let home = paths::home_dir()
        .ok()
        .and_then(|home| home.to_str().map(ToOwned::to_owned));
    let stripped = home
        .and_then(|home| strip_home_prefix(cwd, &home))
        .unwrap_or_else(|| cwd.trim_start_matches(['/', '\\']).to_owned());
    if stripped.is_empty() {
        Some("~".to_owned())
    } else {
        Some(stripped)
    }
}

/// Strip the home prefix and the single separator that follows it. Windows
/// filesystems are case-insensitive, so a cwd recorded as `c:\Users\me\…`
/// must still match a home of `C:\Users\me`; compare case-insensitively but
/// slice the original cwd so the rest of the path keeps its real casing.
/// Backslashes and forward slashes are equivalent on Windows, so the prefix
/// match normalizes both to `/` before comparing — npm/Node tooling often
/// records cwds with forward slashes even on Windows. Requires a path-
/// component boundary after the prefix so that `C:\Users\metadata` does not
/// get stripped against home `C:\Users\me`.
#[cfg(windows)]
fn strip_home_prefix(cwd: &str, home: &str) -> Option<String> {
    // Trim any trailing separator on `home` (e.g. a drive-root home like
    // `D:\`) so `home.len()` doesn't include the separator and the boundary
    // check below stays meaningful.
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return None;
    }
    // `get` keeps us safe if `home.len()` lands inside a multi-byte UTF-8
    // character in `cwd`; `split_at` would panic there.
    let head = cwd.get(..home.len())?;
    let rest = cwd.get(home.len()..)?;
    if !head
        .replace('\\', "/")
        .eq_ignore_ascii_case(&home.replace('\\', "/"))
    {
        return None;
    }
    if !rest.is_empty() && !rest.starts_with(['/', '\\']) {
        return None;
    }
    // Normalize backslashes to forward slashes in the remainder so the same
    // repository visited as `C:\Users\me\code\app` (native) and
    // `C:/Users/me/code/app` (npm/Node tooling) collapses to one project key
    // (`code/app`) instead of splitting the totals across two labels.
    Some(rest.trim_start_matches(['/', '\\']).replace('\\', "/"))
}

/// Same shape on Unix: require a path-component boundary so that home
/// `/Users/me` does not silently strip a cwd like `/Users/metadata/app` into
/// `tadata/app`.
#[cfg(not(windows))]
fn strip_home_prefix(cwd: &str, home: &str) -> Option<String> {
    // Trim any trailing slash on `home` so the boundary check below isn't
    // defeated when `dirs::home_dir` returns `/home/me/`.
    let home = home.trim_end_matches('/');
    if home.is_empty() {
        return None;
    }
    let rest = cwd.strip_prefix(home)?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    Some(rest.trim_start_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_home_prefix_unix() {
        if !cfg!(windows) {
            assert_eq!(
                strip_home_prefix("/Users/me/code/app", "/Users/me"),
                Some("code/app".to_owned()),
            );
            assert_eq!(strip_home_prefix("/var/log/x", "/Users/me"), None);
            assert_eq!(strip_home_prefix("/Users/metadata/app", "/Users/me"), None);
            assert_eq!(strip_home_prefix("/Users/me-work/app", "/Users/me"), None);
            assert_eq!(
                strip_home_prefix("/Users/me/code", "/Users/me/"),
                Some("code".to_owned()),
            );
            assert_eq!(
                strip_home_prefix("/Users/me", "/Users/me"),
                Some(String::new())
            );
        }
    }

    #[test]
    fn project_from_cwd_renames_home_to_tilde() {
        if !cfg!(windows) {
            assert_eq!(project_from_cwd("/").as_deref(), Some("~"));
        }
    }

    #[test]
    fn strip_home_prefix_windows_case_insensitive() {
        if cfg!(windows) {
            assert_eq!(
                strip_home_prefix(r"c:\users\me\code\app", r"C:\Users\me"),
                Some("code/app".to_owned()),
            );
            assert_eq!(
                strip_home_prefix("C:/Users/me/code/app", r"C:\Users\me"),
                Some("code/app".to_owned()),
            );
            assert_eq!(
                strip_home_prefix(r"C:\Users\me\code\app", r"C:\Users\me"),
                Some("code/app".to_owned()),
            );
            assert_eq!(
                strip_home_prefix(r"C:\Users\metadata", r"C:\Users\me"),
                None
            );
            assert_eq!(
                strip_home_prefix(r"D:\code\app", r"D:\"),
                Some("code/app".to_owned()),
            );
        }
    }
}
