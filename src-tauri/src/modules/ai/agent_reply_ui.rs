use super::domain::JsonValue;
use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use specta::Type;

pub(crate) const MAX_REPLY_SURFACE_BYTES: usize = 32 * 1024;
pub(crate) const MAX_REPLY_SURFACES: usize = 2;
const BASIC_CATALOG: &str = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentReplySurface {
    pub surface: BasicSurface,
    pub text_offset_utf16: u32,
    pub tool_count: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BasicSurface {
    version: String,
    create_surface: BasicCreation,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BasicCreation {
    surface_id: String,
    catalog_id: String,
    #[specta(type = Vec<JsonValue>)]
    components: Vec<Value>,
    #[specta(type = JsonValue)]
    data_model: Value,
}

pub(crate) fn basic_surfaces(
    saved: Vec<Value>,
) -> impl Iterator<Item = (usize, AgentReplySurface)> {
    saved.into_iter().enumerate().filter_map(|(index, value)| {
        let item: AgentReplySurface = serde_json::from_value(value).ok()?;
        (item.surface.version == "1.0" && item.surface.create_surface.catalog_id == BASIC_CATALOG)
            .then_some((index, item))
    })
}

impl BasicSurface {
    pub(crate) fn id(&self) -> &str {
        &self.create_surface.surface_id
    }

    pub(crate) fn admit(value: Value, id: String) -> AppResult<Self> {
        if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > 16 * 1024) {
            return Err(invalid());
        }
        let mut surface: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        let creation = &mut surface.create_surface;
        if surface.version != "1.0"
            || creation.surface_id != "view"
            || creation.catalog_id != BASIC_CATALOG
            || !(1..=48).contains(&creation.components.len())
            || !creation.data_model.is_object()
            || !valid_json(&creation.data_model, 0)
        {
            return Err(invalid());
        }
        let mut ids = std::collections::HashSet::new();
        for component in &creation.components {
            let props = component.as_object().ok_or_else(invalid)?;
            let id = props
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let kind = props
                .get("component")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            if id.is_empty() || id.len() > 64 || !ids.insert(id) || !valid_component(kind, props) {
                return Err(invalid());
            }
        }
        if !ids.contains("root") {
            return Err(invalid());
        }
        creation.surface_id = id;
        Ok(surface)
    }
}

fn valid_component(kind: &str, props: &Map<String, Value>) -> bool {
    let required: &[&str] = match kind {
        "Row" | "Column" | "List" => &["children"],
        "Card" => &["child"],
        "Tabs" => &["tabs"],
        "Modal" => &["trigger", "content"],
        "Divider" => &[],
        "Text" => &["text"],
        "Icon" => &["name"],
        "Image" | "Video" | "AudioPlayer" => &["url"],
        "Button" => &["child", "action"],
        "TextField" | "CheckBox" => &["label", "value"],
        "ChoicePicker" => &["options", "value"],
        "Slider" => &["max", "value"],
        "DateTimeInput" => &["value"],
        _ => return false,
    };
    required.iter().all(|key| props.contains_key(*key))
        && props.iter().all(|(key, value)| {
            if !safe_key(key) || key == "@catalogId" {
                return false;
            }
            match (kind, key.as_str()) {
                ("Image" | "Video" | "AudioPlayer", "url") | ("Video", "posterUrl") => {
                    value.as_str().is_some_and(|url| media_url(kind, key, url))
                }
                ("Button", "action") => valid_action(value),
                _ => valid_json(value, 0),
            }
        })
}

fn valid_action(action: &Value) -> bool {
    let Some(function) = action.get("functionCall").and_then(Value::as_object) else {
        return valid_json(action, 0);
    };
    if function.get("@call").and_then(Value::as_str) != Some("openUrl") {
        return valid_json(action, 0);
    }
    action.as_object().is_some_and(|obj| obj.len() == 1)
        && function.len() == 2
        && function
            .get("args")
            .and_then(Value::as_object)
            .is_some_and(|args| {
                args.len() == 1
                    && args
                        .get("url")
                        .and_then(Value::as_str)
                        .is_some_and(https_url)
            })
}

fn safe_key(key: &str) -> bool {
    key.len() <= 96
        && !matches!(
            key,
            "__proto__" | "prototype" | "constructor" | "@catalogId"
        )
}

fn valid_json(value: &Value, depth: usize) -> bool {
    if depth > 14 {
        return false;
    }
    match value {
        Value::Object(fields) => {
            if let Some(call) = fields.get("@call").and_then(Value::as_str) {
                if !matches!(
                    call,
                    "formatString"
                        | "formatNumber"
                        | "formatCurrency"
                        | "formatDate"
                        | "pluralize"
                        | "required"
                        | "regex"
                        | "length"
                        | "numeric"
                        | "email"
                        | "and"
                        | "or"
                        | "not"
                        | "index"
                ) {
                    return false;
                }
                if call == "regex"
                    && !fields
                        .get("args")
                        .and_then(|args| args.get("pattern"))
                        .and_then(Value::as_str)
                        .is_some_and(simple_pattern)
                {
                    return false;
                }
            }
            if let Some(path) = fields.get("@path").and_then(Value::as_str)
                && !path.split('/').all(safe_key)
            {
                return false;
            }
            fields.len() <= 64
                && fields
                    .iter()
                    .all(|(k, v)| safe_key(k) && valid_json(v, depth + 1))
        }
        Value::Array(values) => {
            values.len() <= 64 && values.iter().all(|v| valid_json(v, depth + 1))
        }
        Value::String(value) => value.len() <= 8192,
        _ => true,
    }
}

fn simple_pattern(pattern: &str) -> bool {
    pattern.len() <= 128
        && !pattern.contains(['(', ')', '|'])
        && pattern
            .chars()
            .filter(|c| matches!(c, '*' | '+' | '?' | '{'))
            .count()
            <= 1
}

fn https_url(value: &str) -> bool {
    value.len() <= 2048
        && reqwest::Url::parse(value).is_ok_and(|url| {
            url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.host_str().is_some_and(|host| {
                    host.contains('.')
                        && !host.ends_with(".local")
                        && !host.ends_with(".localhost")
                        && host.parse::<std::net::IpAddr>().is_err()
                })
        })
}

fn media_url(kind: &str, key: &str, value: &str) -> bool {
    if https_url(value) {
        return true;
    }
    let Some((media, bytes)) = value.split_once(',') else {
        return false;
    };
    let allowed = match (kind, key) {
        ("AudioPlayer", _) => matches!(
            media,
            "data:audio/wav;base64" | "data:audio/mpeg;base64" | "data:audio/ogg;base64"
        ),
        ("Video", "url") => matches!(media, "data:video/webm;base64" | "data:video/mp4;base64"),
        _ => matches!(
            media,
            "data:image/png;base64" | "data:image/jpeg;base64" | "data:image/webp;base64"
        ),
    };
    allowed
        && !bytes.is_empty()
        && bytes.len() <= 8192
        && bytes
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_ui_invalid",
        "回复组件、交互参数或媒体地址不符合基础组件目录",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn basic_surface_admits_the_catalog_and_checks_model_controlled_actions() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../test/fixtures/agent-ui/catalog.json"
        ))
        .unwrap();
        let envelope = |components, data_model| {
            json!({
                "version": "1.0", "createSurface": {
                    "surfaceId": "view", "catalogId": BASIC_CATALOG,
                    "components": components, "dataModel": data_model
                }
            })
        };
        let accepted = BasicSurface::admit(
            envelope(fixture["components"].clone(), fixture["dataModel"].clone()),
            "trusted-id".into(),
        )
        .unwrap();
        assert_eq!(accepted.id(), "trusted-id");
        let saved = AgentReplySurface {
            surface: accepted,
            text_offset_utf16: 3,
            tool_count: 2,
        };
        let basic = serde_json::to_value(&saved).unwrap();
        let mut old_chart = basic.clone();
        old_chart["surface"]["createSurface"]["catalogId"] =
            json!("urn:tools-desktop:a2ui:charts:v1");
        assert_eq!(
            basic_surfaces(vec![old_chart, basic]).collect::<Vec<_>>(),
            [(1, saved)]
        );
        for component in [
            json!({"id":"root","component":"Image","url":"https://127.0.0.1/image.png"}),
            json!({"id":"root","component":"Video","url":{"@path":"/url"}}),
            json!({"id":"root","component":"Text","text":{"@call":"openUrl","args":{"url":"https://example.com/"}}}),
            json!({"id":"root","component":"Text","text":{"@path":"/constructor/value"}}),
            json!({"id":"root","component":"Other","text":"unknown"}),
        ] {
            assert!(
                BasicSurface::admit(envelope(json!([component]), json!({})), "trusted-id".into())
                    .is_err()
            );
        }
    }
}
