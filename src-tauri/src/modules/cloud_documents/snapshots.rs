//! Validation of editor-native data at the WebView boundary. The native JSON is
//! preserved verbatim so engine metadata, geometry and text marks round-trip.
use super::domain::*;
use crate::error::AppResult;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoardData {
    r#type: String,
    version: u32,
    #[serde(default)]
    source: Option<String>,
    elements: Vec<Value>,
    viewport: Value,
    #[serde(default)]
    theme: Option<Value>,
}
fn invalid(message: &str) -> crate::error::AppErrorDto {
    cloud_error("invalid_snapshot", message)
}

pub(crate) fn validate_board(content: &str) -> AppResult<()> {
    let board: BoardData =
        serde_json::from_str(content).map_err(|_| invalid("画板快照格式无效"))?;
    if board.r#type != "drawnix"
        || board.version != 1
        || board
            .source
            .as_ref()
            .is_some_and(|source| source.len() > 160)
    {
        return Err(invalid("画板格式或版本不受支持"));
    }
    let zoom = board
        .viewport
        .get("zoom")
        .and_then(Value::as_f64)
        .ok_or_else(|| invalid("画板缩放无效"))?;
    if !(0.01..=100.0).contains(&zoom) {
        return Err(invalid("画板缩放超出范围"));
    }
    if let Some(origin) = board.viewport.get("origination") {
        validate_points(origin, true)?;
    }
    let mut elements = 0usize;
    let mut nodes = 0usize;
    let mut pixels = 0usize;
    let mut ids = std::collections::HashSet::new();
    let mut pending = board
        .elements
        .iter()
        .map(|value| (value, 0, true, false))
        .collect::<Vec<_>>();
    if let Some(theme) = &board.theme {
        pending.push((theme, 0, false, false));
    }
    while let Some((value, depth, element, image)) = pending.pop() {
        nodes += 1;
        if depth > 48 || nodes > 500_000 {
            return Err(invalid("画板结构超过限制"));
        }
        match value {
            Value::Object(object) => {
                if element {
                    elements += 1;
                    let id = object
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| invalid("画板元素缺少标识"))?;
                    if id.is_empty() || id.len() > 160 || !ids.insert(id) || elements > 2_000 {
                        return Err(invalid("画板元素标识重复或超过 2,000 个元素"));
                    }
                    if object.get("type").and_then(Value::as_str).is_none() {
                        return Err(invalid("画板元素缺少类型"));
                    }
                }
                let image = image || object.get("type").and_then(Value::as_str) == Some("image");
                for (key, child) in object {
                    if key == "points" {
                        validate_points(child, false)?;
                    }
                    if key == "url" {
                        if let Some(url) = child.as_str() {
                            if image || url.starts_with("data:image/") {
                                validate_image(url, &mut pixels)?;
                            } else if url.contains(':')
                                && !["https:", "http:", "mailto:"]
                                    .iter()
                                    .any(|scheme| url.to_ascii_lowercase().starts_with(scheme))
                            {
                                return Err(invalid("画板链接协议不受支持"));
                            }
                        } else {
                            return Err(invalid("图片或链接地址无效"));
                        }
                    }
                    // Plait mind children are elements; Slate text children are not.
                    let children_are_elements = element && key == "children";
                    pending.push((child, depth + 1, children_are_elements, key == "image"));
                }
            }
            Value::Array(values) => pending.extend(
                values
                    .iter()
                    .map(|child| (child, depth + 1, element, image)),
            ),
            _ if element => return Err(invalid("画板元素无效")),
            _ => {}
        }
    }
    Ok(())
}
fn validate_points(value: &Value, single: bool) -> AppResult<()> {
    let array = value.as_array().ok_or_else(|| invalid("画板坐标无效"))?;
    if single {
        if array.len() != 2
            || array
                .iter()
                .any(|n| !n.as_f64().is_some_and(|number| number.abs() <= 1_000_000.0))
        {
            return Err(invalid("画板坐标超出范围"));
        }
    } else {
        for point in array {
            validate_points(point, true)?;
        }
    }
    Ok(())
}
fn validate_image(url: &str, pixels: &mut usize) -> AppResult<()> {
    let (header, data) = url
        .split_once(',')
        .ok_or_else(|| invalid("画板图片必须为本地嵌入图片"))?;
    let expected = match header {
        "data:image/png;base64" => imagesize::ImageType::Png,
        "data:image/jpeg;base64" => imagesize::ImageType::Jpeg,
        "data:image/webp;base64" => imagesize::ImageType::Webp,
        _ => return Err(invalid("画板图片只支持 PNG、JPEG 和 WebP")),
    };
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| invalid("画板图片编码无效"))?;
    if imagesize::image_type(&bytes).ok() != Some(expected) {
        return Err(invalid("画板图片类型与内容不匹配"));
    }
    let size = imagesize::blob_size(&bytes).map_err(|_| invalid("画板图片尺寸无效"))?;
    let count = size
        .width
        .checked_mul(size.height)
        .ok_or_else(|| invalid("图片尺寸超过限制"))?;
    *pixels = pixels
        .checked_add(count)
        .ok_or_else(|| invalid("图片尺寸超过限制"))?;
    if size.width == 0
        || size.height == 0
        || size.width > 8192
        || size.height > 8192
        || *pixels > 16_777_216
    {
        return Err(invalid("画板图片总像素不能超过 1,600 万"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn board(elements: Value) -> String {
        serde_json::json!({"type":"drawnix","version":1,"source":"web","elements":elements,"viewport":{"zoom":1}}).to_string()
    }
    #[test]
    fn board_rejects_invalid_geometry_duplicates_remote_images_and_oversized_structures() {
        let node = serde_json::json!({"id":"node","type":"geometry","shape":"rectangle","points":[[0,0],[100,100]]});
        assert!(
            validate_content(CloudDocumentKind::Board, &board(serde_json::json!([node]))).is_ok()
        );
        assert!(validate_content(CloudDocumentKind::Board, "").is_err());
        assert!(
            validate_content(
                CloudDocumentKind::Board,
                &board(serde_json::json!([node, node]))
            )
            .is_err()
        );
        for url in [
            "https://example.com/a.png",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/png;base64,invalid",
        ] {
            assert!(
                validate_content(
                    CloudDocumentKind::Board,
                    &board(serde_json::json!([{"id":"image","type":"image","url":url}]))
                )
                .is_err()
            );
        }
        assert!(
            validate_content(
                CloudDocumentKind::Board,
                &board(serde_json::json!([{"id":"bad","type":"geometry","points":[[1e20,0]]}]))
            )
            .is_err()
        );
        let elements = (0..2001)
            .map(|n| serde_json::json!({"id":format!("id{n}"),"type":"geometry"}))
            .collect::<Vec<_>>();
        assert!(validate_content(CloudDocumentKind::Board, &board(elements.into())).is_err());
    }
    #[test]
    fn board_accepts_embedded_raster_and_nested_mind_data_without_rewriting() {
        let image = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aV1cAAAAASUVORK5CYII=";
        let snapshot = board(
            serde_json::json!([{"id":"root","type":"mind","points":[[0,0]],"data":{"text":{"children":[{"text":"Root"}]},"image":{"url":image,"width":1,"height":1}},"children":[{"id":"child","type":"mind","data":{"text":"Child"}}]}]),
        );
        assert!(validate_content(CloudDocumentKind::Board, &snapshot).is_ok());
    }
}
