use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Copy, Deserialize, Serialize, Type)]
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
