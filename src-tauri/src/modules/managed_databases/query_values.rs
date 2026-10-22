use super::domain::*;
use crate::error::{AppErrorDto, AppResult};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::{Engine, engine::general_purpose::STANDARD};
use sqlx::{
    Column, Decode, MySql, Row, TypeInfo,
    mysql::{MySqlRow, MySqlValueFormat},
};
use sqlx::{Postgres, ValueRef, postgres::PgRow};

fn decode_error() -> AppErrorDto {
    AppErrorDto::new(
        "database.unsupported_operation",
        "服务器返回的值无法保真解码，已停止查询",
    )
}

pub(super) fn columns(row: &[sqlx::mysql::MySqlColumn]) -> Vec<DatabaseResultColumn> {
    row.iter()
        .map(|column| DatabaseResultColumn {
            name: column.name().into(),
            native_type: column.type_info().name().into(),
        })
        .collect()
}

pub(super) fn row(row: &MySqlRow) -> AppResult<Vec<DatabaseValue>> {
    let mut inline_bytes = 0usize;
    row.columns()
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let raw = row.try_get_raw(index).map_err(|_| decode_error())?;
            let Some(bytes) = raw.wire_bytes() else {
                return Ok(DatabaseValue::Null);
            };
            let native_type = column.type_info().name();
            let binary = matches!(raw.format(), MySqlValueFormat::Binary);
            let head = &bytes[..bytes.len().min(MAX_CELL_BYTES)];
            let truncated = bytes.len() > head.len();
            inline_bytes += head.len();
            if inline_bytes > 128 * 1024 {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "单行内联预览超过 128 KiB 预算，会话已关闭",
                ));
            }
            let text = || {
                // Cut on a UTF-8 boundary without replacing invalid server bytes.
                let mut length = head.len();
                for _ in 0..4 {
                    if let Ok(value) = std::str::from_utf8(&head[..length]) {
                        return Ok(value.to_owned());
                    }
                    if !truncated || length == 0 {
                        break;
                    }
                    length -= 1;
                }
                Err(decode_error())
            };
            let value = match native_type {
                "BOOLEAN" | "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "BIGINT"
                | "TINYINT UNSIGNED" | "SMALLINT UNSIGNED" | "MEDIUMINT UNSIGNED"
                | "INT UNSIGNED" | "BIGINT UNSIGNED" | "YEAR" => {
                    let value = if column.type_info().is_unsigned() || native_type == "YEAR" {
                        <u64 as Decode<MySql>>::decode(raw).map(|v| v.to_string())
                    } else {
                        <i64 as Decode<MySql>>::decode(raw).map(|v| v.to_string())
                    }
                    .map_err(|_| decode_error())?;
                    DatabaseValue::Integer { value }
                }
                "DECIMAL" => DatabaseValue::Decimal { value: text()? },
                "FLOAT" => DatabaseValue::Float {
                    value: <f32 as Decode<MySql>>::decode(raw)
                        .map_err(|_| decode_error())?
                        .to_string(),
                },
                "DOUBLE" => DatabaseValue::Float {
                    value: <f64 as Decode<MySql>>::decode(raw)
                        .map_err(|_| decode_error())?
                        .to_string(),
                },
                "DATE" | "DATETIME" | "TIMESTAMP" | "TIME" => DatabaseValue::Temporal {
                    value: if binary {
                        temporal(native_type, bytes)?
                    } else {
                        text()?
                    },
                    native_type: native_type.into(),
                    zone: (native_type == "TIMESTAMP").then(|| "UTC".into()),
                },
                "CHAR" | "VARCHAR" | "TEXT" | "TINYTEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM"
                | "SET" => match text() {
                    Ok(value) => DatabaseValue::Text { value, truncated },
                    Err(_) => DatabaseValue::Unsupported {
                        native_type: native_type.into(),
                        base64: STANDARD.encode(head),
                        truncated,
                    },
                },
                "JSON" => DatabaseValue::Json {
                    value: text()?,
                    truncated,
                },
                "BINARY" | "VARBINARY" | "TINYBLOB" | "BLOB" | "MEDIUMBLOB" | "LONGBLOB"
                | "BIT" => DatabaseValue::Binary {
                    base64: STANDARD.encode(head),
                    bytes: bytes.len() as u32,
                    truncated,
                },
                _ => DatabaseValue::Unsupported {
                    native_type: native_type.into(),
                    base64: STANDARD.encode(head),
                    truncated,
                },
            };
            Ok(value)
        })
        .collect()
}

pub(super) fn postgres_row(row: &PgRow) -> AppResult<Vec<DatabaseValue>> {
    let mut inline_bytes = 0usize;
    row.columns().iter().enumerate().map(|(index, column)| {
        let raw = row.try_get_raw(index).map_err(|_| decode_error())?;
        if raw.is_null() { return Ok(DatabaseValue::Null); }
        let native_type = column.type_info().name();
        let bytes = raw.as_bytes().map_err(|_| decode_error())?;
        let head = &bytes[..bytes.len().min(MAX_CELL_BYTES)];
        let truncated = bytes.len() > head.len();
        inline_bytes = inline_bytes.saturating_add(head.len());
        if inline_bytes > 128 * 1024 {
            return Err(AppErrorDto::new("database.result_too_large", "单行内联预览超过 128 KiB 预算，会话已关闭"));
        }
        let text = || -> AppResult<String> {
            let mut length = head.len();
            for _ in 0..4 {
                if let Ok(value) = std::str::from_utf8(&head[..length]) { return Ok(value.to_owned()); }
                if !truncated || length == 0 { break; }
                length -= 1;
            }
            Err(decode_error())
        };
        let value = match native_type {
            "BOOL" => DatabaseValue::Integer { value: if <bool as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())? { "1" } else { "0" }.into() },
            "INT2" => DatabaseValue::Integer { value: <i16 as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string() },
            "INT4" => DatabaseValue::Integer { value: <i32 as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string() },
            "INT8" => DatabaseValue::Integer { value: <i64 as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string() },
            "FLOAT4" => DatabaseValue::Float { value: <f32 as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string() },
            "FLOAT8" => DatabaseValue::Float { value: <f64 as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string() },
            "NUMERIC" => match pg_numeric(bytes) {
                Some(value) if value.len() <= MAX_CELL_BYTES => DatabaseValue::Decimal { value },
                _ => DatabaseValue::Unsupported { native_type: native_type.into(), base64: BASE64.encode(head), truncated: truncated || bytes.len() > MAX_CELL_BYTES },
            },
            "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "CHAR" | "XML" => match text() {
                Ok(value) => DatabaseValue::Text { value, truncated },
                Err(_) => DatabaseValue::Unsupported { native_type: native_type.into(), base64: BASE64.encode(head), truncated },
            },
            "JSON" | "JSONB" => {
                let json_bytes = if native_type == "JSONB" && bytes.first() == Some(&1) { &bytes[1..] } else { bytes };
                match serde_json::from_slice::<serde_json::Value>(json_bytes) {
                    Ok(value) => DatabaseValue::Json { value: value.to_string(), truncated: false },
                    Err(_) if truncated => DatabaseValue::Json { value: text()?, truncated: true },
                    Err(_) => return Err(decode_error()),
                }
            }
            "BYTEA" => DatabaseValue::Binary { base64: BASE64.encode(head), bytes: bytes.len().min(u32::MAX as usize) as u32, truncated },
            "UUID" => {
                let value = match bytes.len() {
                    16 => format!("{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}", bytes[0],bytes[1],bytes[2],bytes[3],bytes[4],bytes[5],bytes[6],bytes[7],bytes[8],bytes[9],bytes[10],bytes[11],bytes[12],bytes[13],bytes[14],bytes[15]),
                    _ => text()?,
                };
                DatabaseValue::Text { value, truncated: false }
            }
            "DATE" => DatabaseValue::Temporal { value: <chrono::NaiveDate as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string(), native_type: native_type.into(), zone: None },
            "TIME" => DatabaseValue::Temporal { value: <chrono::NaiveTime as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string(), native_type: native_type.into(), zone: None },
            "TIMESTAMP" => DatabaseValue::Temporal { value: <chrono::NaiveDateTime as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_string(), native_type: native_type.into(), zone: None },
            "TIMESTAMPTZ" => DatabaseValue::Temporal { value: <chrono::DateTime<chrono::Utc> as Decode<Postgres>>::decode(raw.clone()).map_err(|_| decode_error())?.to_rfc3339(), native_type: native_type.into(), zone: Some("UTC".into()) },
            _ => DatabaseValue::Unsupported { native_type: native_type.into(), base64: BASE64.encode(head), truncated },
        };
        Ok(value)
    }).collect()
}

fn pg_numeric(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 8 {
        return None;
    }
    let digits = i16::from_be_bytes(bytes[0..2].try_into().ok()?);
    let weight = i16::from_be_bytes(bytes[2..4].try_into().ok()?);
    let sign = u16::from_be_bytes(bytes[4..6].try_into().ok()?);
    let scale = u16::from_be_bytes(bytes[6..8].try_into().ok()?) as usize;
    if digits < 0 || scale > MAX_CELL_BYTES || bytes.len() != 8 + digits as usize * 2 {
        return None;
    }
    if sign == 0xC000 {
        return Some("NaN".into());
    }
    if sign != 0 && sign != 0x4000 {
        return None;
    }
    let groups: Vec<u16> = bytes[8..]
        .chunks_exact(2)
        .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
        .collect();
    if groups.iter().any(|group| *group >= 10_000) {
        return None;
    }
    let group_at = |power: i16| -> u16 {
        let index = i32::from(weight) - i32::from(power);
        if index < 0 {
            0
        } else {
            groups.get(index as usize).copied().unwrap_or(0)
        }
    };
    let mut integer = String::new();
    if weight < 0 {
        integer.push('0');
    } else {
        for power in (0..=weight).rev() {
            let group = group_at(power);
            if integer.is_empty() {
                integer.push_str(&group.to_string());
            } else {
                integer.push_str(&format!("{group:04}"));
            }
            if integer.len() > MAX_CELL_BYTES {
                return None;
            }
        }
    }
    let mut result = integer;
    if scale > 0 {
        result.push('.');
        let fractional_groups = scale.div_ceil(4);
        for offset in 1..=fractional_groups {
            let power = -(offset as i16);
            result.push_str(&format!("{:04}", group_at(power)));
        }
        result.truncate(result.len() - (fractional_groups * 4 - scale));
    }
    if sign == 0x4000 && groups.iter().any(|group| *group != 0) {
        result.insert(0, '-');
    }
    Some(result)
}

fn temporal(kind: &str, bytes: &[u8]) -> AppResult<String> {
    let length = usize::from(*bytes.first().ok_or_else(decode_error)?);
    if bytes.len() != length + 1 {
        return Err(decode_error());
    }
    if kind == "TIME" {
        if length == 0 {
            return Ok("00:00:00".into());
        }
        if ![8, 12].contains(&length) {
            return Err(decode_error());
        }
        let days = u32::from_le_bytes(bytes[2..6].try_into().map_err(|_| decode_error())?);
        let hours = u64::from(days) * 24 + u64::from(bytes[6]);
        let micros = if length == 12 {
            u32::from_le_bytes(bytes[9..13].try_into().map_err(|_| decode_error())?)
        } else {
            0
        };
        let time = format!(
            "{}{:02}:{:02}:{:02}",
            if bytes[1] == 1 { "-" } else { "" },
            hours,
            bytes[7],
            bytes[8]
        );
        return Ok(if micros == 0 {
            time
        } else {
            format!("{time}.{micros:06}")
        });
    }
    if length == 0 {
        return Ok(if kind == "DATE" {
            "0000-00-00".into()
        } else {
            "0000-00-00 00:00:00".into()
        });
    }
    if ![4, 7, 11].contains(&length) {
        return Err(decode_error());
    }
    let year = u16::from_le_bytes([bytes[1], bytes[2]]);
    let date = format!("{year:04}-{:02}-{:02}", bytes[3], bytes[4]);
    if kind == "DATE" {
        return Ok(date);
    }
    let (hour, minute, second) = if length >= 7 {
        (bytes[5], bytes[6], bytes[7])
    } else {
        (0, 0, 0)
    };
    let micros = if length == 11 {
        u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| decode_error())?)
    } else {
        0
    };
    let time = format!("{date} {hour:02}:{minute:02}:{second:02}");
    Ok(if micros == 0 {
        time
    } else {
        format!("{time}.{micros:06}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn managed_database_temporal_preserves_zero_and_negative_extended_time() {
        assert_eq!(temporal("DATE", &[0]).expect("zero"), "0000-00-00");
        assert_eq!(
            temporal("TIME", &[8, 1, 2, 0, 0, 0, 3, 4, 5]).expect("time"),
            "-51:04:05"
        );
        assert_eq!(
            temporal("DATETIME", &[7, 0xe8, 7, 2, 29, 12, 30, 45]).expect("datetime"),
            "2024-02-29 12:30:45"
        );
        assert_eq!(
            temporal(
                "DATETIME",
                &[11, 0xe8, 7, 2, 29, 12, 30, 45, 0x40, 0xe2, 1, 0]
            )
            .expect("fraction"),
            "2024-02-29 12:30:45.123456"
        );
        assert!(temporal("DATE", &[4, 1]).is_err());
    }
}
