"""Create the local three-page print proof and its permission variants."""
import argparse
from io import BytesIO
from pathlib import Path

from pypdf import PdfReader, PdfWriter
from pypdf.constants import UserAccessPermissions as Allow
from pypdf.generic import (
    ArrayObject, DecodedStreamObject, DictionaryObject, NameObject, NumberObject,
)
from reportlab.pdfgen import canvas


def rect(values):
    return ArrayObject([NumberObject(n) for n in values])


def make(output):
    output.mkdir(parents=True, exist_ok=True)
    variants = {
        "press-proof": None,
        "print-only": Allow.PRINT,
        "extract-only": Allow.EXTRACT,
        "accessibility-only": Allow.EXTRACT_TEXT_AND_GRAPHICS,
        "no-output": Allow(0),
    }
    if any((output / (name + ".pdf")).exists() for name in variants):
        raise FileExistsError("Choose a fresh fixture directory.")
    buf = BytesIO()
    pdf = canvas.Canvas(buf, invariant=True)
    # The blue strip on every page is exactly one inch wide (72 PDF points).
    for index, ((w, h), title) in enumerate([
        ((288, 360), "One-inch swatch"), ((540, 360), "Landscape proof"),
        ((360, 540), "Rotated proof"),
    ], 1):
        pdf.setPageSize((w, h))
        pdf.setFillColorRGB(0.06, 0.16, 0.27)
        pdf.setFont("Helvetica", 11)
        pdf.drawString(32, h - 46, f"RUSTREADER    /    OUTPUT PROOF    0{index}")
        pdf.setFont("Helvetica-Bold", 22)
        pdf.drawString(32, h - 92, title)
        pdf.setFillColorRGB(0.04, 0.34, 0.80)
        pdf.rect((w - 72) / 2, (h - 18) / 2, 72, 18, stroke=0, fill=1)
        pdf.showPage()
    pdf.save()
    for name, permissions in variants.items():
        w = PdfWriter(clone_from=BytesIO(buf.getvalue()))
        w.pages[2].rotate(90)
        # Real annotation, not painted into the source page: a magenta swatch.
        appearance = DecodedStreamObject()
        appearance.set_data(b"q 1 0 1 rg 0 0 36 18 re f Q")
        appearance.update({
            NameObject("/Type"): NameObject("/XObject"),
            NameObject("/Subtype"): NameObject("/Form"),
            NameObject("/BBox"): rect([0, 0, 36, 18]),
            NameObject("/Resources"): DictionaryObject(),
        })
        w.add_annotation(0, DictionaryObject({
            NameObject("/Type"): NameObject("/Annot"), NameObject("/Subtype"): NameObject("/Square"),
            NameObject("/F"): NumberObject(4), NameObject("/Rect"): rect([36, 72, 72, 90]),
            NameObject("/AP"): DictionaryObject({NameObject("/N"): w._add_object(appearance)}),
        }))
        if permissions is not None:
            # Set the PDF spec's reserved bits in addition to the feature bits.
            w.encrypt("reader", "test-owner", permissions_flag=Allow(0xfffff0c0 | permissions),
                      algorithm="AES-128")
        path = output / f"{name}.pdf"
        with path.open("xb") as f:
            w.write(f)
        reader = PdfReader(path, password="reader" if permissions is not None else None)
        assert len(reader.pages) == 3 and reader.pages[2].rotation == 90
        print(path)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    make(p.parse_args().output)
