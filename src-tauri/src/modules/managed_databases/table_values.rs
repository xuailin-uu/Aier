use super::domain::*;
use crate::error::AppResult;
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use sqlx::{Arguments, mysql::MySqlArguments};

fn value_error() -> crate::error::AppErrorDto {
    invalid(
        "value",
        "值格式、范围或长度无效；整数与 Decimal 使用原始十进制文本，日期时间不支持写入零日期",
    )
}

pub(super) fn bind(
    arguments: &mut MySqlArguments,
    column: &DatabaseTableColumn,
    value: &DatabaseEditValue,
    key: bool,
) -> AppResult<()> {
    let result = match value {
        DatabaseEditValue::Null if column.nullable && !key => arguments.add(Option::<String>::None),
        DatabaseEditValue::Binary { base64 }
            if matches!(column.data_type.as_str(), "binary" | "varbinary") && key =>
        {
            if base64.len() > MAX_EDIT_VALUE_BYTES * 4 / 3 + 4 {
                return Err(value_error());
            }
            let bytes = STANDARD.decode(base64).map_err(|_| value_error())?;
            if bytes.len() > MAX_EDIT_VALUE_BYTES {
                return Err(value_error());
            }
            arguments.add(bytes)
        }
        DatabaseEditValue::Scalar { value } => {
            if value.len() > MAX_EDIT_VALUE_BYTES {
                return Err(value_error());
            }
            match column.data_type.as_str() {
                "tinyint" | "smallint" | "mediumint" | "int" | "bigint" => {
                    let bits = match column.data_type.as_str() {
                        "tinyint" => 8,
                        "smallint" => 16,
                        "mediumint" => 24,
                        "int" => 32,
                        _ => 64,
                    };
                    if column.native_type.to_ascii_lowercase().contains("unsigned") {
                        let number = value.parse::<u64>().map_err(|_| value_error())?;
                        if bits < 64 && number >= (1u64 << bits) {
                            return Err(value_error());
                        }
                        arguments.add(number)
                    } else {
                        let number = value.parse::<i64>().map_err(|_| value_error())?;
                        if bits < 64 {
                            let bound = 1i64 << (bits - 1);
                            if number < -bound || number >= bound {
                                return Err(value_error());
                            }
                        }
                        arguments.add(number)
                    }
                }
                "year" => {
                    let year = value.parse::<u16>().map_err(|_| value_error())?;
                    if year != 0 && !(1901..=2155).contains(&year) {
                        return Err(value_error());
                    }
                    arguments.add(year)
                }
                "decimal" => {
                    if value.starts_with('-')
                        && column.native_type.to_ascii_lowercase().contains("unsigned")
                    {
                        return Err(value_error());
                    }
                    decimal(
                        value,
                        column.numeric_precision.unwrap_or(65),
                        column.numeric_scale.unwrap_or(30),
                    )?;
                    arguments.add(value.as_str())
                }
                "float" => {
                    let number = value.parse::<f32>().map_err(|_| value_error())?;
                    if !number.is_finite() {
                        return Err(value_error());
                    }
                    arguments.add(number)
                }
                "double" => {
                    let number = value.parse::<f64>().map_err(|_| value_error())?;
                    if !number.is_finite() {
                        return Err(value_error());
                    }
                    arguments.add(number)
                }
                "date" => {
                    if value.len() > 10 {
                        return Err(value_error());
                    }
                    let date =
                        NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| value_error())?;
                    if !(1000..=9999).contains(&date.year()) {
                        return Err(value_error());
                    }
                    arguments.add(value.as_str())
                }
                "datetime" | "timestamp" => {
                    if value.len() > 32
                        || value.rsplit_once('.').is_some_and(|(_, fraction)| {
                            fraction.is_empty()
                                || fraction.len() > 6
                                || !fraction.bytes().all(|byte| byte.is_ascii_digit())
                        })
                    {
                        return Err(value_error());
                    }
                    let normalized = value.replace('T', " ");
                    let date = NaiveDateTime::parse_from_str(&normalized, "%Y-%m-%d %H:%M:%S%.f")
                        .map_err(|_| value_error())?;
                    if !(1000..=9999).contains(&date.year())
                        || date.second() > 59
                        || date.nanosecond() >= 1_000_000_000
                    {
                        return Err(value_error());
                    }
                    arguments.add(value.as_str())
                }
                "time" => {
                    time(value)?;
                    arguments.add(value.as_str())
                }
                "json" => {
                    serde_json::from_str::<serde_json::Value>(value).map_err(|_| value_error())?;
                    arguments.add(value.as_str())
                }
                "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum"
                | "set" => {
                    if let Some(maximum) = column
                        .max_characters
                        .as_ref()
                        .and_then(|n| n.parse::<u64>().ok())
                        && value.chars().count() as u64 > maximum
                    {
                        return Err(value_error());
                    }
                    arguments.add(value.as_str())
                }
                _ => return Err(invalid("column", "该原生类型暂不支持安全写入")),
            }
        }
        _ => return Err(value_error()),
    };
    result.map_err(|_| invalid("value", "值无法安全编码"))
}
fn decimal(value: &str, precision: u32, scale: u32) -> AppResult<()> {
    let value = value
        .strip_prefix('-')
        .or_else(|| value.strip_prefix('+'))
        .unwrap_or(value);
    let mut parts = value.split('.');
    let integer = parts.next().unwrap_or("");
    let fraction = parts.next();
    if integer.is_empty()
        || !integer.bytes().all(|b| b.is_ascii_digit())
        || parts.next().is_some()
        || fraction.is_some_and(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(value_error());
    }
    let digits = integer.trim_start_matches('0').len();
    let decimals = fraction.map_or(0, str::len);
    if decimals > scale as usize
        || digits > precision.saturating_sub(scale) as usize
        || value.len() > 128
    {
        return Err(value_error());
    }
    Ok(())
}
fn time(value: &str) -> AppResult<()> {
    if value.len() > 20 {
        return Err(value_error());
    }
    let body = value
        .strip_prefix('-')
        .or_else(|| value.strip_prefix('+'))
        .unwrap_or(value);
    let (clock, fraction) = body
        .split_once('.')
        .map_or((body, None), |(a, b)| (a, Some(b)));
    if fraction.is_some_and(|part| {
        part.is_empty() || part.len() > 6 || !part.bytes().all(|byte| byte.is_ascii_digit())
    }) {
        return Err(value_error());
    }
    let parts: Vec<_> = clock.split(':').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Err(value_error());
    }
    let hours = parts[0].parse::<u16>().map_err(|_| value_error())?;
    let minutes = parts[1].parse::<u8>().map_err(|_| value_error())?;
    let seconds = parts[2].parse::<u8>().map_err(|_| value_error())?;
    if hours > 838 || minutes > 59 || seconds > 59 {
        return Err(value_error());
    }
    Ok(())
}
