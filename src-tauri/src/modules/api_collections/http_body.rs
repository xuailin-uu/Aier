use super::{body::*, domain::error, http_service::RunContext, protocol::CollectionHttpMethod};
use crate::error::AppResult;
use reqwest::{
    header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderValue},
    multipart::Form,
};
use std::{collections::HashSet, io::Read, sync::Arc};

struct UploadFile {
    file: Option<std::fs::File>,
    released: tokio_util::sync::CancellationToken,
}
impl Drop for UploadFile {
    fn drop(&mut self) {
        // Signal only after the unique read handle is closed, including when
        // a detached transport or blocking-job output is dropped later.
        drop(self.file.take());
        self.released.cancel();
    }
}

pub(super) enum PreparedBody {
    None,
    Text(String),
    Multipart(Form),
    File(StoredBodyFile),
}

impl PreparedBody {
    pub(super) async fn apply(
        self,
        mut builder: reqwest::RequestBuilder,
        context: &Arc<RunContext>,
    ) -> AppResult<reqwest::RequestBuilder> {
        match self {
            Self::None => {}
            Self::Text(text) => builder = builder.header(CONTENT_LENGTH, text.len()).body(text),
            Self::Multipart(form) => builder = builder.multipart(form),
            Self::File(selected) => {
                let size = u64::from(selected.selection.size);
                let released = tokio_util::sync::CancellationToken::new();
                *context.upload_released.lock() = Some(released.clone());
                let mut upload = UploadFile {
                    file: None,
                    released,
                };
                let file = context
                    .file_io(move || {
                        upload.file = Some(super::files::open_selected(&selected)?);
                        Ok(upload)
                    })
                    .await?;
                // Pull one bounded chunk only when the transport is ready. Each disk job
                // remains tracked if the stream is dropped while its read is in flight.
                let stream = futures::stream::try_unfold(
                    (file, size, context.clone()),
                    |(mut file, remaining, context)| async move {
                        if remaining == 0 {
                            return Ok::<_, crate::error::AppErrorDto>(None);
                        }
                        let (file, chunk) = context
                            .file_io(move || {
                                let mut bytes = vec![0; UPLOAD_CHUNK_BYTES.min(remaining as usize)];
                                let count = file
                                    .file
                                    .as_mut()
                                    .ok_or_else(|| error("file_read_failed", "文件句柄已关闭"))?
                                    .read(&mut bytes)
                                    .map_err(|_| {
                                        error(
                                            "file_read_failed",
                                            "文件读取失败，请检查访问权限后重新选择",
                                        )
                                    })?;
                                if count == 0 {
                                    return Err(error(
                                        "file_changed",
                                        "文件长度发生变化，请重新选择文件",
                                    ));
                                }
                                bytes.truncate(count);
                                Ok((file, bytes))
                            })
                            .await?;
                        let left = remaining - chunk.len() as u64;
                        Ok(Some((chunk, (file, left, context))))
                    },
                );
                builder = builder
                    .header(CONTENT_LENGTH, size)
                    .body(reqwest::Body::wrap_stream(stream));
            }
        }
        Ok(builder)
    }
}

pub(super) fn prepare_body(
    http: StoredHttpConfiguration,
    method: CollectionHttpMethod,
    headers: &mut HeaderMap,
    sensitive: &mut HashSet<String>,
) -> AppResult<PreparedBody> {
    if matches!(
        method,
        CollectionHttpMethod::Trace | CollectionHttpMethod::Connect
    ) && http.body.kind != CollectionBodyKind::None
    {
        return Err(error(
            "method_body",
            "TRACE 和 CONNECT 不支持请求体，请选择“无”",
        ));
    }
    for header in http.default_headers.into_iter().filter(|row| row.enabled) {
        if headers.contains_key(header.kind.name()) {
            continue;
        }
        let value = match header.kind {
            CollectionDefaultHeaderKind::RequestId => http
                .settings
                .request_id
                .then(|| uuid::Uuid::new_v4().to_string()),
            _ => header.value,
        };
        if let Some(value) = value {
            headers.insert(
                header.kind.name(),
                HeaderValue::from_str(&value)
                    .map_err(|_| error("invalid_header", "默认请求头值无效"))?,
            );
        }
    }
    if headers.get_all(CONTENT_TYPE).iter().count() > 1 {
        return Err(error("invalid_header", "Content-Type 请求头只能有一项"));
    }
    let (body, content_type) = match http.body.kind {
        CollectionBodyKind::None => (PreparedBody::None, None),
        CollectionBodyKind::Json => {
            serde_json::from_str::<serde::de::IgnoredAny>(&http.body.text.json)
                .map_err(|_| error("invalid_json", "JSON 请求体格式无效，请修正后发送"))?;
            (
                PreparedBody::Text(http.body.text.json),
                Some("application/json".to_owned()),
            )
        }
        CollectionBodyKind::Text => (
            PreparedBody::Text(http.body.text.text),
            Some("text/plain; charset=utf-8".to_owned()),
        ),
        CollectionBodyKind::Raw => (PreparedBody::Text(http.body.text.raw), None),
        CollectionBodyKind::Xml => (
            PreparedBody::Text(http.body.text.xml),
            Some("application/xml".to_owned()),
        ),
        CollectionBodyKind::FormData => {
            let mut form = Form::new();
            for row in http.body.form_data.into_iter().filter(|row| row.enabled) {
                if row.secret && !row.value.is_empty() {
                    sensitive.insert(row.value.clone());
                }
                form = form.text(row.key, row.value);
            }
            let content_type = format!("multipart/form-data; boundary={}", form.boundary());
            if headers
                .get(CONTENT_TYPE)
                .is_some_and(|value| value.as_bytes() != content_type.as_bytes())
            {
                return Err(error(
                    "multipart_content_type",
                    "form-data 的 Content-Type 和 boundary 由发送端生成，请移除手填 Content-Type",
                ));
            }
            (PreparedBody::Multipart(form), None)
        }
        CollectionBodyKind::File => (
            PreparedBody::File(
                http.body
                    .file
                    .ok_or_else(|| error("file_required", "请先选择请求体文件"))?,
            ),
            Some("application/octet-stream".to_owned()),
        ),
    };
    if !headers.contains_key(CONTENT_TYPE)
        && let Some(content_type) = content_type
    {
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&content_type)
                .map_err(|_| error("invalid_header", "无法生成正文类型"))?,
        );
    }
    Ok(body)
}

pub(super) fn managed_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "content-length"
            | "transfer-encoding"
            | "proxy-authorization"
            | "proxy-connection"
            | "upgrade"
    )
}
