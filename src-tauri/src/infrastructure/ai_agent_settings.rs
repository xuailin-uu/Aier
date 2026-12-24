use super::{
    cloud_document_files::{atomic_json, ensure_safe_path},
    protection::DataProtector,
};
use crate::{
    error::{AppErrorDto, AppResult},
    modules::ai::agent_settings::AiAgentSettings,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u32,
    protected: String,
}

#[derive(Clone)]
pub(crate) struct AgentSettingsFile {
    path: PathBuf,
    protector: Arc<dyn DataProtector>,
}

fn unreadable() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_settings_unreadable",
        "智能体配置无法读取，请检查配置文件或重新保存",
    )
}

impl AgentSettingsFile {
    pub fn new(root: &Path, protector: Arc<dyn DataProtector>) -> Self {
        Self {
            path: root.join("ai-agent-settings.json"),
            protector,
        }
    }

    pub fn load(&self) -> AppResult<AiAgentSettings> {
        ensure_safe_path(&self.path).map_err(|_| unreadable())?;
        match self.path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
            Ok(meta) if meta.is_file() && meta.len() <= 512 * 1024 => {}
            _ => return Err(unreadable()),
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&self.path)
            .and_then(|f| f.take(512 * 1024 + 1).read_to_end(&mut bytes))
            .map_err(|_| unreadable())?;
        let stored: Stored = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
        if stored.version != 1 {
            return Err(unreadable());
        }
        let raw = Zeroizing::new(
            self.protector.unprotect(
                &STANDARD
                    .decode(stored.protected)
                    .map_err(|_| unreadable())?,
            )?,
        );
        let mut settings: AiAgentSettings =
            serde_json::from_slice(&raw).map_err(|_| unreadable())?;
        // Retire the old cumulative deadline without invalidating other saved preferences.
        settings.parameters.remove("SUBAGENT_TIMEOUT_S");
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&self, settings: &AiAgentSettings) -> AppResult<()> {
        settings.validate()?;
        let raw = Zeroizing::new(serde_json::to_vec(settings).map_err(|_| unreadable())?);
        let protected = STANDARD.encode(self.protector.protect(&raw)?);
        atomic_json(
            &self.path,
            &Stored {
                version: 1,
                protected,
            },
        )
        .map_err(|_| AppErrorDto::new("ai.agent_settings_save_failed", "无法保存智能体配置"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn windows_agent_settings_save_reopen_and_replace_with_user_protection() {
        use crate::infrastructure::protection::UserDataProtector;
        let dir = tempfile::tempdir().unwrap();
        let open = || AgentSettingsFile::new(dir.path(), Arc::new(UserDataProtector));
        let mut settings = open().load().unwrap();
        settings.instructions = "中文任务说明".into();
        settings.parameters.insert("MAX_SUBAGENTS".into(), 100);
        settings
            .parameters
            .insert("MAX_PARALLEL_SUBAGENTS".into(), 50);
        open().save(&settings).unwrap();
        let mut saved = open().load().unwrap();
        assert_eq!(saved.parameters, settings.parameters);
        assert_eq!(saved.instructions, settings.instructions);
        saved.parameters.clear();
        open().save(&saved).unwrap();
        assert!(open().load().unwrap().parameters.is_empty());
        assert_eq!(open().load().unwrap().instructions, settings.instructions);
    }

    #[test]
    fn agent_settings_roundtrip_preserves_old_snapshot_and_rejects_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let store = AgentSettingsFile::new(
            dir.path(),
            Arc::new(crate::infrastructure::protection::TestDataProtector),
        );
        let mut config = store.load().unwrap();
        assert!(config.instructions.is_empty());
        assert!(!config.render_ui_enabled);
        config.render_ui_enabled = true;
        config.instructions = "使用中文".into();
        config.parameters.insert("MAX_SUBAGENTS".into(), 2);
        store.save(&config).unwrap();
        assert!(
            !std::fs::read_to_string(&store.path)
                .unwrap()
                .contains("使用中文")
        );
        config.instructions = "x".repeat(9000);
        assert!(store.save(&config).is_err());
        assert_eq!(store.load().unwrap().instructions, "使用中文");
        assert_eq!(store.load().unwrap().parameters["MAX_SUBAGENTS"], 2);
        let legacy: AiAgentSettings =
            serde_json::from_str(r#"{"instructions":"旧版","environment":[]}"#).unwrap();
        assert!(legacy.parameters.is_empty());
        assert!(!legacy.render_ui_enabled);
        assert!(store.load().unwrap().render_ui_enabled);
        config.instructions = "使用中文".into();
        config.render_ui_enabled = false;
        store.save(&config).unwrap();
        assert!(!store.load().unwrap().render_ui_enabled);
        legacy.validate().unwrap();
        std::fs::write(&store.path, "{}").unwrap();
        assert!(store.load().is_err());
    }
}
