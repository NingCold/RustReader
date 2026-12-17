"""Generate local, reproducible PDF fixtures; no private input files are used.

Requires reportlab, pypdf and Pillow. Generated PDFs embed a local Windows font
subset and stay under .cache; do not redistribute system font data.
"""
from pathlib import Path
from io import BytesIO
import argparse
import json

from PIL import Image, ImageDraw, ImageFont
from reportlab.pdfgen import canvas
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.lib.utils import ImageReader
from pypdf import PdfReader, PdfWriter
from pypdf.annotations import Text, Highlight, Link
from pypdf.generic import ArrayObject, FloatObject, NameObject, DecodedStreamObject, DictionaryObject, TextStringObject, NumberObject


def generate(output: Path):
    output.mkdir(parents=True, exist_ok=True)
    font_path = Path("C:/Windows/Fonts/msyh.ttc")
    pdfmetrics.registerFont(TTFont("FixtureCJK", str(font_path), subfontIndex=0))
    target = "中文选择复制：阅读体验应当清晰、流畅、可靠。"
    buffer = BytesIO()
    pdf = canvas.Canvas(buffer, pagesize=(595, 842), pageCompression=1)
    pdf.setTitle("RustReader M1 中英文兼容样本")
    for page in range(6):
        width, height = ((842, 595) if page == 3 else (595, 842))
        pdf.setPageSize((width, height))
        if page == 4:
            image = Image.new("RGB", (1190, 1684), "white")
            draw = ImageDraw.Draw(image)
            font = ImageFont.truetype(str(font_path), 42)
            draw.text((96, 140), "M1 扫描页：没有文字层", font=font, fill="black")
            draw.text((96, 280), "这里是图片中的中文，只能阅读，不能直接选字。", font=ImageFont.truetype(str(font_path), 28), fill="black")
            pdf.drawImage(ImageReader(image), 0, 0, width=width, height=height)
            pdf.showPage()
            continue
        pdf.setFont("FixtureCJK", 21)
        pdf.drawString(48, height - 70, f"M1 测试页 {page + 1}")
        pdf.setFont("FixtureCJK", 14)
        if page == 0:
            for row, line in enumerate([target, "English selection: RustReader PDF text 123.", "数字与标点：2026 年，第 1 版，测试正常。", "跨行选择第一行：从这里开始。", "跨行选择第二行：到这里结束。"]):
                pdf.drawString(48, height - 140 - row * 30, line)
        elif page == 1:
            for column, x in [("左栏", 48), ("右栏", 320)]:
                for row in range(10):
                    pdf.drawString(x, height - 140 - row * 30, f"{column}第 {row + 1} 行：中文多栏测试。")
        else:
            pdf.drawString(48, height - 140, f"第 {page + 1} 页：旋转、裁切、页面整理兼容验证。")
            pdf.drawString(48, height - 180, "中文与 English mixed text 12345。")
        pdf.setFont("FixtureCJK", 10)
        pdf.drawString(48, 36, f"RustReader generated fixture - physical page {page + 1}")
        pdf.showPage()
    pdf.save()
    reader = PdfReader(buffer)
    writer = PdfWriter()
    writer.clone_document_from_reader(reader)
    writer.pages[2].rotate(90)
    writer.pages[3].cropbox.lower_left = (24, 24)
    writer.pages[3].cropbox.upper_right = (800, 560)
    writer.add_metadata({"/Title": "RustReader M1 中英文兼容样本", "/Author": "RustReader fixtures"})
    writer.add_outline_item("第一页：中文", 0)
    writer.add_outline_item("第二页：多栏", 1)
    writer.add_outline_item("第三页：旋转", 2)
    writer.add_annotation(0, Text(rect=(500, 620, 524, 644), text="已有便签：保留这段中文。", open=False))
    highlight = Highlight(rect=(48, 690, 180, 715), quad_points=ArrayObject([FloatObject(v) for v in [48, 715, 180, 715, 48, 690, 180, 690]]))
    highlight[NameObject("/Contents")] = TextStringObject("已有高亮：带外观流")
    appearance = DecodedStreamObject()
    appearance.set_data(b"/GS gs 1 0.9 0 rg 0 0 132 25 re f")
    appearance.update({NameObject("/Type"): NameObject("/XObject"), NameObject("/Subtype"): NameObject("/Form"), NameObject("/BBox"): ArrayObject([FloatObject(v) for v in [0, 0, 132, 25]]), NameObject("/Resources"): DictionaryObject({NameObject("/ExtGState"): DictionaryObject({NameObject("/GS"): DictionaryObject({NameObject("/Type"): NameObject("/ExtGState"), NameObject("/ca"): FloatObject(0.25)})})})})
    highlight[NameObject("/AP")] = DictionaryObject({NameObject("/N"): writer._add_object(appearance)})
    writer.add_annotation(0, highlight)
    link = Link(rect=(48, 80, 300, 105), target_page_index=1)
    writer.add_annotation(0, link)
    writer.pages[0]["/Annots"][-1].get_object()[NameObject("/Dest")] = ArrayObject([writer.pages[1].indirect_reference, NameObject("/Fit")])
    writer.add_attachment("fixture-note.txt", "保留附件内容".encode("utf-8"))
    with (output / "中文兼容样本.pdf").open("wb") as stream:
        writer.write(stream)
    encrypted = PdfWriter()
    encrypted.clone_document_from_reader(PdfReader(output / "中文兼容样本.pdf"))
    # ReportLab identifiers may decode as TextStringObject. Generate fresh IDs
    # for this newly authored encrypted fixture rather than reusing that ID.
    encrypted._ID = None
    encrypted.encrypt("m1-test")
    with (output / "encrypted.pdf").open("wb") as stream:
        encrypted.write(stream)
    empty_password = PdfWriter(clone_from=output / "中文兼容样本.pdf")
    empty_password._ID = None
    empty_password.encrypt("", owner_password="owner-only")
    with (output / "empty-password.pdf").open("wb") as stream:
        empty_password.write(stream)
    # A richer graph for destination-name trees, promoted outline children,
    # unknown annotations, XMP/custom catalog entries and donor link remapping.
    structures = PdfWriter(clone_from=output / "中文兼容样本.pdf")
    structures.add_metadata({"/RustReaderCustom":"preserve-custom-metadata"})
    destinations = []
    for key, page_index in [("gone",1),("stay",2)]:
        destinations.extend([TextStringObject(key),DictionaryObject({NameObject("/D"):ArrayObject([structures.pages[page_index].indirect_reference,NameObject("/Fit")])})])
    leaf=structures._add_object(DictionaryObject({NameObject("/Names"):ArrayObject(destinations),NameObject("/Limits"):ArrayObject([TextStringObject("gone"),TextStringObject("stay")])}))
    structures.root_object["/Names"][NameObject("/Dests")]=structures._add_object(DictionaryObject({NameObject("/Kids"):ArrayObject([leaf])}))
    structures.root_object[NameObject("/OpenAction")]=DictionaryObject({NameObject("/S"):NameObject("/GoTo"),NameObject("/D"):TextStringObject("gone")})
    first=structures.root_object["/Outlines"]["/First"]
    parent=first["/Next"]
    child=structures._add_object(DictionaryObject({NameObject("/Title"):TextStringObject("子书签：第三页"),NameObject("/Dest"):ArrayObject([structures.pages[2].indirect_reference,NameObject("/Fit")]),NameObject("/Parent"):parent.indirect_reference}))
    parent[NameObject("/First")]=child
    parent[NameObject("/Last")]=child
    parent[NameObject("/Count")]=NumberObject(1)
    structures.root_object["/Outlines"][NameObject("/Count")]=NumberObject(4)
    named=Link(rect=(48,120,300,145),target_page_index=2)
    structures.add_annotation(0,named)
    named=structures.pages[0]["/Annots"][-1].get_object()
    named.pop("/Dest")
    named[NameObject("/A")]=DictionaryObject({NameObject("/S"):NameObject("/GoTo"),NameObject("/D"):TextStringObject("stay")})
    structures.pages[0]["/Annots"][2].get_object()[NameObject("/Dest")]=TextStringObject("gone")
    square=DictionaryObject({NameObject("/Type"):NameObject("/Annot"),NameObject("/Subtype"):NameObject("/Square"),NameObject("/Rect"):ArrayObject([NumberObject(v) for v in [400,400,430,430]]),NameObject("/Contents"):TextStringObject("不支持的批注也要保留"),NameObject("/CustomField"):TextStringObject("keep-unknown"),NameObject("/AP"):structures.pages[0]["/Annots"][1].get_object()["/AP"]})
    structures.add_annotation(0,square)
    xmp=DecodedStreamObject()
    xmp.set_data(b'<x:xmpmeta xmlns:x="adobe:ns:meta/"><test>preserve-xmp</test></x:xmpmeta>')
    xmp.update({NameObject("/Type"):NameObject("/Metadata"),NameObject("/Subtype"):NameObject("/XML")})
    structures.root_object[NameObject("/Metadata")]=structures._add_object(xmp)
    structures.root_object[NameObject("/RustReaderCustom")]=TextStringObject("keep-catalog-extension")
    with (output/"structures.pdf").open("wb") as stream:
        structures.write(stream)
    for filename, key, value in [("tagged.pdf","/StructTreeRoot",DictionaryObject({NameObject("/Type"):NameObject("/StructTreeRoot")})),("form.pdf","/AcroForm",DictionaryObject({NameObject("/Fields"):ArrayObject([])})),("signed.pdf","/Perms",DictionaryObject({NameObject("/DocMDP"):DictionaryObject({NameObject("/Type"):NameObject("/Sig"),NameObject("/ByteRange"):ArrayObject([NumberObject(v) for v in [0,10,20,10]])})}))]:
        protected=PdfWriter(clone_from=output / "中文兼容样本.pdf")
        protected.root_object[NameObject(key)]=protected._add_object(value)
        with (output/filename).open("wb") as stream:
            protected.write(stream)
    bulk = canvas.Canvas(str(output / "bulk-300.pdf"), pagesize=(595, 842), pageCompression=1)
    for page in range(300):
        bulk.setFont("FixtureCJK", 18)
        bulk.drawString(48, 770, f"大页数滚动样本 - 第 {page + 1} 页")
        bulk.setFont("FixtureCJK", 12)
        for row in range(24):
            bulk.drawString(48, 720 - row * 25, f"第 {row + 1} 行：{target}")
        bulk.showPage()
    bulk.save()
    (output / "broken.pdf").write_bytes(b"This is not a PDF.")
    (output / "expected.json").write_text(json.dumps({"page_count": 6, "selection": target, "multiline": "跨行选择第一行：从这里开始。\n跨行选择第二行：到这里结束。", "password": "m1-test"}, ensure_ascii=False, indent=2), encoding="utf-8")
    print(output.resolve())


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, default=Path(".cache/m1/input"))
    generate(parser.parse_args().output)
