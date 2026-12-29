"""Render one source. No renderer receives a question, answer, or scoring key."""

import html
import re
from io import BytesIO
from itertools import groupby
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from docx import Document
from docx.oxml.ns import qn
from docx.shared import Pt
from pptx import Presentation
from pptx.dml.color import RGBColor
from pptx.util import Inches

from papers import render_pdf


def sections(body):
    for section in re.split(r"(?m)^## ", body)[1:]:
        title, content = section.strip().split("\n", 1)
        yield title, content.splitlines()


def blocks(lines):
    for table, rows in groupby(lines, key=lambda line: line.startswith("|")):
        yield table, [r.strip("|").split("|") if table else r for r in rows]


def office_bytes(item):
    # ZIP's default wall-clock timestamp would give every build a new hash.
    archive, canonical = BytesIO(), BytesIO()
    item.save(archive)
    with ZipFile(archive) as source, ZipFile(canonical, "w") as output:
        for name in sorted(source.namelist()):
            data = source.read(name)
            if name == "docProps/core.xml":
                data = re.sub(rb"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", b"2026-01-01T00:00:00Z", data)
            output.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
    return canonical.getvalue()


def word(title, body):
    doc = Document()
    doc.core_properties.title = title
    for name in ("Title", "Normal", "Heading 1", "Heading 2"):
        style = doc.styles[name]
        style.font.name = "Aptos"
        style.element.rPr.rFonts.set(qn("w:eastAsia"), "Microsoft YaHei")
    doc.styles["Normal"].font.size = Pt(12)
    doc.add_heading(title, 0)
    for index, (section, lines) in enumerate(sections(body)):
        if index == 1:
            doc.add_page_break()
        doc.add_heading(section, 1)
        for table, rows in blocks(lines):
            if table:
                grid = doc.add_table(rows=0, cols=len(rows[0]))
                grid.style = "Light Shading Accent 1"
                for row in rows:
                    for cell, text in zip(grid.add_row().cells, row, strict=True):
                        cell.text = text.strip()
            else:
                for row in rows:
                    if row.startswith("### "):
                        doc.add_heading(row[4:], 2)
                    elif row:
                        doc.add_paragraph(row)
    return office_bytes(doc)


def slides(title, body):
    deck = Presentation()
    deck.core_properties.title = title
    deck.slide_width, deck.slide_height = Inches(12), Inches(6.75)

    def label(x, y, width, height, text, size, color):
        box = page.shapes.add_textbox(*(Inches(n) for n in (x, y, width, height)))
        frame = box.text_frame
        frame.word_wrap = True
        frame.auto_size = None
        p = frame.paragraphs[0]
        p.text = text
        p.font.name = "Microsoft YaHei"
        p.font.size = Pt(size)
        p.font.color.rgb = RGBColor.from_string(color)

    for index, (section, lines) in enumerate(sections(body), 1):
        page = deck.slides.add_slide(deck.slide_layouts[6])
        label(.7, .38, 10.6, .45, f"{title}     /     {index:02d}", 14, "285678")
        label(.7, 1.08, 10.6, .9, section, 36, "15283D")
        y = 2.35
        for table, rows in blocks(lines):
            if table:
                grid = page.shapes.add_table(
                    len(rows), len(rows[0]), Inches(.8), Inches(y), Inches(10.4), Inches(.6 * len(rows))
                ).table
                for i, cells in enumerate(rows):
                    for j, value in enumerate(cells):
                        cell = grid.cell(i, j)
                        cell.text = value.strip()
                        cell.text_frame.paragraphs[0].font.size = Pt(16)
                y += .6 * len(rows)
            else:
                for line in filter(None, rows):
                    label(.7, y, 10.6, 1.4, line, 21, "213B53")
                    y += 1.48
    return office_bytes(deck)


def render(item, body):
    kind, title = item["format"], item["title"]
    if kind == "pdf":
        return render_pdf(item, body)
    if kind == "docx":
        return word(title, body)
    if kind == "pptx":
        return slides(title, body)
    if kind == "md":
        body = f"# {title}\n\n{body}"
    if kind == "txt":
        body = title + "\n\n" + body
    if kind == "html":
        paragraphs = "".join(
            f"<h2>{html.escape(head)}</h2>" + "".join(f"<p>{html.escape(line)}</p>" for line in lines)
            for head, lines in sections(body)
        )
        body = (
            f'<!doctype html><html lang="zh-CN"><meta charset="utf-8"><title>{html.escape(title)}</title>'
            '<nav>首页　主题索引　历史公告　帮助中心</nav>'
            f'<main><h1>{html.escape(title)}</h1>{paragraphs}</main>'
            '<footer>同类条目　编辑记录　返回目录</footer></html>'
        )
    return (body + "\n").encode()
