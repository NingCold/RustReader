"""Check the saved handover, its original and any virtual-printed copies with Poppler."""
import subprocess
import sys
from itertools import groupby
from pathlib import Path
from tempfile import TemporaryDirectory
from PIL import Image, ImageChops
from pypdf import PdfReader


def colors(im, rgb, tol=18):
    masks = [plane.point(lambda v: 255 if abs(v-c) <= tol else 0)
             for plane, c in zip(im.convert("RGB").split(), rgb)]
    return ImageChops.multiply(ImageChops.multiply(*masks[:2]), masks[2])


def check_sheet(im, filled):
    # The green header spans the source width. Find it on the *physical paper*
    # rather than assuming the printer's fit, margins or centering.
    mask = colors(im, (24, 67, 63))
    for y in range(im.height):
        hit = mask.crop((0,y,im.width,y+1)).getbbox()
        if hit and hit[2]-hit[0] > im.width*.4:
            break
    else:
        raise AssertionError("missing registration band on first sheet")
    x=hit[0]
    scale=(hit[2]-x)/432
    # Regions exclude the template's labels, box outlines and writing rules.
    for name, roi in [("recipient",(38,196,305,231)),("check",(39,295,53,309)),
                      ("signature",(38,380,218,440))]:
        l,t,r,b=roi
        region=im.crop((round(x+l*scale),round(y+t*scale),
                        round(x+r*scale),round(y+b*scale))).convert("L")
        ink=sum(region.histogram()[:128])
        assert (ink>4) == filled,(name,ink,roi,im.size)


def verify(pdf, filled):
    assert len(PdfReader(pdf).pages)==2
    with TemporaryDirectory(dir=pdf.parent) as tmp:
        prefix=Path(tmp)/"sheet"
        subprocess.run(["pdftoppm","-r","110","-png",str(pdf),str(prefix)],check=True)
        with Image.open(prefix.with_name("sheet-1.png")) as first:
            check_sheet(first, filled)
        with Image.open(prefix.with_name("sheet-2.png")) as second:
            stripe=second.crop((0,second.height//2,second.width,second.height//2+1))
            spans=[]
            for color in [(24,67,63),(62,116,104),(136,170,145),(216,190,136)]:
                mask=colors(stripe,color).tobytes()
                runs=[list(group) for on,group in groupby(range(len(mask)),key=lambda x:mask[x]!=0) if on]
                span=max(runs,key=len)
                assert len(span)>stripe.width*.06
                spans.append((span[0],span[-1]))
            assert all(a[1]<b[0] for a,b in zip(spans,spans[1:])),spans
    print(f"{pdf.name}: 2 sheets in order, recipient/check/signature {'present' if filled else 'absent'}")


out=Path(sys.argv[1])
verify(out/"assembled.pdf",False)
verify(out/"signed.pdf",True)
text=subprocess.check_output(["pdftotext","-f","1","-l","1","-enc","UTF-8",str(out/"signed.pdf"),"-"]).decode()
assert "林晓" in text.replace(" ","") and "M7-204" in text,text
for virtual in sys.argv[2:]:
    verify(Path(virtual),True)
