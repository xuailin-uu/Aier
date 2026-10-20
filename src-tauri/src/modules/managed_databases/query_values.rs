use super::domain::*;
use crate::error::{AppErrorDto, AppResult};
use base64::{Engine, engine::general_purpose::STANDARD};
use sqlx::{
    Column, Decode, MySql, Row, TypeInfo,
    mysql::{MySqlRow, MySqlValueFormat},
};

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
        return Ok(format!(
            "{}{:02}:{:02}:{:02}.{:06}",
            if bytes[1] == 1 { "-" } else { "" },
            hours,
            bytes[7],
            bytes[8],
            micros
        ));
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
    Ok(format!(
        "{date} {hour:02}:{minute:02}:{second:02}.{micros:06}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn managed_database_temporal_preserves_zero_and_negative_extended_time() {
        assert_eq!(temporal("DATE", &[0]).expect("zero"), "0000-00-00");
        assert_eq!(
            temporal("TIME", &[8, 1, 2, 0, 0, 0, 3, 4, 5]).expect("time"),
            "-51:04:05.000000"
        );
        assert_eq!(
            temporal("DATETIME", &[7, 0xe8, 7, 2, 29, 12, 30, 45]).expect("datetime"),
            "2024-02-29 12:30:45.000000"
        );
        assert!(temporal("DATE", &[4, 1]).is_err());
    }
}
