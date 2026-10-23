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

/// Preserve native SDK fields; validate the logical sheet/cell budget before mounting.
pub(crate) fn validate_workbook(content: &str) -> AppResult<()> {
    let value: Value = serde_json::from_str(content).map_err(|_| invalid("表格快照格式无效"))?;
    let root = value
        .as_object()
        .ok_or_else(|| invalid("工作簿必须是对象"))?;
    if !root
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty() && id.len() <= 160)
    {
        return Err(invalid("工作簿标识无效"));
    }
    let order = root
        .get("sheetOrder")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("工作表顺序无效"))?;
    let sheets = root
        .get("sheets")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("工作表集合无效"))?;
    if order.is_empty() || order.len() > 10 || sheets.len() != order.len() {
        return Err(invalid("每个工作簿必须包含 1 至 10 张工作表"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut cells = 0usize;
    for sheet_id in order {
        let id = sheet_id.as_str().ok_or_else(|| invalid("工作表标识无效"))?;
        if id.is_empty() || id.len() > 160 || !seen.insert(id) {
            return Err(invalid("工作表标识重复或无效"));
        }
        let sheet = sheets
            .get(id)
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("工作表数据缺失"))?;
        if sheet.get("id").and_then(Value::as_str) != Some(id) {
            return Err(invalid("工作表身份不匹配"));
        }
        let rows = sheet
            .get("rowCount")
            .and_then(Value::as_u64)
            .filter(|n| (1..=10_000).contains(n))
            .ok_or_else(|| invalid("每张表最多 10,000 行"))?;
        let columns = sheet
            .get("columnCount")
            .and_then(Value::as_u64)
            .filter(|n| (1..=100).contains(n))
            .ok_or_else(|| invalid("每张表最多 100 列"))?;
        if let Some(data) = sheet.get("cellData") {
            let data = data.as_object().ok_or_else(|| invalid("单元格数据无效"))?;
            for (row, row_data) in data {
                validate_index(row, rows)?;
                if row_data.is_null() {
                    continue;
                }
                for (column, cell) in row_data
                    .as_object()
                    .ok_or_else(|| invalid("单元格行数据无效"))?
                {
                    validate_index(column, columns)?;
                    if cell.is_null() {
                        continue;
                    }
                    if !cell.is_object() {
                        return Err(invalid("单元格数据必须是对象"));
                    }
                    cells += 1;
                    if cells > 100_000 {
                        return Err(invalid("工作簿最多 100,000 个已用单元格"));
                    }
                }
            }
        }
        for (key, limit) in [("rowData", rows), ("columnData", columns)] {
            if let Some(data) = sheet.get(key).filter(|value| !value.is_null()) {
                for index in data
                    .as_object()
                    .ok_or_else(|| invalid("行列属性无效"))?
                    .keys()
                {
                    validate_index(index, limit)?;
                }
            }
        }
        if let Some(merges) = sheet.get("mergeData") {
            let merges = merges
                .as_array()
                .filter(|values| values.len() <= 100_000)
                .ok_or_else(|| invalid("合并范围超过限制"))?;
            for range in merges {
                let number = |key| {
                    range
                        .get(key)
                        .and_then(Value::as_u64)
                        .ok_or_else(|| invalid("合并范围无效"))
                };
                let (sr, er, sc, ec) = (
                    number("startRow")?,
                    number("endRow")?,
                    number("startColumn")?,
                    number("endColumn")?,
                );
                if sr > er || sc > ec || er >= rows || ec >= columns {
                    return Err(invalid("合并范围超出工作表"));
                }
            }
        }
    }
    Ok(())
}
fn validate_index(index: &str, limit: u64) -> AppResult<()> {
    if !index
        .parse::<u64>()
        .is_ok_and(|n| n < limit && n.to_string() == index)
    {
        return Err(invalid("行列索引超出工作表范围"));
    }
    Ok(())
}
pub(crate) fn rekey_workbook(content: &str, id: &str) -> AppResult<String> {
    validate_workbook(content)?;
    let mut value: Value = serde_json::from_str(content).map_err(|_| invalid("工作簿快照无效"))?;
    let old = value
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("工作簿标识缺失"))?
        .to_owned();
    value["id"] = id.into();
    let mut pending = vec![&mut value];
    while let Some(node) = pending.pop() {
        match node {
            Value::Object(object) => {
                for (key, child) in object.iter_mut() {
                    if ["unitId", "workbookId"].contains(&key.as_str())
                        && child.as_str() == Some(&old)
                    {
                        *child = id.into();
                    }
                    if key == "f"
                        && let Some(formula) = child.as_str()
                    {
                        *child = formula
                            .replace(&format!("[{old}]"), &format!("[{id}]"))
                            .into();
                    }
                    pending.push(child);
                }
            }
            Value::Array(values) => pending.extend(values),
            _ => {}
        }
    }
    serde_json::to_string(&value).map_err(|_| invalid("工作簿副本序列化失败"))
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

#[cfg(test)]
mod workbook_tests {
    use super::*;
    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../test/fixtures/cloud-documents/workbook.json"
        ))
        .expect("native workbook")
    }
    #[test]
    fn native_workbook_preserves_formulas_styles_merges_and_sheet_order() {
        let value = fixture();
        assert!(validate_content(CloudDocumentKind::Sheet, &value.to_string()).is_ok());
        assert_eq!(
            value["sheets"]["sheet1"]["cellData"]["0"]["2"]["f"],
            "=SUM(A1:B1)"
        );
        assert_eq!(value["styles"]["bold"]["bl"], 1);
        assert_eq!(value["sheetOrder"].as_array().expect("order").len(), 2);
        assert_eq!(
            value["sheets"]["sheet1"]["mergeData"]
                .as_array()
                .expect("merges")
                .len(),
            1
        );
    }
    #[test]
    fn workbook_rejects_out_of_bounds_rows_columns_ranges_and_duplicate_sheets() {
        for (key, invalid_value) in [("rowCount", 10_001), ("columnCount", 101)] {
            let mut value = fixture();
            value["sheets"]["sheet1"][key] = invalid_value.into();
            assert!(validate_content(CloudDocumentKind::Sheet, &value.to_string()).is_err());
        }
        let mut value = fixture();
        value["sheetOrder"] = serde_json::json!(["sheet1", "sheet1"]);
        assert!(validate_workbook(&value.to_string()).is_err());
        let mut value = fixture();
        value["sheets"]["sheet1"]["cellData"]["100"] = serde_json::json!({"0":{"v":"outside"}});
        assert!(validate_workbook(&value.to_string()).is_err());
        let mut value = fixture();
        value["sheets"]["sheet1"]["mergeData"][0]["endColumn"] = 100.into();
        assert!(validate_workbook(&value.to_string()).is_err());
    }
    #[test]
    fn workbook_used_cell_budget_and_copy_identity_are_enforced() {
        let mut value = fixture();
        value["sheets"]["sheet1"]["rowCount"] = 10000.into();
        value["sheets"]["sheet1"]["columnCount"] = 100.into();
        let mut rows = serde_json::Map::new();
        for row in 0..1000 {
            rows.insert(
                row.to_string(),
                Value::Object(
                    (0..100)
                        .map(|column| (column.to_string(), serde_json::json!({"v":1})))
                        .collect(),
                ),
            );
        }
        value["sheets"]["sheet1"]["cellData"] = rows.into();
        // The second sheet already has one used cell.
        assert!(validate_workbook(&value.to_string()).is_err());
        value["sheets"]["sheet2"]["cellData"] = serde_json::json!({});
        assert!(validate_workbook(&value.to_string()).is_ok());
        let mut value = fixture();
        let old = value["id"].as_str().expect("id").to_owned();
        value["sheets"]["sheet1"]["cellData"]["0"]["0"]["v"] = old.clone().into();
        value["sheets"]["sheet1"]["cellData"]["0"]["2"]["f"] = format!("=[{old}]sheet2!A1").into();
        let copied: Value = serde_json::from_str(
            &rekey_workbook(&value.to_string(), "independent-copy").expect("rekey"),
        )
        .expect("JSON");
        assert_eq!(copied["id"], "independent-copy");
        assert_eq!(copied["sheets"]["sheet1"]["cellData"]["0"]["0"]["v"], old);
        assert_eq!(
            copied["sheets"]["sheet1"]["cellData"]["0"]["2"]["f"],
            "=[independent-copy]sheet2!A1"
        );
    }
}
