"""Independent graph regressions, including explicit deletion semantics."""
from pathlib import Path
import argparse
import json
from pypdf import PdfReader

def flat_outline(reader):
    result=[]
    def walk(items):
        for item in items:
            if isinstance(item,list): walk(item)
            else: result.append((item.title,reader.get_destination_page_number(item)))
    walk(reader.outline)
    return result

def links(reader):
    page_ids={page.indirect_reference.idnum:i for i,page in enumerate(reader.pages)}
    result=[]
    for i,page in enumerate(reader.pages):
        for ref in page.get("/Annots",[]):
            annotation=ref.get_object()
            if annotation.get("/Subtype")!="/Link": continue
            dest=annotation.get("/Dest") or annotation.get("/A",{}).get("/D")
            if isinstance(dest,str):
                target=reader.get_destination_page_number(reader.named_destinations[dest])
            else:
                target=page_ids.get(dest[0].idnum)
            assert target is not None,(i,"dangling internal destination")
            result.append((i,target))
    return result

def verify(root):
    source=PdfReader(root/"input/structures.pdf",strict=True)
    assert links(source)==[(0,1),(0,2)]
    assert len(flat_outline(source))==4
    result={}
    for kind,mapping,expected_links,expected_outline,names in [
        ("deleted",[0,2,3,4,5],[(0,1)],[("第一页：中文",0),("子书签：第三页",1),("第三页：旋转",1)],{"stay":1}),
        ("reordered",[2,0,1,3,4,5],[(1,2),(1,0)],[("第一页：中文",1),("第二页：多栏",2),("子书签：第三页",0),("第三页：旋转",0)],{"gone":2,"stay":0}),
    ]:
        reader=PdfReader(root/f"structures-{kind}.pdf",strict=True)
        assert flat_outline(reader)==expected_outline
        assert links(reader)==expected_links
        assert {key:reader.get_destination_page_number(dest) for key,dest in reader.named_destinations.items()}==names
        assert reader.metadata==source.metadata
        assert reader.attachments==source.attachments
        assert reader.trailer["/Root"]["/Metadata"].get_data()==source.trailer["/Root"]["/Metadata"].get_data()
        assert reader.trailer["/Root"]["/RustReaderCustom"]=="keep-catalog-extension"
        if kind=="deleted": assert "/OpenAction" not in reader.trailer["/Root"]
        unknown=next(ref.get_object() for ref in reader.pages[mapping.index(0)]["/Annots"] if ref.get_object()["/Subtype"]=="/Square")
        original=next(ref.get_object() for ref in source.pages[0]["/Annots"] if ref.get_object()["/Subtype"]=="/Square")
        assert unknown["/Contents"]==original["/Contents"]
        assert unknown["/CustomField"]=="keep-unknown"
        assert unknown["/AP"]["/N"].get_data()==original["/AP"]["/N"].get_data()
        for i,old in enumerate(mapping):
            assert reader.pages[i].extract_text()==source.pages[old].extract_text()
        result[kind]={"outline":flat_outline(reader),"links":links(reader),"metadata_xmp_attachment_unknown_annotation":"pass"}
    inserted=PdfReader(root/"structures-inserted.pdf",strict=True)
    assert len(inserted.pages)==9
    assert links(inserted)==[(0,4),(1,2),(1,3)]
    assert flat_outline(inserted)==[("第一页：中文",0),("第二页：多栏",4),("第三页：旋转",5)]
    assert inserted.attachments==source.attachments
    result["inserted"]={"links":links(inserted),"recipient_outline":flat_outline(inserted)}
    (root/"structure-results.json").write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding="utf-8")
    print("PASS: named/GoTo destinations, promoted nested bookmarks, imported link references, full metadata/XMP, attachment bytes and unknown annotation appearance")

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("--root",type=Path,default=Path(".cache/m1"))
    verify(parser.parse_args().root)
