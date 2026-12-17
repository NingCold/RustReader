"""Independently inspect the retained directory from the m6_parts_smoke example."""
import argparse
import json
import subprocess
from pathlib import Path

from PIL import Image, ImageChops
from pypdf import PdfReader


def examine(path, physical):
    reader = PdfReader(path, strict=True)
    content = ["RECEIVER-1", "DONOR-2", "DONOR-3", "RECEIVER-4"]
    assert [p.extract_text() for p in reader.pages] == [content[i] for i in physical]
    assert reader.page_labels == [f"RECEIVER-{i+1}" for i in physical]
    assert dict(reader.attachments) == {"notes.txt": [b"RECEIVER-attachment"]}
    outline = [reader.get_destination_page_number(b) for b in reader.outline]
    assert outline == [physical.index(i) for i in [0, 2] if i in physical]
    ids = [p.indirect_reference.idnum for p in reader.pages]
    notes, links, uris = [], [], []
    for page in reader.pages:
        page_notes, page_links, page_uris = [], [], []
        for ref in page.get("/Annots", []):
            annot = ref.get_object()
            if "/P" in annot:
                assert annot.raw_get("/P").idnum == page.indirect_reference.idnum
            if annot["/Subtype"] == "/Link":
                if "/Dest" in annot:
                    dest = annot["/Dest"]
                    assert list(dest[1:]) == ["/XYZ", 24, 150, 1]
                    page_links.append(ids.index(dest[0].idnum))
                else:
                    page_uris.append(annot["/A"]["/URI"])
            elif annot["/Subtype"] == "/Text":
                page_notes.append(annot["/Contents"])
        notes.append(page_notes)
        links.append(page_links)
        uris.append(page_uris)
    intended = [2, 2, None, 1]
    assert links == [[physical.index(intended[i])] if intended[i] in physical else [] for i in physical]
    assert uris == [["https://example.invalid/reader"] if i == 0 else [] for i in physical]
    original_notes = [["RECEIVER-note-1","UNSAVED-SPLIT-NOTE"],["DONOR-note-2"],["DONOR-note-3"],["RECEIVER-note-4"]]
    assert notes == [original_notes[i] for i in physical]
    return {"text": [content[i] for i in physical], "labels":reader.page_labels, "bookmarks":outline,
            "links":links, "uris":uris, "notes":notes, "attachment":"RECEIVER-attachment", "ids":ids}


def render(pdf, page, prefix):
    subprocess.run(["pdftoppm","-f",str(page),"-l",str(page),"-singlefile","-r","100",
                    "-png",str(pdf),str(prefix)], check=True)
    with Image.open(prefix.with_suffix(".png")) as image:
        return image.convert("RGB")


def main(root):
    checks = root / "independent"
    checks.mkdir(exist_ok=True)
    cases = {"replacement.pdf":[0,1,2,3],"ranges/01_p1-1.pdf":[0],
             "ranges/02_p2-4.pdf":[1,2,3],"chapters/01_p1-2.pdf":[0,1],"chapters/02_p3-4.pdf":[2,3]}
    report = {f:examine(root/f, pages) for f,pages in cases.items()}
    assert [p.indirect_reference.idnum for p in PdfReader(root / "receiver.pdf").pages] == report["replacement.pdf"]["ids"]
    assert not (root / "cancelled-set").exists() and not list(root.glob(".rustreader-split-*"))
    source = render(root/"donor.pdf",2,checks/"donor-p2")
    assert source.getextrema() != ((255,255), (255,255), (255,255))
    for name, pdf, page in [("replaced-p2","replacement.pdf",2),("split-p1","ranges/02_p2-4.pdf",1)]:
        final = render(root/pdf,page,checks/name)
        assert final.size == source.size and not ImageChops.difference(source, final).getbbox()
    report["poppler"] = {"compared":"donor p2 = replacement p2 = range 2 p1", "pixels":source.size}
    (checks/"results.json").write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding="utf-8")
    print("PASS: five PDFs, recipient page identities, extracted text, labels, internal/URI links, bookmarks, comments, attachments, and donor/recipient/split rasters.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory",type=Path)
    main(parser.parse_args().directory)
