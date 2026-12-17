"""Independent text, geometry, all-stream inventory and rendered-page checks for M8a."""
from pathlib import Path
import argparse,json,subprocess,xml.etree.ElementTree as ET,math
from PIL import Image,ImageChops,ImageStat
from pypdf import PdfReader
from pypdf.generic import IndirectObject,StreamObject,ContentStream

def run(*args):
    return subprocess.run(args,check=True,capture_output=True).stdout
def coords(pdf):
    root=ET.fromstring(run("pdftotext","-bbox","-enc","UTF-8",str(pdf),"-"))
    return [(w.text, tuple(float(w.get(v)) for v in ("xMin","yMin","xMax","yMax"))) for w in root.findall(".//{*}word")]
def pos(words,txt):
    return next(rect for word,rect in words if word==txt)
def streams(reader):
    for gen,items in reader.xref.items():
        for id_ in items:
            if id_:
                obj=reader.get_object(IndirectObject(id_,gen,reader))
                if isinstance(obj,StreamObject):
                    yield obj.get_data()
def verify(source:Path,out:Path):
    before=PdfReader(source/"original.pdf",strict=True);after=PdfReader(out/"revised.pdf",strict=True)
    assert len(before.pages)==len(after.pages)==2
    old=before.pages[0].extract_text();new=after.pages[0].extract_text()
    for text in ["Delivery 2025","交付草稿：北京","OLD LONG","PRIVATE-123","Kerned"]:
        assert text in old and text not in new,text
    for text in ["Receipt 2026","交付定稿：上海","NEW","FIXED NEIGHBOUR","UNMOVED TEXT","Kern","NEXT"]:
        assert text in new,text
    assert before.pages[1].get_contents().get_data()==after.pages[1].get_contents().get_data()
    for pg in range(2):
        assert list(before.pages[pg].mediabox)==list(after.pages[pg].mediabox)
        assert before.pages[pg].rotation==after.pages[pg].rotation
    def fonts(r):
        fs=r.pages[0]["/Resources"]["/Font"]
        return [(name,str(f.get_object()["/BaseFont"]),f.get_object()['/ToUnicode'].get_data() if '/ToUnicode' in f.get_object() else None,
                f.get_object()['/FontDescriptor']['/FontFile2'].get_data() if '/FontDescriptor' in f.get_object() else None) for name,f in fs.items()]
    assert fonts(before)==fonts(after)
    # Even unreferenced objects are inspected. Source font maps still contain their
    # legitimate glyph definitions, but no former occurrence may survive in a detached stream.
    assert not any(b"PRIVATE-123" in s or b"OLD LONG" in s or b"Delivery 2025" in s for s in streams(after))
    c0,c1=coords(source/"original.pdf"),coords(out/"revised.pdf")
    maximum=max(abs(a-b) for word in ["FIXED","NEIGHBOUR","UNMOVED","TEXT","NEXT"] for a,b in zip(pos(c0,word),pos(c1,word)))
    assert maximum <=.002,maximum
    shared=PdfReader(out/"shared-revised.pdf",strict=True)
    assert "PRIVATE-123" not in shared.pages[0].extract_text() and "PRIVATE-123" in shared.pages[1].extract_text()
    assert shared.pages[1].get_contents().get_data()==before.pages[0].get_contents().get_data()
    tex=PdfReader(source/"typeset.pdf",strict=True);newtex=PdfReader(out/"typeset-revised.pdf",strict=True)
    assert newtex.pages[0].extract_text()==tex.pages[0].extract_text().replace("交付草稿北京","交付定稿上海")
    assert "交付定稿上海" in run("pdftotext","-enc","UTF-8",str(out/"typeset-revised.pdf"),"-").decode()
    for p,prefix in [(source/"original.pdf","before"),(out/"revised.pdf","after")]:
        run("pdftoppm","-r","144","-png",str(p),str(out/prefix))
    first,second=(Image.open(out/f"{pre}-1.png").convert("RGB") for pre in ("before","after"))
    delta=ImageChops.difference(first,second);assert delta.getbbox()
    # Only original text areas can differ. Check all surrounding page pixels, including
    # the following relative text, untouched graphics, marked content and adjacent lines.
    boxes=[(26,471,218,503),(26,405,178,434),(26,328,113,351),(26,276,129,303),(26,231,79,255)]
    for l,b,r,t in boxes:
        box=(2*l,2*(540-t),2*r,2*(540-b))
        assert delta.crop(box).getbbox(),box
        delta.paste((0,0,0),box)
    assert delta.getbbox() is None,delta.getbbox()
    assert ImageChops.difference(Image.open(out/"before-2.png"),Image.open(out/"after-2.png")).getbbox() is None
    result={"reportlab_embedded_and_core":True,"xetex_identity_h":True,"unchanged_neighbour_max_delta_pt":maximum,"old_private_text_in_any_saved_stream":False,"shared_original_page_retained":True,"unchanged_pixels_outside_edited_runs":True}
    (out/"independent-text.json").write_text(json.dumps(result,indent=2),encoding="utf8");print("PASS",result)
if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("source",type=Path);p.add_argument("output",type=Path);a=p.parse_args();verify(a.source,a.output)
