"""Independent pypdf content/graph checks and Poppler appearance renders."""
from pathlib import Path
import argparse, json, subprocess
from pypdf import PdfReader
from pypdf.generic import IndirectObject

def verify_comment_removal(output, original):
    marker = "中文评论 · 便签"
    def comments(reader):
        return [a["/Contents"] for ref in reader.pages[0]["/Annots"]
                if "/Contents" in (a := ref.get_object())]
    def has_marker(value):
        if isinstance(value, dict):
            return any(has_marker(item) for item in value.values())
        if isinstance(value, list):
            return any(has_marker(item) for item in value)
        return value == marker
    baseline = comments(original)
    assert baseline.count(marker) == 1
    results = {}
    for name, restored in [("comment-current", False), ("comment-restored", True),
                           ("comment-removed", False), ("comment-extracted", False)]:
        reader = PdfReader(output / (name + ".pdf"), strict=True)
        assert comments(reader) == (baseline if restored else [c for c in baseline if c != marker]), name
        ids = {(i, g) for g, bucket in reader.xref.items() if g != 65535 for i in bucket if i}
        ids.update((i, 0) for i in reader.xref_objStm)
        matches = sorted(i for i, g in ids if has_marker(reader.get_object(IndirectObject(i, g, reader))))
        assert len(matches) == int(restored), (name, matches)
        results[name] = {"visible": restored, "xref_objects_containing_deleted_comment": matches}
    return results

def verify(source, output):
    original=PdfReader(source/"中文兼容样本.pdf",strict=True)
    donor=PdfReader(source/"structures.pdf",strict=True)
    mappings={"annotated":[0,1,2,3,4,5],"reordered":[2,0,1,3,4,5],"rotated":[2,0,1,3,4,5],"extracted":[0,3],"deleted":[2,0,3,4,5],"inserted":[2,0,"d0","d1",3,4,5]}
    results={}
    for name,mapping in mappings.items():
        path=output/(name+".pdf"); r=PdfReader(path,strict=True)
        assert len(r.pages)==len(mapping),(name,"count")
        for i,old in enumerate(mapping):
            src=donor.pages[int(old[1:])] if isinstance(old,str) else original.pages[old]
            page=r.pages[i]
            assert page.extract_text()==src.extract_text(),(name,i,"text")
            assert list(page.mediabox)==list(src.mediabox),(name,i,"media")
            assert list(page.cropbox)==list(src.cropbox),(name,i,"crop")
            assert [(img.image.size,img.image.tobytes()) for img in page.images]==[(img.image.size,img.image.tobytes()) for img in src.images],(name,i,"image")
            rotated=name in ("rotated","extracted","deleted","inserted") and old in (0,1)
            assert page.rotation==(src.rotation+90*rotated)%360,(name,i,"rotation",page.rotation)
        page_ids={p.indirect_reference.idnum:i for i,p in enumerate(r.pages)}
        def walk(items):
            for item in items:
                if isinstance(item,list):yield from walk(item)
                else:yield (item.title,r.get_destination_page_number(item))
        outline=list(walk(r.outline));assert all(p is not None for _,p in outline),(name,"outline")
        for i,p in enumerate(r.pages):
            for ref in p.get("/Annots",[]):
                a=ref.get_object()
                if a.get("/Subtype")=="/Link":
                    dest=a.get("/Dest") or a.get("/A",{}).get("/D")
                    if isinstance(dest,str):assert dest in r.named_destinations,(name,i,"named link")
                    elif isinstance(dest,list):assert dest[0].idnum in page_ids,(name,i,"link")
        assert r.metadata==original.metadata,(name,"metadata")
        assert r.attachments==original.attachments,(name,"attachments")
        results[name]={"pages":len(r.pages),"outline":outline,"complete_content_geometry_images_navigation":"pass"}
        subprocess.run(["pdftoppm","-f","1","-singlefile","-scale-to","1200","-png",str(path),str(output/("poppler-"+name))],check=True,capture_output=True)
    annotated=PdfReader(output/"annotated.pdf")
    results["comment_removal"] = verify_comment_removal(output, annotated)
    annotations=[a.get_object() for a in annotated.pages[0]["/Annots"]]
    assert len([a for a in annotations if a.get("/Subtype")!="/Link"])==6
    for kind in ["/Highlight","/Underline","/StrikeOut","/Text"]:
        assert any(a.get("/Subtype")==kind and str(a.get("/Contents","")).startswith("中文评论") for a in annotations),kind
    assert all(a["/AP"]["/N"].get_object().get_data() for a in annotations if str(a.get("/Contents","")).startswith(("中文评论","旧高亮改色")))
    assert any(a.get("/Contents")=="旧高亮改色，保留原始字典与几何。" for a in annotations)
    # Reuse the independently specified M1 catalog invariants against outputs
    # produced by the new transactional save path.
    import runpy
    checks=runpy.run_path(str(Path(__file__).with_name("verify-m1-structures.py")))
    flat_outline, links=checks["flat_outline"],checks["links"]
    structural=PdfReader(source/"structures.pdf",strict=True)
    for name,mapping,expected_links,expected_outline in [
        ("structures-deleted",[0,2,3,4,5],[(0,1)],[("第一页：中文",0),("子书签：第三页",1),("第三页：旋转",1)]),
        ("structures-reordered",[2,0,1,3,4,5],[(1,2),(1,0)],[("第一页：中文",1),("第二页：多栏",2),("子书签：第三页",0),("第三页：旋转",0)]),
    ]:
        r=PdfReader(output/(name+".pdf"),strict=True)
        assert flat_outline(r)==expected_outline;assert links(r)==expected_links
        assert r.metadata==structural.metadata;assert r.attachments==structural.attachments
        assert r.trailer["/Root"]["/Metadata"].get_data()==structural.trailer["/Root"]["/Metadata"].get_data()
        assert r.trailer["/Root"]["/RustReaderCustom"]=="keep-catalog-extension"
        for i,old in enumerate(mapping):assert r.pages[i].extract_text()==structural.pages[old].extract_text()
        old=next(a.get_object() for a in structural.pages[0]["/Annots"] if a.get_object().get("/Subtype")=="/Square")
        a=next(a.get_object() for a in r.pages[mapping.index(0)]["/Annots"] if a.get_object().get("/Subtype")=="/Square")
        assert a["/Contents"]==old["/Contents"];assert a["/CustomField"]=="keep-unknown";assert a["/AP"]["/N"].get_data()==old["/AP"]["/N"].get_data()
    r=PdfReader(output/"structures-inserted.pdf",strict=True);assert len(r.pages)==9;assert links(r)==[(0,4),(1,2),(1,3)]
    assert flat_outline(r)==[("第一页：中文",0),("第二页：多栏",4),("第三页：旋转",5)]
    assert r.attachments==structural.attachments
    (output/"independent-results.json").write_text(json.dumps(results,ensure_ascii=False,indent=2),encoding="utf-8")
    print("PASS: complete page text, image bytes, boxes, rotations, metadata, attachments, internal destinations, annotations and Chinese comments; Poppler rendered all outputs")
if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("--source",type=Path,required=True);p.add_argument("--output",type=Path,required=True);a=p.parse_args();verify(a.source,a.output)
