use super::*;
use crate::contracts::FileSearchType;
use std::collections::HashSet;
pub(crate) const MAX_QUERY_UTF16_UNITS: usize = 1_024;
pub(crate) fn validate_search_request(
    request: &FileSearchRequest,
    available_drive_ids: &[String],
) -> AppResult<()> {
    if request.query.trim().is_empty() && request.file_type.is_none() {
        return Err(
            AppErrorDto::new("everything.query_invalid", "请输入文件名或选择文件类型")
                .with_field("query"),
        );
    }
    if request.query.encode_utf16().count() > MAX_QUERY_UTF16_UNITS || request.query.contains('\0')
    {
        return Err(
            AppErrorDto::new("everything.query_invalid", "搜索关键词无效或过长")
                .with_field("query"),
        );
    }
    if request.regex && request.file_type.is_some() {
        return Err(AppErrorDto::new(
            "everything.filter_conflict",
            "正则表达式不能与文件类型过滤同时启用",
        )
        .with_field("fileType"));
    }
    if request.limit == 0 || request.limit > MAX_SEARCH_PAGE_SIZE {
        return Err(AppErrorDto::new(
            "everything.limit_invalid",
            "单页搜索结果必须在 1 到 256 条之间",
        )
        .with_field("limit"));
    }
    let available = available_drive_ids
        .iter()
        .map(|id| id.to_ascii_uppercase())
        .collect::<HashSet<_>>();
    if request.drive_ids.iter().any(|id| {
        id.len() != 1
            || !id.as_bytes()[0].is_ascii_alphabetic()
            || !available.contains(&id.to_ascii_uppercase())
    }) {
        return Err(
            AppErrorDto::new("everything.drive_invalid", "搜索盘符不存在或当前不可用")
                .with_field("driveIds"),
        );
    }
    Ok(())
}

pub(crate) fn file_extensions(file_type: &FileSearchType) -> &'static str {
    match file_type {
        FileSearchType::Document => "doc;docx;odt;pdf;rtf;txt;md;xls;xlsx;ods;csv;ppt;pptx;odp",
        FileSearchType::Image => "jpg;jpeg;png;gif;bmp;webp;svg;ico;tif;tiff;heic;avif",
        FileSearchType::Audio => "mp3;wav;flac;aac;m4a;ogg;wma;opus",
        FileSearchType::Video => "mp4;mkv;avi;mov;wmv;webm;m4v;mpeg;mpg",
        FileSearchType::Code => {
            "c;h;cpp;hpp;cs;java;kt;kts;go;rs;py;js;jsx;ts;tsx;vue;svelte;html;htm;css;scss;less;json;yaml;yml;toml;xml;sql;sh;ps1;bat;cmd"
        }
        FileSearchType::Archive => "zip;7z;rar;tar;gz;bz2;xz;tgz",
        FileSearchType::Executable => "exe;msi;com;scr;appx;msix",
    }
}
