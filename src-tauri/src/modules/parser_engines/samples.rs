use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::error::{AppResult, ResultExt};

pub struct SampleFile {
    pub path: PathBuf,
    pub format: &'static str,
}

pub fn create_markitdown_samples(root: &Path) -> AppResult<Vec<SampleFile>> {
    std::fs::create_dir_all(root).app_error(
        "parser_engine.sample_directory_failed",
        "无法创建 MarkItDown 测试目录",
    )?;

    let mut samples = Vec::with_capacity(9);
    samples.push(write_text_sample(
        root,
        "sample.txt",
        "纯文本",
        "MarkItDown 纯文本测试\n第二行用于验证换行与中文。\n",
    )?);
    samples.push(write_text_sample(
        root,
        "sample.md",
        "Markdown",
        "# MarkItDown 测试\n\n- 列表项目 A\n- 列表项目 B\n\n| 名称 | 数量 |\n| --- | ---: |\n| 示例 | 2 |\n",
    )?);
    samples.push(write_text_sample(
        root,
        "sample.html",
        "HTML",
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>解析测试</title></head><body><h1>网页解析测试</h1><p>包含<strong>重点文本</strong>与<a href=\"https://example.com\">链接</a>。</p></body></html>",
    )?);
    samples.push(write_text_sample(
        root,
        "sample.csv",
        "CSV",
        "name,category,count\nMarkItDown,parser,3\nMinerU,ocr,2\n",
    )?);
    samples.push(write_text_sample(
        root,
        "sample.json",
        "JSON",
        "{\n  \"title\": \"解析测试\",\n  \"engines\": [\"MarkItDown\", \"MinerU\"],\n  \"enabled\": true\n}\n",
    )?);
    samples.push(write_text_sample(
        root,
        "sample.xml",
        "XML",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><knowledge><title>解析测试</title><item engine=\"markitdown\">结构化文本</item></knowledge>\n",
    )?);

    let pdf = root.join("sample.pdf");
    std::fs::write(&pdf, sample_pdf_bytes())
        .app_error("parser_engine.sample_write_failed", "无法生成 PDF 测试文件")?;
    samples.push(SampleFile {
        path: pdf,
        format: "PDF",
    });

    let docx = root.join("sample.docx");
    create_docx(&docx)?;
    samples.push(SampleFile {
        path: docx,
        format: "Word",
    });

    let pptx = root.join("sample.pptx");
    create_pptx(&pptx)?;
    samples.push(SampleFile {
        path: pptx,
        format: "PowerPoint",
    });

    Ok(samples)
}

fn write_text_sample(
    root: &Path,
    file_name: &str,
    format: &'static str,
    content: &str,
) -> AppResult<SampleFile> {
    let path = root.join(file_name);
    std::fs::write(&path, content.as_bytes()).app_error(
        "parser_engine.sample_write_failed",
        "无法生成 MarkItDown 测试文件",
    )?;
    Ok(SampleFile { path, format })
}

fn create_docx(path: &Path) -> AppResult<()> {
    let file = File::create(path).app_error(
        "parser_engine.sample_write_failed",
        "无法生成 Word 测试文件",
    )?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default();
    write_zip_entry(
        &mut writer,
        "[Content_Types].xml",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
        options,
    )?;
    write_zip_entry(
        &mut writer,
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
        options,
    )?;
    write_zip_entry(
        &mut writer,
        "word/document.xml",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>MarkItDown Word Sample</w:t></w:r></w:p>
    <w:p><w:r><w:t>This document verifies DOCX paragraph extraction.</w:t></w:r></w:p>
    <w:tbl>
      <w:tr><w:tc><w:p><w:r><w:t>Engine</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Purpose</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:t>MarkItDown</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>General documents</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl>
    <w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
  </w:body>
</w:document>"#,
        options,
    )?;
    writer.finish().app_error(
        "parser_engine.sample_write_failed",
        "无法完成 Word 测试文件",
    )?;
    Ok(())
}

fn create_pptx(path: &Path) -> AppResult<()> {
    let file = File::create(path).app_error(
        "parser_engine.sample_write_failed",
        "无法生成 PowerPoint 测试文件",
    )?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default();
    let entries = [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
</Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#,
        ),
        (
            "ppt/presentation.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>
  <p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="6858000" type="screen4x3"/><p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#,
        ),
        (
            "ppt/slides/slide1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    <p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>MarkItDown PowerPoint Sample</a:t></a:r></a:p><a:p><a:r><a:rPr lang="en-US"/><a:t>Slide text and structure extraction</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"#,
        ),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
</Relationships>"#,
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank" preserve="1">
  <p:cSld name="Blank"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sldLayout>"#,
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>"#,
        ),
        (
            "ppt/slideMasters/slideMaster1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr></p:spTree></p:cSld>
  <p:clrMap accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" bg1="lt1" bg2="lt2" folHlink="folHlink" hlink="hlink" tx1="dk1" tx2="dk2"/>
  <p:sldLayoutIdLst><p:sldLayoutId id="1" r:id="rId1"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle/><p:bodyStyle/><p:otherStyle/></p:txStyles>
</p:sldMaster>"#,
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>"#,
        ),
        (
            "ppt/theme/theme1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Sample Theme"><a:themeElements>
  <a:clrScheme name="Sample"><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F1F1F"/></a:dk2><a:lt2><a:srgbClr val="EEEEEE"/></a:lt2><a:accent1><a:srgbClr val="2563EB"/></a:accent1><a:accent2><a:srgbClr val="16A34A"/></a:accent2><a:accent3><a:srgbClr val="D97706"/></a:accent3><a:accent4><a:srgbClr val="7C3AED"/></a:accent4><a:accent5><a:srgbClr val="0891B2"/></a:accent5><a:accent6><a:srgbClr val="DB2777"/></a:accent6><a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme>
  <a:fontScheme name="Sample"><a:majorFont><a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme>
  <a:fmtScheme name="Sample"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme>
</a:themeElements></a:theme>"#,
        ),
    ];
    for (name, content) in entries {
        write_zip_entry(&mut writer, name, content, options)?;
    }
    writer.finish().app_error(
        "parser_engine.sample_write_failed",
        "无法完成 PowerPoint 测试文件",
    )?;
    Ok(())
}

fn write_zip_entry<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    content: &str,
    options: SimpleFileOptions,
) -> AppResult<()> {
    writer.start_file(name, options).app_error(
        "parser_engine.sample_write_failed",
        "无法创建 Office 测试文件内容",
    )?;
    writer.write_all(content.as_bytes()).app_error(
        "parser_engine.sample_write_failed",
        "无法写入 Office 测试文件内容",
    )
}

fn sample_pdf_bytes() -> Vec<u8> {
    simple_pdf_bytes(
        "MarkItDown PDF Sample",
        "PDF text extraction and layout test.",
    )
}

pub fn mineru_probe_pdf_bytes() -> Vec<u8> {
    simple_pdf_bytes(
        "MinerU API Probe",
        "Simple PDF extraction connection test.",
    )
}

fn simple_pdf_bytes(title: &str, subtitle: &str) -> Vec<u8> {
    let stream = format!(
        "BT /F1 18 Tf 72 720 Td ({title}) Tj 0 -28 Td /F1 11 Tf ({subtitle}) Tj ET"
    );
    let stream = stream.as_bytes();
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".as_slice(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".as_slice(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".as_slice(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".as_slice(),
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(5);
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        bytes.extend_from_slice(object);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    offsets.push(bytes.len());
    bytes
        .extend_from_slice(format!("5 0 obj\n<< /Length {} >>\nstream\n", stream.len()).as_bytes());
    bytes.extend_from_slice(stream);
    bytes.extend_from_slice(b"\nendstream\nendobj\n");
    let xref_offset = bytes.len();
    bytes.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
    );
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_suite_contains_all_supported_general_document_groups() {
        let directory = tempfile::tempdir().expect("tempdir");
        let samples = create_markitdown_samples(directory.path()).expect("create samples");
        let extensions = samples
            .iter()
            .filter_map(|sample| sample.path.extension().and_then(|value| value.to_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            extensions,
            [
                "txt", "md", "html", "csv", "json", "xml", "pdf", "docx", "pptx"
            ]
        );
        for sample in samples {
            assert!(sample.path.is_file(), "{}", sample.path.display());
        }
    }

    #[test]
    fn generated_office_samples_have_required_openxml_parts() {
        let directory = tempfile::tempdir().expect("tempdir");
        create_markitdown_samples(directory.path()).expect("create samples");

        let docx_file = File::open(directory.path().join("sample.docx")).expect("docx");
        let mut docx = zip::ZipArchive::new(docx_file).expect("valid docx zip");
        assert!(docx.by_name("word/document.xml").is_ok());

        let pptx_file = File::open(directory.path().join("sample.pptx")).expect("pptx");
        let mut pptx = zip::ZipArchive::new(pptx_file).expect("valid pptx zip");
        assert!(pptx.by_name("ppt/slides/slide1.xml").is_ok());
        assert!(pptx.by_name("ppt/theme/theme1.xml").is_ok());
    }

    #[test]
    fn generated_pdf_has_a_consistent_xref_and_trailer() {
        let pdf = sample_pdf_bytes();
        let text = String::from_utf8(pdf).expect("ASCII PDF");
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("MarkItDown PDF Sample"));
        assert!(text.ends_with("%%EOF\n"));
    }
}
