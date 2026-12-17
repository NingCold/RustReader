"""Validate canonical interactive field state, unchanged structure & both real print settings."""
import argparse, json, re, subprocess
from pathlib import Path
from pypdf import PdfReader
from pypdf.generic import ContentStream
from PIL import Image,ImageChops,ImageStat

def verify(source:Path,out:Path):
    src=PdfReader(source,strict=True)
    reader=PdfReader(out/"filled.pdf",strict=True)
    def fields(r):return {str(f.get_object()["/T"]):f.get_object() for f in r.trailer["/Root"]["/AcroForm"]["/Fields"]}
    f=fields(reader); b=fields(src)
    assert len(reader.pages)==len(src.pages)==2 and f.keys()==b.keys()
    assert [p.extract_text() for p in reader.pages]==[p.extract_text() for p in src.pages]
    assert f["recipient"]["/V"]=="林晓 · RustReader 2026" and f["recipient"]["/CustomKeep"]=="fixture sentinel"
    assert f["consent"]["/V"]==f["consent"]["/AS"]=="/Yes"
    assert f["route"]["/V"]=="/1" and [k.get_object()["/AS"] for k in f["route"]["/Kids"]]==["/Off","/1"]
    assert f["review"]["/V"]=="OK" and f["review"]["/I"]==[1] and f["review"]["/Opt"][1]==["OK","核对通过"]
    assert f["notes"]["/V"].splitlines()==["第一行：交付样稿。","第二行：本地留存。"]
    # Acrobat ignores a widget value painted only by a nested XObject: verify
    # actual top-level text operators, resources and Unicode mappings inside /Tx.
    for key,lines in {"recipient":["林晓 · RustReader 2026"],"review":["核对通过"],"notes":["第一行：交付样稿。","第二行：本地留存。"]}.items():
        ap=f[key]["/AP"]["/N"]; fonts=ap["/Resources"]["/Font"]
        in_tx=False;assembled=[];current=None
        for args,op in ContentStream(ap,reader).operations:
            if op==b"BMC" and str(args[0])=="/Tx":in_tx=True
            elif op==b"EMC":in_tx=False
            elif in_tx and op==b"BT":assembled.append("")
            elif in_tx and op==b"Tf":
                cmap=fonts[str(args[0])]["/ToUnicode"].get_data()
                current={int(k,16):bytes.fromhex(v.decode()).decode("utf-16-be") for k,v in re.findall(rb"<([0-9A-F]{2})>\s*<([0-9A-F]{4,8})>",cmap)}
            elif in_tx and op==b"Tj":
                encoded=args[0].original_bytes if hasattr(args[0],"original_bytes") else bytes(args[0])
                assembled[-1]+="".join(current[b] for b in encoded)
            elif in_tx:assert op!=b"Do"
        assert assembled==lines,(key,assembled)
        assert f[key]["/DA"]==b[key]["/DA"]
    for k in f:
        for key in ["/FT","/Ff","/Opt","/DV","/T","/TU"]:
            assert f[k].get(key)==b[k].get(key),(k,key)
    for after,before in [(f["consent"],b["consent"])]+[(a.get_object(),c.get_object())for a,c in zip(f['route']['/Kids'],b['route']['/Kids'],strict=True)]:
        for selection,states in before['/AP'].items():
            assert set(states)==set(after['/AP'][selection])
            for key in states:assert states[key].get_data()==after['/AP'][selection][key].get_data()
    for i in (1,2):
        assert [a.get_object()['/Subtype'] for a in reader.pages[i-1]["/Annots"]]==[a.get_object()['/Subtype'] for a in src.pages[i-1]["/Annots"]]
    for pdf,prefix in [(out/"filled.pdf","poppler"),(source,"before")]:
        subprocess.run(["pdftoppm","-png","-r","144",str(pdf),str(out/prefix)],capture_output=True,check=True)
    metrics={}
    for key,p,rect in [('name',1,[30,375,360,407]),('check',1,[30,296,52,318]),('radio',1,[195,209,215,229]),('choice',2,[30,370,320,404]),('notes',2,[30,216,360,293])]:
        box=(rect[0]*2+3,1080-rect[3]*2+3,rect[2]*2-3,1080-rect[1]*2-3)
        crops=[Image.open(out/f'{prefix}-{p}.png').convert('RGB').crop(box) for prefix in ['poppler','before','print-true','print-false']]
        def diff(a,b):return max(ImageStat.Stat(ImageChops.difference(crops[a],crops[b])).mean)
        assert diff(0,1)>4 and diff(0,2)<12 and diff(2,3)==0,(key,diff(0,1),diff(0,2),diff(2,3))
        metrics[key]=dict(poppler_change=round(diff(0,1),2),print_vs_poppler=round(diff(0,2),2),print_with_without_annotations=round(diff(2,3),2))
    (out/"independent-forms.json").write_text(json.dumps({"field_count":len(f),"popup_and_export_values_correct":True,"rendered_widget_regions":metrics},indent=2),encoding="utf-8")
    print("PASS: canonical forms, 5 widget regions and both uncommitted print preparations",metrics)
if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("source",type=Path);p.add_argument("output",type=Path);a=p.parse_args();verify(a.source,a.output)
