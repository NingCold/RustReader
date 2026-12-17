"""Make local M6 sources, or check the new PDF independently with pypdf/Pillow.

Recipe in RustReader: A4 portrait blank, Harbor.pdf, Appendix.pdf, plate.png.
All four sources are in that order; both PDFs use all pages.
"""
import argparse
from io import BytesIO
from pathlib import Path

from PIL import Image
from pypdf import PdfReader, PdfWriter
from pypdf.annotations import Link, Text
from pypdf.constants import PageLabelStyle
from pypdf.generic import Fit
from reportlab.pdfgen import canvas


def source(path, titles, color, prefix):
    buf = BytesIO()
    c = canvas.Canvas(buf, pagesize=(360, 504), invariant=1)
    c.setTitle(path.stem)
    for i, title in enumerate(titles):
        c.setFillColor(color)
        c.rect(0, 416, 360, 88, stroke=0, fill=1)
        c.setFillColor("white")
        c.setFont("Helvetica", 13)
        c.drawString(28, 459, f"FIELD NOTES    /    {path.stem.upper()}    {i + 1:02d}")
        c.setFillColor("#1C3242")
        c.setFont("Helvetica-Bold", 24)
        c.drawString(28, 350, title)
        c.showPage()
    c.save()
    w = PdfWriter(clone_from=BytesIO(buf.getvalue()))
    w.add_outline_item(titles[0], 0)
    w.add_outline_item(titles[1], 1, fit=Fit.xyz(28, 350, 1.5))
    w.add_annotation(0, Link(rect=(28, 340, 260, 380), target_page_index=1,
                             fit=Fit.xyz(28, 350, 1.5)))
    w.add_annotation(1, Text(rect=(25, 85, 45, 105), text=f"{path.stem} note"))
    w.add_attachment(path.stem + ".txt", b"local test attachment")
    w.set_page_label(0, 1, style=PageLabelStyle.DECIMAL, prefix=prefix, start=1)
    with path.open("xb") as f:
        w.write(f)


def fixtures(folder):
    folder.mkdir(parents=True, exist_ok=False)
    source(folder / "Harbor.pdf", ("Low tide", "Open water"), "#156F66", "H-")
    source(folder / "Appendix.pdf", ("Lighthouse", "Headland"), "#425F8F", "A-")
    image = Image.new("RGBA", (192, 96), (0, 0, 0, 0))
    image.paste((24, 90, 140, 255), (10, 10, 182, 86))
    image.save(folder / "plate.png")


def check(folder, result):
    r = PdfReader(result, strict=True)
    assert len(r.pages) == 6
    assert tuple(round(float(n)) for n in r.pages[0].mediabox[2:]) == (595, 842)
    assert not (r.pages[0].extract_text() or "").strip()
    assert list(r.attachments) == ["Harbor.txt"]
    assert [(b.title, r.get_destination_page_number(b)) for b in r.outline] == [
        ("Low tide", 1), ("Open water", 2)]
    assert list(r.outline[1].dest_array[1:]) == ["/XYZ", 28, 350, 1.5]
    assert r.page_labels[1:5] == ["H-1", "H-2", "A-1", "A-2"], r.page_labels
    for offset, stem in [(1, "Harbor"), (3, "Appendix")]:
        original = PdfReader(folder / f"{stem}.pdf")
        for i in range(2):
            p = r.pages[offset+i]
            assert p.extract_text() == original.pages[i].extract_text()
            assert list(p.mediabox) == list(original.pages[i].mediabox)
        link = r.pages[offset]["/Annots"][0].get_object()
        dest = link["/Dest"] if "/Dest" in link else link["/A"]["/D"]
        assert dest[0].idnum == r.pages[offset+1].indirect_reference.idnum
        assert list(dest[1:]) == ["/XYZ", 28, 350, 1.5]
        assert r.pages[offset+1]["/Annots"][0].get_object()["/Contents"] == f"{stem} note"
    page = r.pages[-1]
    assert tuple(page.mediabox[2:]) == (144, 72)
    image = page.images[0].image.convert("RGB")
    assert image.size == (192, 96)
    assert image.getpixel((0, 0)) == (255, 255, 255)
    assert image.getpixel((20, 20)) == (24, 90, 140)
    print("PASS: 6 native pages, both PDFs' complete body texts and page boxes, 2 links, "
          "2 annotations, base outline/attachment, page labels and white-composited image.")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("folder", type=Path)
    p.add_argument("--check", type=Path)
    args = p.parse_args()
    if args.check:
        check(args.folder, args.check)
    else:
        fixtures(args.folder)
