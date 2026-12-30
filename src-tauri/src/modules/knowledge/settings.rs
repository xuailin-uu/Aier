use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::parser_engines::domain::{
    MINERU_V4_LANGUAGES, MINERU_V4_MAX_BATCH_SIZE, ParserEngineKind,
};
use crate::modules::vector_databases::domain::VectorDatabaseEngine;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeModelSettings {
    pub llm_model_id: Option<String>,
    pub embedding_model_id: Option<String>,
    pub rerank_model_id: Option<String>,
    pub embedding_dimensions: Option<u32>,
    pub embedding_batch_size: u16,
    #[serde(default = "default_embedding_concurrency")]
    pub embedding_concurrency: u8,
}

fn default_embedding_concurrency() -> u8 {
    1
}

impl KnowledgeModelSettings {
    pub(super) fn embedding_limit(&self) -> AppResult<u8> {
        if !(1..=16).contains(&self.embedding_concurrency) {
            return Err(settings_error(
                "invalid_embedding_concurrency",
                "向量模型调用并发数必须为 1–16",
            ));
        }
        Ok(self.embedding_concurrency)
    }
}

impl Default for KnowledgeModelSettings {
    fn default() -> Self {
        Self {
            llm_model_id: None,
            embedding_model_id: None,
            rerank_model_id: None,
            embedding_dimensions: None,
            embedding_batch_size: 32,
            embedding_concurrency: default_embedding_concurrency(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeStorageSettings {
    pub engine: Option<VectorDatabaseEngine>,
    pub dimensions: Option<u32>,
    pub connection_updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeParserRule {
    pub file_type: String,
    pub engine: ParserEngineKind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeMinerUModelVersion {
    #[default]
    Auto,
    Pipeline,
    Vlm,
    #[serde(rename = "MinerU-HTML")]
    MinerUHtml,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeMinerUSettings {
    pub model_version: KnowledgeMinerUModelVersion,
    pub batch_enabled: bool,
    pub batch_size: u8,
    pub is_ocr: bool,
    pub enable_formula: bool,
    pub enable_table: bool,
    pub language: String,
    pub page_ranges: Option<String>,
}

impl Default for KnowledgeMinerUSettings {
    fn default() -> Self {
        Self {
            model_version: KnowledgeMinerUModelVersion::Auto,
            batch_enabled: true,
            batch_size: 10,
            is_ocr: false,
            enable_formula: true,
            enable_table: true,
            language: "ch".into(),
            page_ranges: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeParsingSettings {
    pub rules: Vec<KnowledgeParserRule>,
    #[serde(default)]
    pub miner_u: KnowledgeMinerUSettings,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeChunkStrategy {
    #[default]
    Auto,
    Heading,
    Structure,
    Length,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeChunkSettings {
    pub strategy: KnowledgeChunkStrategy,
    pub chunk_size: u16,
    pub overlap: u16,
    pub separators: Vec<String>,
    pub parent_child: bool,
    pub parent_size: u16,
    pub child_size: u16,
    pub generate_questions: bool,
    pub question_count: u8,
    pub question_requirements: String,
}

impl Default for KnowledgeChunkSettings {
    fn default() -> Self {
        Self {
            strategy: KnowledgeChunkStrategy::Auto,
            chunk_size: 512,
            overlap: 80,
            separators: vec![
                "\n\n".into(),
                "\n".into(),
                "。".into(),
                "！".into(),
                "?".into(),
                "；".into(),
                ";".into(),
            ],
            parent_child: false,
            parent_size: 4096,
            child_size: 384,
            generate_questions: false,
            question_count: 3,
            question_requirements: String::new(),
        }
    }
}

pub const KNOWLEDGE_FILE_TYPES: &[&str] = &[
    "docx",
    "doc",
    "pptx",
    "xlsx",
    "xls",
    "csv",
    "image",
    "code",
    "html",
    "htm",
    "json",
    "jsonl",
    "xml",
    "md",
    "txt",
    "complexPdf",
    "scannedPdf",
    "pdf",
];

fn default_engine(file_type: &str) -> ParserEngineKind {
    match file_type {
        "image" | "scannedPdf" | "complexPdf" | "pdf" => ParserEngineKind::MinerU,
        _ => ParserEngineKind::MarkItDown,
    }
}

fn default_parser(file_type: &str) -> KnowledgeParserRule {
    KnowledgeParserRule {
        file_type: file_type.into(),
        engine: default_engine(file_type),
    }
}

pub(super) fn supports_parser(file_type: &str, engine: ParserEngineKind) -> bool {
    engine == default_engine(file_type) || file_type == "pdf"
}

pub const KNOWLEDGE_SEPARATORS: [&str; 8] = ["\n\n", "\n", "。", "！", "?", "；", ";", " "];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeSettings {
    pub schema_version: u32,
    pub models: KnowledgeModelSettings,
    pub storage: KnowledgeStorageSettings,
    pub parsing: KnowledgeParsingSettings,
    pub chunking: KnowledgeChunkSettings,
}

impl Default for KnowledgeSettings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            models: KnowledgeModelSettings::default(),
            storage: KnowledgeStorageSettings::default(),
            parsing: KnowledgeParsingSettings {
                rules: KNOWLEDGE_FILE_TYPES
                    .iter()
                    .map(|file_type| default_parser(file_type))
                    .collect(),
                miner_u: KnowledgeMinerUSettings::default(),
            },
            chunking: KnowledgeChunkSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(
    tag = "section",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum KnowledgeSettingsPatch {
    Models(KnowledgeModelSettings),
    Storage(KnowledgeStorageSettings),
    Parsing(KnowledgeParsingSettings),
    Chunking(KnowledgeChunkSettings),
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveKnowledgeSettingsRequest {
    pub knowledge_base_id: String,
    pub patch: KnowledgeSettingsPatch,
}

pub fn settings_error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(format!("knowledge.{code}"), message)
}

impl KnowledgeSettings {
    pub(crate) fn from_storage(json: &str) -> serde_json::Result<Self> {
        let mut settings: Self = serde_json::from_str(json)?;
        // Old snapshots always contained all 13 original rules. Never fill in a partial IPC patch.
        let added = ["doc", "xlsx", "xls", "jsonl", "code"];
        let rules = &mut settings.parsing.rules;
        if rules.len() + added.len() == KNOWLEDGE_FILE_TYPES.len()
            && rules
                .iter()
                .all(|rule| !added.contains(&rule.file_type.as_str()))
        {
            rules.extend(added.into_iter().map(default_parser));
        }
        Ok(settings)
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.schema_version != 1 {
            return Err(settings_error("invalid_schema", "知识库配置版本不受支持"));
        }
        if !(1..=256).contains(&self.models.embedding_batch_size) {
            return Err(settings_error(
                "invalid_batch_size",
                "向量模型单次批次必须为 1–256",
            ));
        }
        self.models.embedding_limit()?;
        for dimensions in [self.models.embedding_dimensions, self.storage.dimensions]
            .into_iter()
            .flatten()
        {
            if !(1..=65536).contains(&dimensions) {
                return Err(settings_error(
                    "invalid_dimensions",
                    "向量维度必须为 1–65536",
                ));
            }
        }
        if self.models.embedding_dimensions.is_some()
            && self.storage.dimensions.is_some()
            && self.models.embedding_dimensions != self.storage.dimensions
        {
            return Err(settings_error(
                "dimension_mismatch",
                "Embedding 模型维度与向量存储维度不一致",
            ));
        }
        if self.storage.engine.is_some() && self.storage.dimensions.is_none() {
            return Err(settings_error(
                "storage_dimensions_required",
                "选择向量存储后请配置索引维度",
            ));
        }
        let chunks = &self.chunking;
        if !(100..=4000).contains(&chunks.chunk_size)
            || chunks.overlap > 500
            || chunks.overlap >= chunks.chunk_size
        {
            return Err(settings_error(
                "invalid_chunk_size",
                "分块大小需为 100–4000，重叠需为 0–500 且小于分块大小",
            ));
        }
        if !(512..=8192).contains(&chunks.parent_size)
            || !(64..=2048).contains(&chunks.child_size)
            || chunks.parent_size <= chunks.child_size
        {
            return Err(settings_error(
                "invalid_parent_child",
                "父块需为 512–8192，子块需为 64–2048，且父块大于子块",
            ));
        }
        if !(1..=10).contains(&chunks.question_count)
            || chunks.question_requirements.chars().count() > 2000
            || chunks.question_requirements.contains('\0')
        {
            return Err(settings_error(
                "invalid_questions",
                "问题数量需为 1–10，生成要求不能超过 2000 字符或包含空字符",
            ));
        }
        if chunks.generate_questions && self.models.llm_model_id.is_none() {
            return Err(settings_error(
                "llm_required",
                "启用 AI 问题生成前，请先在模型配置中选择 LLM",
            ));
        }
        let mut unique = std::collections::BTreeSet::new();
        if chunks.separators.is_empty()
            || chunks.separators.len() > KNOWLEDGE_SEPARATORS.len()
            || chunks.separators.iter().any(|value| {
                !KNOWLEDGE_SEPARATORS.contains(&value.as_str()) || !unique.insert(value)
            })
        {
            return Err(settings_error(
                "invalid_separators",
                "请按优先级选择不重复的有效分隔符",
            ));
        }
        let mut types = std::collections::BTreeSet::new();
        if self.parsing.rules.len() != KNOWLEDGE_FILE_TYPES.len() {
            return Err(settings_error(
                "invalid_parser_rules",
                "请为全部文件类型指定解析引擎",
            ));
        }
        for rule in &self.parsing.rules {
            let file_type = rule.file_type.as_str();
            if !KNOWLEDGE_FILE_TYPES.contains(&file_type) || !types.insert(file_type) {
                return Err(settings_error(
                    "invalid_parser_rules",
                    "解析规则包含未知或重复文件类型",
                ));
            }
            if !supports_parser(file_type, rule.engine) {
                return Err(settings_error(
                    "unsupported_parser",
                    "所选解析引擎不支持该文件类型",
                ));
            }
        }
        let miner_u = &self.parsing.miner_u;
        if !(1..=MINERU_V4_MAX_BATCH_SIZE as u8).contains(&miner_u.batch_size) {
            return Err(settings_error(
                "invalid_mineru_batch_size",
                "MinerU 单批解析文件数必须为 1–50",
            ));
        }
        if !MINERU_V4_LANGUAGES.contains(&miner_u.language.as_str()) {
            return Err(settings_error(
                "invalid_mineru_language",
                "所选 MinerU 文档语言不受支持",
            ));
        }
        if let Some(ranges) = miner_u
            .page_ranges
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if ranges.len() > 64
                || !ranges
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b',' | b'-' | b' '))
            {
                return Err(settings_error(
                    "invalid_mineru_page_ranges",
                    "页码范围仅支持数字、逗号和连字符（如 1-50 或 2,4-6）",
                ));
            }
        }
        Ok(())
    }

    pub fn apply(&mut self, patch: KnowledgeSettingsPatch) {
        match patch {
            KnowledgeSettingsPatch::Models(value) => {
                // A model change configures new indexes. Clearing it must not drop the
                // storage binding used by existing documents.
                if value.embedding_dimensions.is_some() && self.storage.engine.is_some() {
                    self.storage.dimensions = value.embedding_dimensions;
                }
                self.models = value;
            }
            KnowledgeSettingsPatch::Storage(value) => self.storage = value,
            KnowledgeSettingsPatch::Parsing(value) => self.parsing = value,
            KnowledgeSettingsPatch::Chunking(value) => self.chunking = value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedding_concurrency_preserves_legacy_defaults_and_validates_limits() {
        let mut legacy = serde_json::to_value(KnowledgeSettings::default()).unwrap();
        legacy["models"]
            .as_object_mut()
            .unwrap()
            .remove("embeddingConcurrency");
        let mut settings: KnowledgeSettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(settings.models.embedding_concurrency, 1);
        for concurrency in [1, 16] {
            settings.models.embedding_concurrency = concurrency;
            settings.validate().unwrap();
            let saved = serde_json::to_value(&settings).unwrap();
            assert_eq!(saved["models"]["embeddingConcurrency"], concurrency);
        }
        for concurrency in [0, 17] {
            settings.models.embedding_concurrency = concurrency;
            assert_eq!(
                settings.validate().unwrap_err().code,
                "knowledge.invalid_embedding_concurrency"
            );
        }
    }

    #[test]
    fn defaults_and_boundary_settings_are_valid() {
        let mut value = KnowledgeSettings::default();
        assert!(value.validate().is_ok());
        value.chunking.chunk_size = 100;
        value.chunking.overlap = 0;
        value.chunking.parent_size = 8192;
        value.chunking.child_size = 2048;
        value.models.embedding_batch_size = 256;
        assert!(value.validate().is_ok());
        value.models.embedding_batch_size = 257;
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_batch_size"
        );
    }

    #[test]
    fn mismatched_dimensions_and_invalid_structures_are_rejected() {
        let mut value = KnowledgeSettings::default();
        value.models.embedding_dimensions = Some(1024);
        value.storage.dimensions = Some(1536);
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.dimension_mismatch"
        );
        value.storage.dimensions = Some(1024);
        value.chunking.overlap = 512;
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_chunk_size"
        );
        value.chunking.overlap = 80;
        value.chunking.parent_size = value.chunking.child_size;
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_parent_child"
        );
    }

    #[test]
    fn questions_require_llm_and_separators_are_whitelisted() {
        let mut value = KnowledgeSettings::default();
        value.chunking.generate_questions = true;
        assert_eq!(value.validate().unwrap_err().code, "knowledge.llm_required");
        value.models.llm_model_id = Some(uuid::Uuid::new_v4().to_string());
        value.chunking.question_count = 11;
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_questions"
        );
        value.chunking.question_count = 10;
        value.chunking.separators = vec!["x".into()];
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_separators"
        );
        value.chunking.separators = vec!["。".into(), "。".into()];
        assert!(value.validate().is_err());
    }

    #[test]
    fn legacy_parser_rules_keep_the_saved_pdf_engine_and_gain_new_types() {
        let mut settings = KnowledgeSettings::default();
        let rules = &mut settings.parsing.rules;
        rules.retain(|r| !["doc", "xlsx", "xls", "jsonl", "code"].contains(&r.file_type.as_str()));
        rules
            .iter_mut()
            .find(|r| r.file_type == "pdf")
            .unwrap()
            .engine = ParserEngineKind::MarkItDown;
        assert_eq!(
            settings.validate().unwrap_err().code,
            "knowledge.invalid_parser_rules"
        );
        let upgraded =
            KnowledgeSettings::from_storage(&serde_json::to_string(&settings).unwrap()).unwrap();
        upgraded.validate().unwrap();
        for rule in &upgraded.parsing.rules {
            if ["pdf", "doc", "xlsx", "xls", "jsonl", "code"].contains(&rule.file_type.as_str()) {
                assert_eq!(rule.engine, ParserEngineKind::MarkItDown);
            }
        }
        assert_eq!(
            KnowledgeSettings::from_storage(&serde_json::to_string(&upgraded).unwrap()).unwrap(),
            upgraded
        );
    }

    #[test]
    fn parser_mapping_rejects_unknown_duplicate_or_unsupported_types() {
        let mut value = KnowledgeSettings::default();
        value.parsing.rules[0].engine = ParserEngineKind::MinerU;
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.unsupported_parser"
        );
        value.parsing.rules[0].engine = ParserEngineKind::MarkItDown;
        value.parsing.rules[0].file_type = "unknown".into();
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_parser_rules"
        );
        assert!(
            serde_json::from_value::<KnowledgeSettingsPatch>(serde_json::json!({
                "section": "chunking", "value": {"unknown": true}
            }))
            .is_err()
        );
    }

    #[test]
    fn mineru_batch_settings_validate_bounds_and_legacy_defaults() {
        let legacy: KnowledgeParsingSettings = serde_json::from_value(serde_json::json!({
            "rules": [{"fileType": "pdf", "engine": "mineru"}]
        }))
        .expect("legacy parsing settings without minerU field");
        assert_eq!(legacy.miner_u, KnowledgeMinerUSettings::default());

        let mut value = KnowledgeSettings::default();
        value.parsing.miner_u.batch_size = 50;
        value.parsing.miner_u.page_ranges = Some("1-20, 25--28".into());
        assert!(value.validate().is_ok());

        value.parsing.miner_u.batch_size = 51;
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_mineru_batch_size"
        );
        value.parsing.miner_u.batch_size = 10;
        value.parsing.miner_u.language = "unknown".into();
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_mineru_language"
        );
        value.parsing.miner_u.language = "ch".into();
        value.parsing.miner_u.page_ranges = Some("1-5;drop".into());
        assert_eq!(
            value.validate().unwrap_err().code,
            "knowledge.invalid_mineru_page_ranges"
        );
    }
}
