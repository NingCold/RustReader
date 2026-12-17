"""Generate synthetic shared/masked XObjects; independently check M8 image editing."""
import argparse
import json
import subprocess
from pathlib import Path

from PIL import Image, ImageChops, ImageOps
from pypdf import PdfReader, PdfWriter
from pypdf.generic import (ArrayObject, BooleanObject, DecodedStreamObject,
                           DictionaryObject, NameObject as N, NumberObject)


def fixture(root):
    root.mkdir()
    w = PdfWriter()
    pages = [w.add_blank_page(width=200, height=140) for _ in range(4)]

    def stream(data, **keys):
        s = DecodedStreamObject()
        for k, v in keys.items():
            s[N("/"+k)] = N("/"+v) if isinstance(v, str) else NumberObject(v) if isinstance(v,int) else v
        s.set_data(data)
        return w._add_object(s)

    def image(color):
        mask = stream(bytes([255,180,120,255])*3, Type="XObject",Subtype="Image",Width=4,Height=3,ColorSpace="DeviceGray",BitsPerComponent=8)
        raw = bytes(color)*12
        return stream(raw, Type="XObject",Subtype="Image",Width=4,Height=3,ColorSpace="DeviceRGB",BitsPerComponent=8,SMask=mask)

    def resources(**bindings):
        xo = w._add_object(DictionaryObject({N("/"+k):v for k,v in bindings.items()}))
        return w._add_object(DictionaryObject({N("/XObject"):xo}))

    shared = image([10,80,165])
    unique = image([230,170,30])
    nested = stream(b"q 42 0 0 35 3 4 cm /Tile Do Q\n", Type="XObject",Subtype="Form",
                    BBox=ArrayObject(map(NumberObject,[0,0,50,45])),Resources=resources(Tile=shared))
    inherited = resources(Pic=shared, Nested=nested)
    pages[0].raw_get("/Parent").get_object()[N("/Resources")] = inherited
    first=stream(b"% shared prefix with non-image operators\nq 0.85 0.9 1 rg 0 0 200 140 re f Q\nq 48 0 0 36 12 76 cm /Pic Do Q\n")
    second=stream(b"q 68 0 0 36 96 76 cm /Pic Do Q\nq 1 0 0 1 83 9 cm /Nested Do Q\n")
    for p in pages[:2]:
        del p["/Resources"]  # The resource dictionary and both content streams are shared.
        p[N("/Contents")] = ArrayObject([first,second])
    pages[2][N("/Resources")]=resources(Only=unique)
    pages[2][N("/Contents")]=stream(b"q 120 0 0 80 40 30 cm /Only Do Q\n")
    keymask=stream(bytes([25,70,81])*12,Type="XObject",Subtype="Image",Width=4,Height=3,ColorSpace="DeviceRGB",BitsPerComponent=8,
                   Mask=ArrayObject(map(NumberObject,[0,1,0,1,0,1])))
    pages[3][N("/Resources")]=resources(Guard=keymask,Pic=shared)
    pages[3][N("/Contents")]=stream(b"q 44 0 0 32 10 70 cm /Guard Do Q\n/Span << /ActualText (Figure) >> BDC q 48 0 0 36 90 70 cm /Pic Do Q EMC\n")
    w.add_outline_item("Shared original",1)
    w.write(root/"source.pdf")

    # Independent RGBA oracle: the window's common file picker/EXIF decoder
    # has a separate UI-side test; the backend accepts top-to-bottom RGBA.
    png=Image.new("RGBA",(4,3))
    png.putdata([(200,30,40,255),(30,190,40,128),(100,20,210,128),(240,200,30,0)]*2+
                [(30,70,235,255),(30,100,230,128),(45,75,190,225),(110,75,195,255)])
    png.save(root/"alpha.png")
    (root/"alpha.rgba").write_bytes(png.tobytes())
    jpeg=Image.new("RGB",(24,12))
    for x in range(jpeg.width):
        for y in range(jpeg.height): jpeg.putpixel((x,y),((215 if x<12 else 20),(185 if y<6 else 30),45))
    exif=Image.Exif();exif[274]=6;jpeg.save(root/"turn-right.jpg",quality=98,subsampling=0,exif=exif)
    with Image.open(root/"turn-right.jpg") as raw:
        upright=ImageOps.exif_transpose(raw).convert("RGBA");assert upright.size==(12,24)
        (root/"turn-right.rgba").write_bytes(upright.tobytes())


def verify(root):
    names=["source","replaced","one-deleted","upright","unique-gone"]
    docs={k:PdfReader(root/(k+".pdf"),strict=True) for k in names}
    check=root/"independent";check.mkdir(exist_ok=True)
    def bindings(p): return p["/Resources"]["/XObject"]
    def painted(p): return [str(args[0]) for args,op in p.get_contents().operations if op==b"Do"]
    def image(p,key): return bindings(p)[key].get_object()
    def pixels(pdf,page):
        dest=check/f"{pdf}-p{page}"
        subprocess.run(["pdftoppm","-f",str(page),"-l",str(page),"-singlefile","-r","144","-png",
                        str(root/(pdf+".pdf")),str(dest)],check=True)
        with Image.open(dest.with_suffix(".png")) as im: return im.convert("RGB")

    original=docs["source"]; base_page2=pixels("source",2)
    first=original.pages[0]; ids=[r.idnum for r in first.raw_get("/Contents")]
    share_id=bindings(first).raw_get("/Pic").idnum
    for name,r in docs.items():
        b=r.pages[1]
        assert [v.idnum for v in b.raw_get("/Contents")]==ids and bindings(b).raw_get("/Pic").idnum==share_id
        assert b.get_contents().get_data()==original.pages[1].get_contents().get_data()
        assert not ImageChops.difference(base_page2,pixels(name,2)).getbbox()
        assert r.get_destination_page_number(r.outline[0])==1
    a=docs["replaced"].pages[0]; ops=painted(a)
    assert ops[1:]==["/Pic","/Nested"] and ops[0]!="/Pic"
    replacement=image(a,ops[0])
    with Image.open(root/"alpha.png") as packed:
        assert replacement.get_data()==packed.convert("RGB").tobytes()
        assert replacement["/SMask"].get_data()==packed.getchannel("A").tobytes()
    assert [v.idnum for v in a.raw_get("/Contents")][1]==ids[1]
    r0=pixels("source",1); r1=pixels("replaced",1)
    diff=ImageChops.difference(r0,r1).getbbox()
    assert diff and diff[0]>=23 and diff[2]<=122 and diff[1]>=55 and diff[3]<=130, diff
    # Same Form and second draw are untouched on replace; delete removes only second paint.
    deleted=docs["one-deleted"].pages[0]
    assert painted(deleted)==[ops[0],"/Nested"] and "/Pic" not in bindings(deleted)
    assert bindings(deleted)["/Nested"]["/Resources"]["/XObject"].raw_get("/Tile").idnum==share_id
    diff2=ImageChops.difference(r1,pixels("one-deleted",1)).getbbox()
    assert diff2 and diff2[0]>=191 and diff2[2]<=330 and diff2[1]>=55 and diff2[3]<=130,diff2
    # The unique original and its SMask become unreachable, including in the serialized xref.
    unique=bindings(original.pages[2]).raw_get("/Only")
    mask=unique.get_object().raw_get("/SMask")
    upright=docs["upright"]; final=docs["unique-gone"]; p=upright.pages[2]; key=painted(p)[0]; im=image(p,key)
    assert (im["/Width"],im["/Height"])==(12,24) and "/SMask" not in im
    assert im.get_data()==bytes(c for i,c in enumerate((root/"turn-right.rgba").read_bytes()) if i%4!=3)
    for r in [upright,final]:
        assert all(ref.idnum not in r.xref.get(0,{}) for ref in (unique,mask))
    assert not painted(final.pages[2]) and len(bindings(final.pages[2]))==0
    assert bindings(p).raw_get(key).idnum not in final.xref.get(0,{})
    assert pixels("unique-gone",3).getextrema()==((255,255),(255,255),(255,255))
    assert not ImageChops.difference(pixels("source",4),pixels("unique-gone",4)).getbbox()
    (check/"results.json").write_text(json.dumps({"pdfs":names,"other_page_pixels":"identical","replacement_changed_box":diff,
       "deletion_changed_box":diff2,"shared_content_ids":ids,"unique_image_and_mask_removed":[unique.idnum,mask.idnum],
       "unchanged_areas":"nested Form, page 2, page 4, bookmarks", "exif6_upright":[12,24]},indent=2),encoding="utf-8")
    print("PASS: independent XObjects, shared streams/resources, SMask, visible rectangles, unaffected pages and retired payloads.")

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action",choices=["fixture","verify"]);parser.add_argument("root",type=Path)
    a=parser.parse_args();(fixture if a.action=="fixture" else verify)(a.root)
