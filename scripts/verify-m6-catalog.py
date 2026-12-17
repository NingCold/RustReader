"""Independently read the real PDFs written by examples/m6_catalog_smoke.rs."""
import argparse
from pathlib import Path
from pypdf import PdfReader


def rows(reader):
    result = []
    def walk(branch, depth):
        for item in branch:
            if isinstance(item, list):
                walk(item, depth + 1)
            else:
                dest = item.dest_array
                result.append((depth, item.title, reader.get_destination_page_number(item), dest[1:]))
    walk(reader.outline, 0)
    return result


def verify(source, output):
    before = PdfReader(source, strict=True)
    edited = PdfReader(output / "catalog.pdf", strict=True)
    extracted = PdfReader(output / "extracted.pdf", strict=True)
    old, new = rows(before), rows(edited)
    assert new == [(0, "南码头 · 潮汐", 2, old[0][3]), (1, "灯塔", 2, old[1][3]),
                   (1, "航线", 4, ["/Fit"]), (0, "附图 · 礁石窗口", 4, old[2][3])]
    assert old[0][3] == ["/XYZ", 72, 250, 1.5]
    assert old[1][3] == ["/FitH", 270] and old[2][3] == ["/FitR", 144, 232, 380, 460]
    assert edited.page_labels == ["i", "序", "卷-IV", "卷-V", "A-1"]
    assert extracted.page_labels == ["A-1", "i", "卷-V"]
    assert [p.extract_text() for p in before.pages] == [p.extract_text() for p in edited.pages]
    target = edited.named_destinations["harbor.beacon"]
    assert edited.get_destination_page_number(target) == 3 and target.dest_array[1:] == ["/FitH", 270]
    assert edited.pages[0]["/Annots"][1].get_object()["/A"]["/D"] == "harbor.beacon"
    print("pypdf: hierarchy, XYZ/FitH/FitR parameters, shared named link, labels and page text verified")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    verify(args.source, args.output)
