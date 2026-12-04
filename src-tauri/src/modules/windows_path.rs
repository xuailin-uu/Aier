use std::path::{Path, PathBuf};

const VERBATIM_UNC_PREFIX: &str = r"\\?\UNC\";
const VERBATIM_UNC_PREFIX_LOWER: &str = r"\\?\unc\";

/// Converts the two Windows representations returned for WSL shares to the
/// stable legacy UNC form used as the file-browser scope identity.
pub(crate) fn normalize_wsl_unc_path(path: &Path) -> Option<PathBuf> {
    let separators_normalized = path.to_str()?.replace('/', r"\");
    let lower = separators_normalized.to_ascii_lowercase();
    let remainder = if lower.starts_with(VERBATIM_UNC_PREFIX_LOWER) {
        separators_normalized.get(VERBATIM_UNC_PREFIX.len()..)?
    } else if lower.starts_with(r"\\") {
        separators_normalized.get(2..)?
    } else {
        return None;
    };

    let mut components = remainder.split('\\');
    let host = components.next()?;
    let distribution = components.next()?;
    let valid_host =
        host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$");
    let valid_distribution = !distribution.is_empty()
        && !matches!(distribution, "." | "..")
        && !distribution.chars().any(char::is_control);
    if !valid_host || !valid_distribution {
        return None;
    }

    let mut normalized = format!(r"\\{host}\{distribution}");
    for component in components.filter(|component| !component.is_empty()) {
        normalized.push('\\');
        normalized.push_str(component);
    }
    Some(PathBuf::from(normalized))
}

pub(crate) fn wsl_distribution_for_path(path: &Path) -> Option<String> {
    let unc = normalize_wsl_unc_path(path)?;
    unc.to_str()?.split('\\').nth(3).map(str::to_owned)
}

pub(crate) fn is_unc_path(path: &Path) -> bool {
    path.to_string_lossy().replace('/', r"\").starts_with(r"\\")
}

#[cfg(test)]
mod tests {
    use super::{is_unc_path, normalize_wsl_unc_path};
    use std::path::{Path, PathBuf};

    #[test]
    fn normalizes_verbatim_wsl_unc_without_allowing_other_servers() {
        assert_eq!(
            normalize_wsl_unc_path(Path::new(r"\\?\UNC\wsl.localhost\Ubuntu-24.04\home\user")),
            Some(PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\home\user"))
        );
        assert_eq!(
            normalize_wsl_unc_path(Path::new(r"\\WSL$\Ubuntu\root")),
            Some(PathBuf::from(r"\\WSL$\Ubuntu\root"))
        );
        assert!(normalize_wsl_unc_path(Path::new(r"\\server\share\folder")).is_none());
        assert!(normalize_wsl_unc_path(Path::new(r"\\?\UNC\wsl.localhost\..\root")).is_none());
        assert!(is_unc_path(Path::new(r"\\server\share")));
    }
}
