use super::{AppErrorDto, AppResult, DocumentVersion, document_error};
use chrono::NaiveDate;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Author,
    Date,
    Source,
    Version,
    Tag,
    Title,
}

impl Field {
    fn parse(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "author" | "作者" => Some(Self::Author),
            "date" | "日期" => Some(Self::Date),
            "source" | "来源" => Some(Self::Source),
            "version" | "版本" => Some(Self::Version),
            "tags" | "tag" | "标签" => Some(Self::Tag),
            "title" | "标题" => Some(Self::Title),
            _ => None,
        }
    }
}

fn day(value: &str) -> Option<NaiveDate> {
    if value.len() != 10
        || !value.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 4 | 7) {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return None;
    }
    NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
}

enum Predicate {
    Published(NaiveDate),
    Equals(Field, String),
}

#[derive(Default)]
pub(super) struct Filters(Vec<Predicate>);

fn invalid() -> AppErrorDto {
    document_error(
        "search_filter",
        "请在检索词前使用 作者、日期、版本、来源、标题或标签，值需加引号，日期按 YYYY-MM-DD 填写。例如 作者:“张三” 部署方法",
    )
}

impl Filters {
    pub(super) fn parse(input: &str, enabled: bool) -> AppResult<(&str, Self)> {
        let mut filters = Self::default();
        if !enabled {
            return Ok((input, filters));
        }
        let mut tail = input.trim_start();
        loop {
            let explicit = tail.strip_prefix("只看");
            let rest = explicit.unwrap_or(tail).trim_start();
            let Some(separator) = rest.find([':', '：', '为', '是']) else {
                break;
            };
            let (key, raw) = rest.split_at(separator);
            if key.trim().is_empty() || !key.trim().chars().all(char::is_alphabetic) {
                break;
            }
            let separator = raw.chars().next().ok_or_else(invalid)?;
            let natural = matches!(separator, '是' | '为');
            let value = raw[separator.len_utf8()..].trim_start();
            let field = Field::parse(key);
            if natural && field.is_none() {
                break;
            }
            let close = match value.chars().next() {
                Some('"') => '"',
                Some('“') => '”',
                Some('「') => '」',
                Some('‘') => '’',
                _ if natural || field.is_none() => break,
                _ => return Err(invalid()),
            };
            let field = field.ok_or_else(invalid)?;
            let (value, next) = value[close.len_utf8()..]
                .split_once(close)
                .ok_or_else(invalid)?;
            let next = if natural {
                let context = [
                    "的文档中",
                    "的资料中",
                    "的文件中",
                    "的文档",
                    "的资料",
                    "的文件",
                ]
                .into_iter()
                .find_map(|suffix| next.trim_start().strip_prefix(suffix));
                if context.is_none() && explicit.is_none() {
                    break;
                }
                context.unwrap_or(next)
            } else {
                next
            };
            let value = value.trim();
            if value.is_empty() || value.chars().any(char::is_control) {
                return Err(invalid());
            }
            filters.0.push(match field {
                Field::Date => Predicate::Published(day(value).ok_or_else(invalid)?),
                _ => Predicate::Equals(field, value.to_owned()),
            });
            tail = next.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '，' | ','));
            if tail.is_empty() {
                return Err(invalid());
            }
        }
        Ok((if filters.0.is_empty() { input } else { tail }, filters))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn accepts(&self, fields: &Metadata<'_>) -> bool {
        self.0.iter().all(|predicate| {
            fields.0.iter().any(|(key, value)| match predicate {
                Predicate::Published(date) => *key == Field::Date && day(value) == Some(*date),
                Predicate::Equals(field, text) => field == key && value.eq_ignore_ascii_case(text),
            })
        })
    }
}

fn scalar(input: &str) -> &str {
    let value = input.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
        {
            return inner.trim();
        }
    }
    value
}

pub(super) struct Metadata<'a>(Vec<(Field, &'a str)>);

impl<'a> Metadata<'a> {
    pub(super) fn read(doc: &'a DocumentVersion, source: &'a str) -> Self {
        let mut fields = doc
            .tags
            .iter()
            .map(|s| (Field::Tag, s.as_str()))
            .collect::<Vec<_>>();
        let mut lines = source.trim_start_matches('\u{feff}').lines();
        if lines.next().is_some_and(|line| line.trim_end() == "---")
            && lines.clone().any(|l| l.trim_end() == "---")
        {
            let mut tag_list = false;
            for line in lines.take_while(|l| l.trim_end() != "---") {
                if tag_list && let Some(item) = line.trim_start().strip_prefix("- ") {
                    fields.push((Field::Tag, scalar(item)));
                    continue;
                }
                tag_list = false;
                if line.starts_with(char::is_whitespace) {
                    continue;
                }
                let Some((key, value)) = line.split_once([':', '：']) else {
                    continue;
                };
                let Some(field) = Field::parse(key) else {
                    continue;
                };
                let value = value.trim();
                if field == Field::Tag {
                    tag_list = value.is_empty();
                    let tags = value
                        .strip_prefix('[')
                        .and_then(|s| s.strip_suffix(']'))
                        .unwrap_or(value);
                    fields.extend(tags.split([',', '，']).map(|s| (Field::Tag, scalar(s))));
                } else if !value.is_empty() {
                    fields.push((field, scalar(value)));
                }
            }
        }
        if !fields.iter().any(|(key, _)| *key == Field::Source) {
            fields.push((Field::Source, &doc.relative_path));
        }
        Self(fields)
    }

    pub(super) fn terms(&self, doc: &DocumentVersion, mut visit: impl FnMut(&str)) {
        visit(&doc.name);
        if let Some((folder, _)) = doc.relative_path.rsplit_once(['/', '\\']) {
            visit(folder);
        }
        for (_, value) in &self.0 {
            if *value != doc.relative_path {
                visit(value);
            }
        }
    }
}
