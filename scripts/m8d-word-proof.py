"""Make a bilingual PDF proof, then inspect real DOCX content independently."""
import argparse
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile
from xml.etree import ElementTree as ET

from PIL import Image, ImageDraw
from pypdf import PdfReader, PdfWriter
from pypdf.constants import UserAccessPermissions
from pypdf.generic import ArrayObject, DictionaryObject, NameObject, NumberObject
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen.canvas import Canvas

W, H = 540, 680
ZH = ("春季巡查从南门开始，沿着河岸记录水位变化，"
      "并在返回前核对所有测量点。")
EN = ("Walk east along the water to the last observation post. "
      "Keep the blue survey marker in view.")
NS = {"w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
      "wp": "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"}


def plate():
    im = Image.new("RGB", (900, 260), "#e6e9dd")
    d = ImageDraw.Draw(im)
    for offset in range(-340, 1080, 40):
        d.line([(offset, 0), (offset + 155, 85), (offset + 170, 165),
                (offset + 300, 260)], fill="#c8ccba", width=2)
    path = [(-25, 220), (100, 173), (220, 192), (340, 160),
            (435, 105), (560, 95), (650, 122), (740, 80), (925, 52)]
    d.line(path, fill="#648583", width=67, joint="curve")
    d.line(path, fill="#91aaa1", width=41, joint="curve")
    for x, y in [(160, 111), (350, 93), (605, 55), (805, 110)]:
        d.ellipse((x-8,y-8,x+8,y+8),fill="#ab562f",outline="white",width=2)
    return im


def make(folder):
    folder.mkdir(parents=True, exist_ok=False)
    pdfmetrics.registerFont(TTFont("ProofHan", "C:/Windows/Fonts/msyh.ttc", subfontIndex=0))
    path = folder/"field-notes.pdf"
    c = Canvas(str(path), pagesize=(W,H), pageCompression=1)
    c.setTitle("Field notes: river transect")
    def line(s, x, y, font, size):
        c.setFont(font, size)
        c.drawString(x, H-y, s)
    line("Field note 12", 48, 55, "Helvetica", 11)
    line("沿河踏查记录", 48, 103, "ProofHan", 30)
    line("River transect", 48, 135, "Helvetica-Bold", 21)
    line("春季巡查从南门开始，沿着河岸记录水位变化，", 48, 183, "ProofHan", 14)
    line("并在返回前核对所有测量点。", 48, 204, "ProofHan", 14)
    line("Walk east along the water to the last observation post.", 48, 250, "Helvetica", 15)
    line("Keep the blue survey marker in view.", 48, 271, "Helvetica", 15)
    c.drawImage(ImageReader(plate()), 48, H-441, width=444, height=128.27)
    line("Figure 1. Observation points along the river.", 48, 464, "Helvetica-Oblique", 11)
    c.showPage()
    line("Survey stations", 48, 78, "Helvetica-Bold", 25)
    # Paint right before left and alternate rows. PDF content-stream order
    # must not interleave the two columns in the editable document.
    for y, left, right, font, size in [
        (136,"North bank","South bank","Helvetica-Bold",16),
        (169,"Begin at the old crossing.","Find the stone steps.","Helvetica",13),
        (188,"Measure the water depth.","Record the reed line.","Helvetica",13),
        (235,"North marker A12","South marker B24","Helvetica-Oblique",12),
    ]:
        line(right, 300, y, font, size)
        line(left, 48, y, font, size)
    c.showPage()
    c.save()
    b = Canvas(str(folder/"blank.pdf"), pagesize=(W,H)); b.showPage(); b.save()
    s = Canvas(str(folder/"no-text.pdf"), pagesize=(W,H))
    s.drawImage(ImageReader(plate()), 0, 0, W, H); s.showPage(); s.save()
    for name, parts in [("with-scan.pdf", [path, folder/"no-text.pdf"]),
                        ("with-blank.pdf", [path, folder/"blank.pdf", path])]:
        out = PdfWriter()
        for part in parts:
            out.append(part)
        out.write(folder/name)
    locked = PdfWriter(clone_from=path)
    locked.encrypt(user_password="view", owner_password="synthetic-owner",
                   permissions_flag=UserAccessPermissions.PRINT)
    locked.write(folder/"restricted.pdf")
    form=Canvas(str(folder/"form.pdf"), pagesize=(W,H))
    form.drawString(48,H-60,"Recipient")
    form.acroForm.textfield(name="Recipient",value="Example person",x=48,y=H-120,width=180,height=30)
    form.showPage(); form.save()
    redact=PdfWriter(clone_from=path)
    redact.add_annotation(page_number=0,annotation=DictionaryObject({
        NameObject("/Type"):NameObject("/Annot"),NameObject("/Subtype"):NameObject("/Redact"),
        NameObject("/Rect"):ArrayObject([NumberObject(v) for v in [40,H-58,145,H-40]])}))
    redact.write(folder/"redaction.pdf")


def verify(path, mode):
    with ZipFile(path) as z:
        assert z.testzip() is None
        assert all(".." not in p.split("/") for p in z.namelist())
        root = ET.fromstring(z.read("word/document.xml"))
        p_text = lambda p: "".join(e.text or "" for e in p.findall(".//w:t",NS))
        paragraphs = [p_text(p) for p in root.findall(".//w:p",NS)]
        values = [s.strip() for s in paragraphs if s.strip()]
        media = [s for s in z.namelist() if s.startswith("word/media/")]
        if mode in ("whole","dirty"):
            assert ZH in values, ("Chinese lines did not become one paragraph", values)
            assert EN in values, ("English lines did not become one paragraph", values)
            assert values[0] == ("Field note 12" if mode == "whole" else "Field note 13"), values
            assert len(media)==1, (media,values)
            with Image.open(BytesIO(z.read(media[0]))) as im:
                assert abs(im.width/im.height - 900/260)<0.07
            assert len(root.findall(".//wp:inline",NS))==1
            for text, style in [("River transect", "b"), ("Figure 1.", "i")]:
                assert any(text in p_text(r) and r.find("w:rPr/w:"+style,NS) is not None
                           for r in root.findall(".//w:r",NS)), text
        if mode in ("whole","dirty","second"):
            if mode=="second":
                assert values[0]=="Survey stations" and not media
            chain = ["Survey stations","North bank","Begin at the old crossing.",
                     "Measure the water depth.","North marker A12","South bank",
                     "Find the stone steps.","Record the reed line.","South marker B24"]
            txt = " ".join(values)
            offsets = [txt.index(s) for s in chain]
            assert offsets==sorted(offsets), values
            assert root.find(".//w:tbl", NS) is not None or any(
                n.get("{"+NS["w"]+"}num")=="2" for n in root.findall(".//w:cols",NS))
        if mode=="ocr":
            assert "档案交接记录" in "".join("".join(values).split()) and not media, (values,media)
        if mode=="ocr-rotated":
            assert "Archive Room" in " ".join(values) and not media, (values,media)
        print(f"{path.name}: {len(values)} nonempty paragraphs, {len(media)} pictures")


if __name__ == "__main__":
    p=argparse.ArgumentParser()
    sp=p.add_subparsers(dest="op",required=True)
    sp.add_parser("make").add_argument("directory",type=Path)
    v=sp.add_parser("verify"); v.add_argument("docx",type=Path)
    v.add_argument("mode",choices=["whole","dirty","second","ocr","ocr-rotated"])
    opt=p.parse_args()
    make(opt.directory) if opt.op=="make" else verify(opt.docx,opt.mode)
