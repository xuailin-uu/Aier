use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AppearanceTheme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AppearanceNavigation {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableAppearance {
    pub theme: AppearanceTheme,
    pub navigation_layout: AppearanceNavigation,
    pub workspace_tabs_enabled: bool,
    pub sidebar_collapsed: bool,
}

#[cfg(any(all(windows, feature = "desktop"), test))]
pub(crate) mod file {
    use std::{fs, io::Read, path::Path};

    use super::*;
    use crate::{
        error::{AppErrorDto, AppResult},
        infrastructure::cloud_document_files::{atomic_json, ensure_safe_path},
    };
    use sha2::{Digest, Sha256};

    const FORMAT: &str = "developer-toolbox.appearance";
    // The entire envelope consists of fixed-size booleans, enum values and hashes.
    const MAX_BYTES: u64 = 4096;

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Package {
        format: String,
        schema_version: u8,
        settings: PortableAppearance,
        sha256: String,
    }

    pub(crate) fn write(path: &Path, settings: PortableAppearance) -> AppResult<()> {
        let sha256 = checksum(settings)?;
        atomic_json(
            path,
            &Package {
                format: FORMAT.into(),
                schema_version: 1,
                settings,
                sha256,
            },
        )
        .map_err(|_| AppErrorDto::new("appearance.export_failed", "无法保存外观设置数据包"))
    }

    pub(crate) fn read(path: &Path) -> AppResult<PortableAppearance> {
        ensure_safe_path(path).map_err(|_| invalid_package())?;
        let file = fs::File::open(path).map_err(|_| invalid_package())?;
        let metadata = file.metadata().map_err(|_| invalid_package())?;
        if !metadata.is_file() || metadata.len() > MAX_BYTES {
            return Err(invalid_package());
        }
        let package: Package =
            serde_json::from_reader(file.take(MAX_BYTES + 1)).map_err(|_| invalid_package())?;
        if package.format != FORMAT
            || package.schema_version != 1
            || checksum(package.settings)? != package.sha256
        {
            return Err(invalid_package());
        }
        Ok(package.settings)
    }

    fn checksum(settings: PortableAppearance) -> AppResult<String> {
        let bytes = serde_json::to_vec(&settings).map_err(|_| invalid_package())?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    fn invalid_package() -> AppErrorDto {
        AppErrorDto::new(
            "appearance.package_invalid",
            "外观设置数据包的格式、版本或摘要无法验证",
        )
    }

    #[test]
    fn round_trip_keeps_false_and_detects_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("appearance.json");
        write(
            &path,
            PortableAppearance {
                theme: AppearanceTheme::Dark,
                navigation_layout: AppearanceNavigation::Horizontal,
                workspace_tabs_enabled: false,
                sidebar_collapsed: false,
            },
        )
        .unwrap();
        let settings = read(&path).unwrap();
        assert!(matches!(settings.theme, AppearanceTheme::Dark));
        assert!(matches!(
            settings.navigation_layout,
            AppearanceNavigation::Horizontal
        ));
        assert!(!settings.workspace_tabs_enabled);
        assert!(!settings.sidebar_collapsed);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("dark", "light")).unwrap();
        assert_eq!(
            read(&path).err().unwrap().code,
            "appearance.package_invalid"
        );
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TrayThemeFile {
    version: u8,
    theme: AppearanceTheme,
}

// WebView preferences remain authoritative. A cold background launch has no
// localStorage, so mirror only the enum needed to paint the first native menu.
pub(crate) struct TrayTheme {
    path: std::path::PathBuf,
    theme: parking_lot::Mutex<AppearanceTheme>,
    written: parking_lot::Mutex<AppearanceTheme>,
}

impl TrayTheme {
    pub(crate) fn open(root: &std::path::Path) -> std::sync::Arc<Self> {
        let path = root.join("tray-theme.json");
        let read = || {
            super::cloud_document_files::ensure_safe_path(&path).ok()?;
            let file = std::fs::File::open(&path).ok()?;
            let stored: TrayThemeFile = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
            (stored.version == 1).then_some(stored.theme)
        };
        let theme = read().unwrap_or(AppearanceTheme::System);
        std::sync::Arc::new(Self {
            theme: parking_lot::Mutex::new(theme),
            written: parking_lot::Mutex::new(theme),
            path,
        })
    }

    pub(crate) fn current(&self) -> AppearanceTheme {
        *self.theme.lock()
    }

    pub(crate) fn select(&self, theme: AppearanceTheme) -> bool {
        let mut current = self.theme.lock();
        let changed = *current != theme;
        *current = theme;
        changed || self.written.try_lock().is_none_or(|written| *written != theme)
    }

    pub(crate) fn flush(&self) -> crate::error::AppResult<()> {
        let mut written = self.written.lock();
        let theme = self.current();
        if *written == theme { return Ok(()); }
        super::cloud_document_files::ensure_safe_path(&self.path)?;
        super::cloud_document_files::atomic_json(&self.path, &TrayThemeFile { version: 1, theme })?;
        *written = theme;
        Ok(())
    }
}

#[cfg(test)]
mod tray_tests {
    use super::*;
    #[test]
    fn native_theme_survives_a_windowless_start_and_ignores_unknown_settings() {
        let root = tempfile::tempdir().unwrap();
        let load = || TrayTheme::open(root.path());
        assert_eq!(load().current(), AppearanceTheme::System);
        for theme in [AppearanceTheme::Dark, AppearanceTheme::Light, AppearanceTheme::System] {
            let pref = load();
            assert!(pref.select(theme));
            pref.flush().unwrap();
            assert!(!pref.select(theme));
            assert_eq!(load().current(), theme);
        }
        for invalid in [r#"{"version":2,"theme":"dark"}"#,r#"{"version":1,"theme":"dark","extra":null}"#,"broken"] {
            std::fs::write(load().path.clone(),invalid).unwrap();
            assert_eq!(load().current(), AppearanceTheme::System);
        }
    }
}
