"""Create text, image-only and multi-column A5 field reports for parser tests."""

import re
import subprocess
from io import BytesIO

from PIL import Image, ImageOps
from reportlab.lib.colors import HexColor
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen.canvas import Canvas

FONT = "WenQuanYi"
PAGE = 420, 595
INK, BLUE, GRAY = "#132C3B", "#185A7D", "#52697B"


def render_pdf(item, body):
    if FONT not in pdfmetrics.getRegisteredFontNames():
        pdfmetrics.registerFont(TTFont(FONT, "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", subfontIndex=0))

    def label(text, x, y, size=10.5, color=INK, width=None):
        if pdfmetrics.stringWidth(text, FONT, size) > (width or PAGE[0] - 30 - x):
            raise ValueError(f"{item['title']} text too wide: {text}")
        page.setFillColor(HexColor(color))
        page.setFont(FONT, size)
        page.drawString(x, PAGE[1] - y, text)

    def paragraph(text, x, y, width):
        current = ""
        for unit in re.findall(r"[A-Za-z]+(?: [A-Za-z]+)*|.", text):
            if pdfmetrics.stringWidth(current + unit, FONT, 10.5) > width:
                label(current, x, y, width=width)
                y += 18
                current = ""
            current += unit
        label(current, x, y, width=width)
        return y + 23

    def rule(y):
        page.setStrokeColor(HexColor("#B9CBD6"))
        page.setLineWidth(.55)
        page.line(30, PAGE[1] - y, 390, PAGE[1] - y)

    pages = body.split("\n---PAGE---\n")
    pdf = BytesIO()
    page = Canvas(pdf, pagesize=PAGE, invariant=True)
    page.setTitle(item["title"])
    for number, content in enumerate(pages, 1):
        label(f"{item['domain']}     /     现场文档", 30, 36, 9, BLUE)
        label(item["documentId"], 361, 36, 9, GRAY)
        rule(49)
        label(item["title"], 30, 85, 20)
        fields = re.split(r"(?m)^## ", content)[1:]
        multi = item["pdfType"] == "complex"
        y = 121
        for index, section in enumerate(fields):
            heading, *lines = section.strip().splitlines()
            column = multi and index < 2
            width = 167 if column else 360
            x = 223 if column and index == 1 else 30
            cursor = 121 if column else y
            label(heading, x, cursor, 13, BLUE, width)
            cursor += 25
            for line in lines:
                if not line:
                    continue
                if line.startswith("|"):
                    row = line.strip("|").split("|")
                    rule(cursor - 12)
                    for col, text in enumerate(row):
                        label(text.strip(), x + 5 + col * width / len(row), cursor + 4, 10, INK, width / len(row) - 7)
                    cursor += 27
                else:
                    cursor = paragraph(line, x, cursor, width)
            y = max(y, cursor + 17)
        if y > 568:
            raise ValueError(f"PDF overflow: {item['title']}")
        rule(548)
        label("资料归档     /     隔离测试样本", 30, 567, 8.5, GRAY)
        label(f"{number}   /   {len(pages)}", 359, 567, 8.5, GRAY)
        page.showPage()
    page.save()
    if item["pdfType"] != "scan":
        return pdf.getvalue()

    raster = BytesIO()
    image_pdf = Canvas(raster, pagesize=PAGE, invariant=True)
    image_pdf.setTitle(item["title"])
    for number in range(1, len(pages) + 1):
        png = subprocess.run(
            ["pdftoppm", "-f", str(number), "-singlefile", "-r", "175", "-png", "-"],
            input=pdf.getvalue(), capture_output=True, check=True,
        ).stdout
        image = ImageOps.grayscale(Image.open(BytesIO(png)))
        image_pdf.drawImage(ImageReader(image), 0, 0, *PAGE)
        image_pdf.showPage()
    image_pdf.save()
    return raster.getvalue()
