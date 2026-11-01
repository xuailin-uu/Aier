use std::{collections::HashSet, path::PathBuf};

use serde::{Deserialize, Serialize};
use specta::Type;

use super::{
    configuration::{
        CollectionKeyValue, MAX_CONFIG_ROWS, MAX_VALUE_BYTES, StoredKeyValue, sensitive_key,
    },
    domain::{error, validate_id},
};
use crate::error::AppResult;

pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_UPLOAD_BYTES: u64 = 64 * 1024 * 1024;
pub const UPLOAD_CHUNK_BYTES: usize = 64 * 1024;
pub const MAX_DEFINITION_BYTES: usize = 3 * 1024 * 1024 - 16 * 1024;
pub const MAX_PROTECTED_DEFINITION_BYTES: usize = 3 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_encoding_rejects_escape_expansion_and_body_budget_counts_utf8() {
        assert!(encode_bounded(&"\0".repeat(1024), 2048).is_err());
        assert_eq!(
            encode_bounded(&"中文", 32).unwrap().as_slice(),
            "\"中文\"".as_bytes()
        );
        let mut http = CollectionHttpConfiguration::default();
        http.body.text.text = "中".repeat(MAX_BODY_BYTES / 3 + 1);
        assert_eq!(
            validate_http(&http).unwrap_err().code,
            "collection.body_limit"
        );
    }
    #[test]
    fn eight_defaults_are_unique_and_derived_headers_cannot_be_disabled_or_edited() {
        let mut http = CollectionHttpConfiguration::default();
        validate_http(&http).unwrap();
        http.default_headers[1].enabled = false;
        assert!(validate_http(&http).is_err());
        http.default_headers[1].enabled = true;
        http.default_headers[1].value = Some("spoof".into());
        assert!(validate_http(&http).is_err());
        http.default_headers[1] = http.default_headers[0].clone();
        assert!(validate_http(&http).is_err());
    }
}

// Bound serialization before allocating the complete JSON: a text body full of
// escaped characters can otherwise grow many times beyond its UTF-8 input size.
pub(crate) fn encode_bounded<T: Serialize>(
    value: &T,
    limit: usize,
) -> AppResult<zeroize::Zeroizing<Vec<u8>>> {
    struct Writer {
        bytes: zeroize::Zeroizing<Vec<u8>>,
        limit: usize,
        exceeded: bool,
    }
    impl std::io::Write for Writer {
        fn write(&mut self, value: &[u8]) -> std::io::Result<usize> {
            if value.len() > self.limit.saturating_sub(self.bytes.len()) {
                self.exceeded = true;
                return Err(std::io::Error::other("definition_limit"));
            }
            let needed = self.bytes.len() + value.len();
            if needed > self.bytes.capacity() {
                let capacity = self
                    .bytes
                    .capacity()
                    .max(1024)
                    .saturating_mul(2)
                    .max(needed)
                    .min(self.limit);
                let additional = capacity - self.bytes.len();
                self.bytes.reserve_exact(additional);
            }
            self.bytes.extend_from_slice(value);
            Ok(value.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Writer {
        bytes: zeroize::Zeroizing::new(Vec::new()),
        limit,
        exceeded: false,
    };
    if serde_json::to_writer(&mut writer, value).is_err() {
        return Err(if writer.exceeded {
            error(
                "payload_limit",
                "接口快照编码后超过存储上限（3 MiB，含保护开销），请减少其他草稿",
            )
        } else {
            error("invalid_definition", "接口配置无法编码")
        });
    }
    Ok(writer.bytes)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionBodyKind {
    #[default]
    None,
    Json,
    Text,
    Raw,
    Xml,
    FormData,
    File,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionBodyText {
    pub json: String,
    pub text: String,
    pub raw: String,
    pub xml: String,
}
impl CollectionBodyText {
    pub fn selected(&self, kind: CollectionBodyKind) -> Option<&str> {
        match kind {
            CollectionBodyKind::Json => Some(&self.json),
            CollectionBodyKind::Text => Some(&self.text),
            CollectionBodyKind::Raw => Some(&self.raw),
            CollectionBodyKind::Xml => Some(&self.xml),
            _ => None,
        }
    }
    fn bytes(&self) -> usize {
        self.json.len() + self.text.len() + self.raw.len() + self.xml.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionBodyFile {
    pub id: String,
    pub name: String,
    pub size: u32,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionRequestBody {
    pub kind: CollectionBodyKind,
    pub text: CollectionBodyText,
    pub form_data: Vec<CollectionKeyValue>,
    pub file: Option<CollectionBodyFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionDefaultHeaderKind {
    RequestId,
    Host,
    UserAgent,
    Connection,
    Accept,
    AcceptEncoding,
    ContentLength,
    ContentType,
}
impl CollectionDefaultHeaderKind {
    pub const ALL: [Self; 8] = [
        Self::RequestId,
        Self::Host,
        Self::UserAgent,
        Self::Connection,
        Self::Accept,
        Self::AcceptEncoding,
        Self::ContentLength,
        Self::ContentType,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::RequestId => "request-Id",
            Self::Host => "Host",
            Self::UserAgent => "User-Agent",
            Self::Connection => "Connection",
            Self::Accept => "Accept",
            Self::AcceptEncoding => "Accept-Encoding",
            Self::ContentLength => "Content-Length",
            Self::ContentType => "Content-Type",
        }
    }
    pub fn editable(self) -> bool {
        matches!(
            self,
            Self::UserAgent | Self::Connection | Self::Accept | Self::AcceptEncoding
        )
    }
    pub fn required(self) -> bool {
        matches!(self, Self::Host | Self::ContentLength | Self::ContentType)
    }
    fn initial(self) -> Option<String> {
        match self {
            Self::UserAgent => Some(format!("DeveloperToolbox/{}", env!("CARGO_PKG_VERSION"))),
            Self::Connection => Some("keep-alive".into()),
            Self::Accept => Some("*/*".into()),
            Self::AcceptEncoding => Some("gzip, deflate, br".into()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionDefaultHeader {
    pub kind: CollectionDefaultHeaderKind,
    pub enabled: bool,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionHttpConfiguration {
    pub body: CollectionRequestBody,
    pub default_headers: Vec<CollectionDefaultHeader>,
    pub settings: super::settings::CollectionRequestSettings,
}
impl Default for CollectionHttpConfiguration {
    fn default() -> Self {
        Self {
            body: CollectionRequestBody::default(),
            settings: super::settings::CollectionRequestSettings::default(),
            default_headers: CollectionDefaultHeaderKind::ALL
                .into_iter()
                .map(|kind| CollectionDefaultHeader {
                    kind,
                    enabled: true,
                    value: kind.initial(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredBodyFile {
    pub selection: CollectionBodyFile,
    pub path: PathBuf,
    pub identity: String,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredRequestBody {
    pub kind: CollectionBodyKind,
    pub text: CollectionBodyText,
    pub form_data: Vec<StoredKeyValue>,
    pub file: Option<StoredBodyFile>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredHttpConfiguration {
    pub body: StoredRequestBody,
    pub default_headers: Vec<CollectionDefaultHeader>,
    #[serde(default)]
    pub settings: super::settings::CollectionRequestSettings,
}
impl Default for StoredHttpConfiguration {
    fn default() -> Self {
        Self {
            body: StoredRequestBody::default(),
            settings: super::settings::CollectionRequestSettings::default(),
            default_headers: CollectionHttpConfiguration::default().default_headers,
        }
    }
}
impl StoredHttpConfiguration {
    pub fn validate(&self) -> AppResult<()> {
        validate_http(&self.view())?;
        let bytes = self.body.text.bytes()
            + self
                .body
                .form_data
                .iter()
                .map(|row| row.key.len() + row.value.len())
                .sum::<usize>();
        if bytes > MAX_BODY_BYTES
            || self
                .body
                .form_data
                .iter()
                .any(|row| row.value.len() > MAX_VALUE_BYTES)
        {
            return Err(error("body_limit", "实际请求体草稿超过大小上限"));
        }
        if let Some(file) = &self.body.file
            && (file.path.as_os_str().len() > 32768
                || file.identity.is_empty()
                || file.identity.len() > 256)
        {
            return Err(error("invalid_file", "受保护文件引用无效"));
        }
        Ok(())
    }
    pub fn view(&self) -> CollectionHttpConfiguration {
        CollectionHttpConfiguration {
            body: CollectionRequestBody {
                kind: self.body.kind,
                text: self.body.text.clone(),
                form_data: self
                    .body
                    .form_data
                    .iter()
                    .map(StoredKeyValue::view)
                    .collect(),
                file: self.body.file.as_ref().map(|file| file.selection.clone()),
            },
            default_headers: self.default_headers.clone(),
            settings: self.settings.clone(),
        }
    }
}

pub fn validate_http(configuration: &CollectionHttpConfiguration) -> AppResult<()> {
    let body = &configuration.body;
    if body.form_data.len() > MAX_CONFIG_ROWS {
        return Err(error("body_row_limit", "form-data 最多允许 256 行"));
    }
    let mut row_ids = HashSet::new();
    let mut bytes = body.text.bytes();
    for row in &body.form_data {
        validate_id(&row.id)?;
        if !row_ids.insert(&row.id)
            || row.key.is_empty()
            || row.key.len() > 256
            || row.key.chars().any(char::is_control)
            || row.value.len() > MAX_VALUE_BYTES
        {
            return Err(error("invalid_body", "form-data 行标识、名称或值无效"));
        }
        if (sensitive_key(&row.key) && !row.secret)
            || (row.secret && !row.value.is_empty())
            || (!row.secret && (row.has_secret || row.secret_draft.is_some()))
        {
            return Err(error(
                "secret_required",
                "form-data 敏感值必须通过受保护输入填写",
            ));
        }
        if let Some(id) = &row.secret_draft {
            validate_id(id)?;
        }
        bytes = bytes.saturating_add(row.key.len() + row.value.len());
    }
    if bytes > MAX_BODY_BYTES {
        return Err(error(
            "body_limit",
            "请求体各类型草稿合计超过 2 MiB 上限，请清空不再使用的草稿",
        ));
    }
    if let Some(file) = &body.file {
        validate_id(&file.id)?;
        if file.name.is_empty()
            || file.name.len() > 1024
            || file.name.chars().any(char::is_control)
            || u64::from(file.size) > MAX_UPLOAD_BYTES
        {
            return Err(error("invalid_file", "文件选择引用无效，请重新选择"));
        }
    }
    if configuration.default_headers.len() != 8 {
        return Err(error(
            "invalid_default_headers",
            "默认请求头配置必须包含固定的八项",
        ));
    }
    let mut kinds = HashSet::new();
    for header in &configuration.default_headers {
        if !kinds.insert(header.kind)
            || (header.kind.editable() && header.value.is_none())
            || (!header.kind.editable() && header.value.is_some())
            || (header.kind.required() && !header.enabled)
        {
            return Err(error(
                "managed_header",
                "系统请求头不可修改，请保留自动派生配置",
            ));
        }
        if let Some(value) = &header.value {
            if value.len() > MAX_VALUE_BYTES {
                return Err(error("header_limit", "默认请求头值超过上限"));
            }
            reqwest::header::HeaderValue::from_str(value)
                .map_err(|_| error("invalid_header", "默认请求头值包含非法字符"))?;
        }
    }
    Ok(())
}
