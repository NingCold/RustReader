"""Prepare a synthetic proof sheet; independently compare a RustReader-edited copy."""
import argparse
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
from PIL import Image, ImageChops, ImageDraw
from pypdf import PdfReader
from reportlab.lib.colors import HexColor
from reportlab.pdfgen.canvas import Canvas

W,H=420,520
OLD,NEW="Batch LT-041","Batch LT-014"

def plate(path, revised):
    im=Image.new("RGB",(640,260),"#e6d9c2" if not revised else "#c7dcd7")
    d=ImageDraw.Draw(im)
    for x in range(-160,800,60):
        d.polygon([(x,260),(x+26,260),(x+164,0),(x+138,0)],
                  fill="#ae6847" if not revised else "#287978")
    d.rectangle((28,25,127,49),fill="#24343a")
    im.save(path)

def make(folder):
    folder.mkdir(parents=True,exist_ok=False)
    old,revised=folder/"copper.png",folder/"teal.png"
    plate(old,False); plate(revised,True)
    c=Canvas(str(folder/"specimen.pdf"), pagesize=(W,H),invariant=True)
    c.setTitle("Alloy archive / material proof")
    def line(x,top,s,size,font,color):
        c.setFont(font,size); c.setFillColor(HexColor(color)); c.drawString(x,H-top,s)
    for page,title in enumerate(("Specimen record","Reference plate"),1):
        c.bookmarkPage(f"p{page}")
        c.addOutlineEntry(title,f"p{page}",0)
        c.setFillColor(HexColor("#24343a")); c.rect(0,H-9,W,9,stroke=0,fill=1)
        line(30,52,"ALLOY ARCHIVE    /    MATERIAL STUDIES",10,"Helvetica-Bold","#466369")
        line(30,107,title,36,"Helvetica-Bold","#192d31")
        c.setStrokeColor(HexColor("#94a7a6")); c.line(30,H-128,390,H-128)
        line(30,164,"IDENTIFICATION",9,"Helvetica-Bold","#466369")
        line(30,202,OLD if page==1 else "Reference 01",24,"Courier","#192d31")
        line(30,236,"Specimen photographed under diffuse light.",12,"Helvetica","#263d40")
        c.drawImage(str(old),30,H-420,width=360,height=146)
        line(30,455,"SURFACE STUDY",9,"Helvetica-Bold","#466369")
        line(30,491,"TEST SPECIMEN   /   RR-08",9,"Helvetica","#466369")
        line(368,491,f"0{page}",12,"Courier","#192d31")
        c.showPage()
    c.save()

def verify(source,candidate):
    old,new=PdfReader(source,strict=True),PdfReader(candidate,strict=True)
    assert len(old.pages)==len(new.pages)==2
    assert [b.title for b in old.outline]==[b.title for b in new.outline]
    assert old.pages[0].extract_text().replace(OLD,NEW)==new.pages[0].extract_text()
    assert old.pages[1].extract_text()==new.pages[1].extract_text()
    text=subprocess.check_output(["pdftotext","-enc","UTF-8","-layout",str(candidate),"-"]).decode()
    assert NEW in text and OLD not in text
    with TemporaryDirectory(dir=candidate.parent) as tmp:
        for name,pdf in [("before",source),("after",candidate)]:
            subprocess.run(["pdftoppm","-png","-r","144",str(pdf),str(Path(tmp)/name)],check=True)
        def load(name):return Image.open(Path(tmp)/name).convert("RGB")
        before,after=load("before-1.png"),load("after-1.png")
        diff=ImageChops.difference(before,after)
        for box in [(55,345,480,416),(58,545,782,842)]:
            assert diff.crop(box).getbbox(),("no visible change",box)
            ImageDraw.Draw(diff).rectangle(box,fill=(0,0,0))
        assert not diff.getbbox(),("unexpected change outside edits",diff.getbbox())
        assert not ImageChops.difference(load("before-2.png"),load("after-2.png")).getbbox()
        assert after.getpixel((650,700))[1]>before.getpixel((650,700))[1]
    print("PASS: edited text extracts, target image changed, surrounding layout and shared reference page identical.")

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    sub=cli.add_subparsers(required=True)
    m=sub.add_parser("make");m.add_argument("directory",type=Path);m.set_defaults(op=lambda a:make(a.directory))
    v=sub.add_parser("verify");v.add_argument("source",type=Path);v.add_argument("candidate",type=Path)
    v.set_defaults(op=lambda a:verify(a.source,a.candidate))
    args=cli.parse_args();args.op(args)
