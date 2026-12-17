"""Generate local synthetic scans, then independently check an OCR PDF (pypdf + Poppler)."""
import argparse
import io
import json
import subprocess
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
from pypdf import PdfReader, PdfWriter
from pypdf.generic import RectangleObject
from reportlab.lib.utils import ImageReader
from reportlab.pdfgen.canvas import Canvas

W, H, SCALE = 360, 440, 4
PAGES = {
    0: [("档案交接记录", 26, 43, 26), ("LOCAL ARCHIVE", 27, 84, 14),
        ("文档标题：春季工作计划", 27, 157, 18), ("交接地点：上海", 27, 195, 18),
        ("Reference 2048", 27, 307, 16)],
    2: [("Delivery Notes", 31, 54, 28), ("Archive Room", 31, 147, 18),
        ("Invoice 2048", 31, 208, 17), ("Signed copy pending", 31, 304, 15)],
}


def font_for(text, size):
    face = "msyh.ttc" if not text.isascii() else "arial.ttf"
    return ImageFont.truetype(str(Path("C:/Windows/Fonts") / face), size*SCALE)


def scan(lines):
    img = Image.new("RGB", (W*SCALE, H*SCALE), "white")
    d = ImageDraw.Draw(img)
    for text, x, y, size in lines:
        d.text((x*SCALE, y*SCALE), text, fill=(22,37,46), font=font_for(text, size), anchor="lt")
    d.rectangle([27*SCALE, 119*SCALE, 333*SCALE, 119*SCALE+3], fill=(113,141,149))
    return ImageReader(img)


def make(out):
    out.mkdir(parents=True, exist_ok=False)
    buf = io.BytesIO()
    c = Canvas(buf, pagesize=(W,H))
    c.setTitle("Local archive proof")
    c.bookmarkPage("scan"); c.addOutlineEntry("Local archive", "scan")
    c.drawImage(scan(PAGES[0]), 0, 0, W, H)
    c.linkRect("Jump to original text", "digital", (20,5,240,22), relative=0)
    c.showPage()
    c.bookmarkPage("digital"); c.addOutlineEntry("Original text", "digital")
    c.setFont("Helvetica",18); c.drawString(27,340,"DIGITAL ORIGINAL 17")
    c.showPage()
    # This sheet is stored sideways, with its upright display supplied by /Rotate
    # and a nonzero CropBox. Coordinates in PAGES are in the final upright view.
    c.setPageSize((H+70,W+60)); c.transform(0,1,-1,0,33+H,24)
    c.drawImage(scan(PAGES[2]),0,0,W,H)
    c.showPage(); c.setPageSize((W,H)); c.showPage(); c.save()
    writer=PdfWriter(clone_from=PdfReader(io.BytesIO(buf.getvalue())))
    writer.pages[2].cropbox=RectangleObject((33,24,33+H,24+W)); writer.pages[2].rotate(90)
    with (out/"scans.pdf").open("xb") as fh: writer.write(fh)
    writer.encrypt(user_password="", owner_password="synthetic-owner", algorithm="AES-128")
    with (out/"protected.pdf").open("xb") as fh: writer.write(fh)


def max_line_error(page, path, lines):
    data=subprocess.check_output(["pdftotext","-bbox","-cropbox","-f",str(page),"-l",str(page),str(path),"-"])
    words=[tuple(float(w.attrib[k]) for k in ("xMin","yMin","xMax","yMax"))
           for w in ET.fromstring(data).findall(".//{*}word")]
    # Compare each line of extracted glyphs against the actual drawn baseline
    # and extent, independently of the OCR text or its choice of word breaks.
    groups=[[] for _ in lines]
    refs=[]
    for text,x,y,size in lines:
        l,t,r,b=font_for(text,size).getbbox(text, anchor="lt")
        refs.append((x+l/SCALE,y+t/SCALE,x+r/SCALE,y+b/SCALE))
    for word in words:
        center=(word[1]+word[3])/2
        nearest=min(range(len(refs)),key=lambda i:abs(center-(refs[i][1]+refs[i][3])/2))
        groups[nearest].append(word)
    worst=0
    for ref,group in zip(refs,groups):
        assert group, f"Missing text bounds on page {page} at {ref}"
        box=(min(w[0] for w in group),min(w[1] for w in group),
             max(w[2] for w in group),max(w[3] for w in group))
        worst=max(worst,max(abs(a-b) for a,b in zip(box,ref)))
        assert max(abs(a-b) for a,b in zip(box,ref))<=6, (page,ref,box)
    return round(worst,2)


def verify(source, result, report):
    a,b=PdfReader(source),PdfReader(result)
    assert len(a.pages)==len(b.pages)==4
    assert result.read_bytes().startswith(source.read_bytes()), "Original byte prefix was rewritten"
    assert [p.title for p in a.outline]==[p.title for p in b.outline]
    assert [len(p.get("/Annots",[])) for p in a.pages]==[len(p.get("/Annots",[])) for p in b.pages]
    assert b.pages[2].rotation==90 and list(b.pages[2].cropbox)==[33,24,33+H,24+W]
    compact=lambda s: "".join(s.split())
    metrics={}
    with tempfile.TemporaryDirectory(dir=result.parent) as tmp:
        t=Path(tmp)
        for name,path in [("before",source),("after",result)]:
            subprocess.run(["pdftoppm","-r","96","-png",str(path),str(t/name)],check=True,capture_output=True)
        for page in range(1,5):
            with Image.open(t/f"before-{page}.png") as before, Image.open(t/f"after-{page}.png") as after:
                assert before.size==after.size and before.tobytes()==after.tobytes(), f"Page {page} changed appearance"
            text=subprocess.check_output(["pdftotext","-f",str(page),"-l",str(page),"-enc","UTF-8",str(result),"-"]).decode("utf-8").strip()
            if page-1 in PAGES:
                assert not a.pages[page-1].extract_text().strip()
                phrase = "档案交接记录" if page == 1 else "Archive Room"
                assert phrase in text, f"Cannot search for {phrase!r} as a continuous phrase"
                wanted=compact("".join(s[0] for s in PAGES[page-1]))
                actual=compact(text)
                # Levenshtein edit distance, measured against the printed source (punctuation included).
                costs=list(range(len(actual)+1))
                for i,ch in enumerate(wanted,1):
                    new=[i]
                    for j,ch2 in enumerate(actual,1):new.append(min(costs[j]+1,new[-1]+1,costs[j-1]+(ch!=ch2)))
                    costs=new
                metrics[page]={"text":text,"reference_chars":len(wanted),"edits":costs[-1],
                               "max_line_edge_error_pt":max_line_error(page,result,PAGES[page-1])}
                assert costs[-1]/len(wanted)<=.10, metrics[page]
            elif page==2:assert text=="DIGITAL ORIGINAL 17"
            else:assert not text
    print(json.dumps(metrics,ensure_ascii=False,indent=2))
    print("Four pages visually identical at 96 DPI; original digital text, bookmarks, link, crop and rotation retained.")
    if report:report.write_text(json.dumps(metrics,ensure_ascii=False,indent=2),encoding="utf-8")


if __name__=="__main__":
    p=argparse.ArgumentParser(); sub=p.add_subparsers(dest="cmd",required=True)
    sub.add_parser("make").add_argument("out",type=Path)
    v=sub.add_parser("verify");v.add_argument("source",type=Path);v.add_argument("result",type=Path);v.add_argument("--report",type=Path)
    args=p.parse_args(); make(args.out) if args.cmd=="make" else verify(args.source,args.result,args.report)
