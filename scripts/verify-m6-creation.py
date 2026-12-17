"""Independent checks on the synthetic m6_creation_smoke result, including the eight-page preview."""
import argparse
import json
import runpy
import subprocess
from pathlib import Path
from PIL import Image, ImageChops, ImageOps, ImageStat
from pypdf import PdfReader


def verify(source: Path, out: Path, labeled_source: Path | None = None):
    reader = PdfReader(out / "assembled.pdf", strict=True)
    base = PdfReader(source / "structures.pdf", strict=True)
    donor = PdfReader(source / "中文兼容样本.pdf", strict=True)
    assert len(reader.pages) == 8
    for position, original in [(1, base.pages[0]), (2, base.pages[2]), (4, donor.pages[0]), (5, donor.pages[1])]:
        actual = reader.pages[position]
        assert actual.extract_text() == original.extract_text() and actual.extract_text().strip()
        assert list(actual.mediabox) == list(original.mediabox)
        assert list(actual.cropbox) == list(original.cropbox) and actual.rotation == original.rotation
        assert [(i.image.size, i.image.tobytes()) for i in actual.images] == [(i.image.size, i.image.tobytes()) for i in original.images]
    nav = runpy.run_path(str(Path(__file__).with_name("verify-m1-structures.py")))
    assert nav["flat_outline"](reader) == [("第一页：中文", 1), ("子书签：第三页", 2), ("第三页：旋转", 2)]
    assert nav["links"](reader) == [(1, 2), (4, 5)]
    assert {k: reader.get_destination_page_number(v) for k, v in reader.named_destinations.items()} == {"stay": 2}
    assert reader.attachments == base.attachments and reader.metadata == base.metadata
    catalog = reader.trailer["/Root"]
    assert catalog["/RustReaderCustom"] == base.trailer["/Root"]["/RustReaderCustom"]
    assert catalog["/Metadata"].get_data() == base.trailer["/Root"]["/Metadata"].get_data()
    for position, original in [(1, base.pages[0]), (4, donor.pages[0])]:
        def annotations(page):
            return [(a.get("/Subtype"), a.get("/Contents"), a.get("/CustomField"),
                     a["/AP"]["/N"].get_data() if "/AP" in a else None)
                    for ref in page["/Annots"] if (a := ref.get_object()).get("/Subtype") != "/Link"]
        assert annotations(reader.pages[position]) == annotations(original)
    img = reader.pages[3].images[0].image.convert("RGB")
    assert img.size == (100, 60) and img.getpixel((20, 20)) == (180, 20, 40) and img.getpixel((70, 20)) == (255, 255, 255)
    assert PdfReader(out / "snapshot.pdf", strict=True).pages[0].images[0].image.convert("RGB").tobytes() == img.tobytes()
    clip = PdfReader(out / "clipboard.pdf", strict=True).pages[0].images[0].image.convert("RGB")
    assert clip.size == (48, 32) and clip.getcolors() == [(48 * 32, (30, 120, 220))]
    with Image.open(out / "orientation6.jpg") as jpeg:
        ref = ImageOps.exif_transpose(jpeg).convert("RGB")
    actual = reader.pages[7].images[0].image.convert("RGB")
    assert actual.size == ref.size == (40, 80)
    assert max(ImageStat.Stat(ImageChops.difference(ref, actual)).mean) < 2
    prefix = out / "poppler-page"
    subprocess.run(["pdftoppm", "-png", "-scale-to", "540", str(out/"assembled.pdf"), str(prefix)], check=True, capture_output=True)
    errors = []
    for page in range(1, 9):
        with Image.open(out / f"thumbnail-{page}.png") as thumb, Image.open(out / f"poppler-page-{page}.png") as native:
            assert abs(thumb.width - native.width) <= 1 and abs(thumb.height - native.height) <= 1
            a, b = [im.convert("RGB").resize((48, 48), Image.Resampling.BOX) for im in (thumb, native)]
            error = max(ImageStat.Stat(ImageChops.difference(a, b)).mean)
            assert error < 6, (page, error)
            errors.append(round(error, 2))
    result = {"pages": len(reader.pages), "internal_links": nav["links"](reader), "all_original_text_and_annotations_preserved": True,
              "base_catalog_and_attachments_preserved": True, "png_alpha_and_oriented_jpeg_correct": True,
              "largest_channel_mean_preview_error_vs_poppler": errors}
    geom = PdfReader(out / "inherited-geometry.pdf", strict=True)
    page = geom.pages[1]
    assert geom.trailer["/Root"]["/Pages"]["/Rotate"] == 90
    assert list(geom.trailer["/Root"]["/Pages"]["/CropBox"]) == [0, 0, 100, 120]
    assert page.rotation == 0 and list(page.cropbox) == list(page.mediabox) == [0, 0, 144, 180]
    assert "/OwnerKey" not in page["/Resources"]
    result["new_page_did_not_inherit_recipient_rotation_crop_resources"] = True
    assert "/PageLabels" not in catalog
    if labeled_source:
        mixed = PdfReader(out / "mixed-labels.pdf", strict=True)
        source_labels = PdfReader(labeled_source, strict=True).page_labels
        assert mixed.page_labels == ["1", "5", source_labels[1], source_labels[4]] == ["1", "5", "ii", "A-1"]
        result["mixed_page_labels_after_clipping"] = mixed.page_labels
    (out/"independent-creation.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print("PASS:", result)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--source", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--labeled-source", type=Path, help="Also check mixed numbering from the optional M5a fixture")
    a = p.parse_args()
    verify(a.source, a.output, a.labeled_source)
