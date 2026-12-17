"""Generate review #7 PDFs and inspect the exported DOCX (not just extracted text).

python scripts/review-word-columns.py make WORK
cargo run --locked --example m8d_word_smoke -- --export WORK/river.pdf WORK/river.docx 1,2
python scripts/review-word-columns.py verify WORK/river.docx river
"""
import argparse
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from PIL import Image, ImageDraw
from reportlab.lib.utils import ImageReader
from reportlab.pdfgen.canvas import Canvas

W, H = 552, 670
WNS = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
ns = {"w": WNS}
P, T = ("{%s}%s" % (WNS, name) for name in ("p", "tbl"))
A = ["West transect starts at dawn.", "Follow the lower bank.", "Mark the alder crossing.",
     "Record the gravel bar.", "[image]", "Figure 1. West channel profile.",
     "West transect ends at Alder Bend."]
B = ["East transect starts at noon.", "Measure the inlet width.", "East bank survey complete."]
C = ["West stations open at noon.", "Check the lower ford.", "West bank entries complete."]
D = ["East stations open at dawn.", "Locate the elm stand.", "Survey the upper bend.",
     "Record each depth.", "Mark the final stake.", "[image]", "Figure 2. East channel profile.",
     "East transect ends at Elm Gate."]
TITLES = ["West bank survey", "Eastern floodplain: paired field stations"]
FOOTERS = ["Source: survey stations on both banks, spring field archive / sheet 01.",
           "Source: survey stations on both banks, spring field archive / sheet 02."]


def plate(page):
    im = Image.new("RGB", (360, 76), "#e6efe7" if page == 0 else "#e8eef4")
    dr = ImageDraw.Draw(im)
    contour = [(0, 50), (47, 44), (111, 57), (173, 40), (247, 43), (304, 27), (360, 31)]
    dr.line(contour, fill="#39776f" if page == 0 else "#41668a", width=5)
    for x, y in contour[1:-1]:
        dr.ellipse([x-4,y-4,x+4,y+4], fill="#b35e3c")
    return ImageReader(im)


def make(out):
    out.mkdir(parents=True, exist_ok=False)
    pdf = Canvas(str(out/"river.pdf"), pagesize=(W,H), pageCompression=1)
    pdf.setTitle("River survey | two banks")
    for index, contents in enumerate(((A,B),(C,D))):
        pdf.setFont("Helvetica-Bold", 22)
        pdf.drawString(45,H-75,TITLES[index])
        ys = ([122,148,170,192,250,267,289],[148,170,192]) if index == 0 else (
              [145,167,189],[115,137,159,181,203,260,277,299])
        # Opposite painting order; the second page has *no* same-baseline pairs.
        for col in (1,0):
            x = [45,299][col]
            for txt,y in zip(contents[col],ys[col],strict=True):
                if txt=="[image]":
                    pdf.drawImage(plate(index), x,H-y,180,38)
                else:
                    caption=txt.startswith("Figure")
                    pdf.setFont("Helvetica-Oblique" if caption else "Helvetica", 10 if caption else 13)
                    pdf.drawString(x, H-y, txt)
        pdf.setFont("Helvetica", 10)
        pdf.drawCentredString(W/2,H-365,FOOTERS[index])
        pdf.showPage()
    pdf.save()
    pdf = Canvas(str(out/"ambiguous.pdf"), pagesize=(W,H))
    for y in [130,154,178]:
        for x in [45,299]:
            pdf.setFont("Helvetica",13)
            pdf.drawString(x,H-y,"Observation post")
    # Between baselines, not covering any letters: this must hit the gutter
    # guard itself, not the unrelated covered-text protection.
    pdf.drawImage(plate(0),158,H-140,178,6)
    pdf.showPage();pdf.save()


def marks(node):
    # A merged Word paragraph may contain several source lines.
    out=[]
    for p in node.findall("w:p",ns):
        out.append("[image]" if p.find(".//w:drawing",ns) is not None else
                   "".join(t.text or "" for t in p.findall(".//w:t",ns)))
    return " ".join(s for s in out if s)


def verify(path,mode):
    with ZipFile(path) as z:
        body=ET.fromstring(z.read("word/document.xml")).find("w:body",ns)
        tables=body.findall("w:tbl",ns)
        wanted={"river":[(A,B),(C,D)],
                "review":[(["L1 Left begins.","L2 Continue.","L3 Left ends."],["R1 Right begins.","R2 Right ends."])],
                "equal":[(["North bank","Begin at the old crossing.","Measure the water depth.","North marker A12"],
                          ["South bank","Find the stone steps.","Record the reed line.","South marker B24"])]}[mode]
        assert len(tables)==len(wanted)
        for table,expected in zip(tables,wanted):
            rows=table.findall("w:tr",ns); assert len(rows)==1
            cells=rows[0].findall("w:tc",ns); assert len(cells)==3 and not marks(cells[1])
            assert (marks(cells[0]),marks(cells[2]))==tuple(" ".join(lines) for lines in expected),(
                marks(cells[0]),marks(cells[2]))
        if mode=="river":
            blocks=[]
            for child in body:
                words="".join(t.text or "" for t in child.findall(".//w:t",ns))
                if child.tag==T: blocks.append("[columns]")
                elif child.tag==P and words: blocks.append(words)
            assert blocks==[TITLES[0],"[columns]",FOOTERS[0],TITLES[1],"[columns]",FOOTERS[1]],blocks
            assert len(body.findall(".//w:drawing",ns))==2
            names=[n for n in z.namelist() if n.startswith("word/media/")]
            assert len(names)==2
            for name in names:
                with Image.open(BytesIO(z.read(name))) as img:
                    assert img.size==(360,76)
        elif mode == "review":
            # Testing cell contents alone would miss a duplicate tail outside the table.
            full="".join(t.text or "" for t in body.findall(".//w:t",ns))
            assert full.count("L3 Left ends.")==1
    print(f"{path.name}: {len(tables)} verified column group(s), both cells in order.")


if __name__=="__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    sub=ap.add_subparsers(dest="cmd",required=True)
    sub.add_parser("make").add_argument("path",type=Path)
    chk=sub.add_parser("verify");chk.add_argument("path",type=Path);chk.add_argument("mode",choices=["river","review","equal"])
    a=ap.parse_args()
    make(a.path) if a.cmd=="make" else verify(a.path,a.mode)
