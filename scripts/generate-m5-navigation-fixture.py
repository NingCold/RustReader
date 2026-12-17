"""Create original, local M5 reading fixtures; requires reportlab and pypdf.

Run with --output <new-directory>. The Chinese font subset is for local QA,
as in the M1 fixtures; do not redistribute the generated PDFs with the app.
"""
import argparse
import json
from io import BytesIO
from pathlib import Path

from pypdf import PdfReader, PdfWriter
from pypdf.annotations import Link
from pypdf.constants import PageLabelStyle
from pypdf.generic import (
    ArrayObject, DictionaryObject, Fit, NameObject, NumberObject, TextStringObject,
)
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas


LABELS = ["i", "ii", "1", "2", "A-1"]
SEAM = ["甲页末：落日入海。", "乙页首：潮声又起。"]
DIRECT_RECT = (58, 638, 460, 680)
NAMED_RECT = (58, 576, 460, 618)
ROTATED_RECT = (144, 232, 380, 460)


def draw_pages(font):
    pdfmetrics.registerFont(TTFont("FixtureCJK", str(font), subfontIndex=0))
    stream = BytesIO()
    pdf = canvas.Canvas(stream, pagesize=(612, 842), pageCompression=1, invariant=1)
    pdf.setTitle("潮汐手记 · 阅读定位样本")

    def line(y, content, size=17, x=72, color="#182F43"):
        pdf.setFillColor(color)
        pdf.setFont("FixtureCJK", size)
        pdf.drawString(x, y, content)

    def marker(y, title, body):
        pdf.setFillColor("#DBEFEA")
        pdf.rect(64, y - 58, 475, 56, stroke=0, fill=1)
        line(y - 28, title, 22)
        line(y - 84, body)

    line(756, "潮汐手记", 32)
    line(715, "卷首 i　路线索引")
    for rect, title in [
        (DIRECT_RECT, "直达：正文 1 · 南码头"),
        (NAMED_RECT, "命名：正文 2 · 灯塔"),
    ]:
        x0, y0, x1, y1 = rect
        pdf.setFillColor("#E3EDF8")
        pdf.rect(x0, y0, x1-x0, y1-y0, stroke=0, fill=1)
        line(y0 + 13, title)
    pdf.showPage()

    line(766, "序 · 出港前", 27)
    line(718, "卷首 ii　起航时，墨迹还没有干。")
    line(40, SEAM[0], 21)
    pdf.showPage()

    line(800, SEAM[1], 21)
    line(747, "正文章一 · 离岸", 27)
    line(693, "上段：船离开旧渡口。")
    marker(250, "南码头 · 直接目标", "下段：红色的系缆柱已经露出水面。")
    pdf.showPage()

    line(765, "正文章二 · 入港", 27)
    line(713, "上段：灯塔还在远方。")
    marker(270, "灯塔 · 命名目标", "下段：第三次闪光后，渡船驶进避风港。")
    pdf.showPage()

    # Rotated 90 degrees and cropped below. Counter-orient the lettering so the
    # landscape appendix reads normally, while its FitR remains in raw PDF points.
    pdf.setStrokeColor("#177F76")
    pdf.rect(144, 232, 236, 228, stroke=1, fill=0)
    pdf.translate(365, 244)
    pdf.rotate(90)
    line(0, "A-1　附图", 17, x=0)
    line(40, "旋转窗口 · 礁石", 21, x=0)
    pdf.showPage()
    pdf.save()
    return stream


def generate(output, font):
    output.mkdir(parents=True, exist_ok=True)
    labeled = output / "navigation.pdf"
    unlabeled = output / "navigation-unlabeled.pdf"
    expected = output / "expected.json"
    if any(path.exists() for path in (labeled, unlabeled, expected)):
        raise FileExistsError("Choose a new output directory; existing fixtures are not replaced.")

    writer = PdfWriter(clone_from=draw_pages(font))
    writer.pages[4].rotate(90)
    writer.pages[4].cropbox.lower_left = (24, 18)
    writer.pages[4].cropbox.upper_right = (588, 824)
    writer.set_page_label(0, 1, PageLabelStyle.LOWERCASE_ROMAN, start=1)
    writer.set_page_label(2, 3, PageLabelStyle.DECIMAL, start=1)
    writer.set_page_label(4, 4, PageLabelStyle.DECIMAL, prefix="A-", start=1)

    xyz = Fit.xyz(72, 250, 1.5)
    writer.add_outline_item("南码头 · 下段", 2, fit=xyz)
    writer.add_outline_item("灯塔 · 下段", 3, fit=Fit.fit_horizontally(270))
    writer.add_outline_item("附图 · 礁石窗口", 4, fit=Fit.fit_rectangle(*ROTATED_RECT))
    writer.add_annotation(0, Link(rect=DIRECT_RECT, target_page_index=2, fit=xyz))

    alias = TextStringObject("harbor.beacon")
    writer.add_named_destination_array(alias, ArrayObject([
        writer.pages[3].indirect_reference, NameObject("/FitH"), NumberObject(270),
    ]))
    writer.add_annotation(0, DictionaryObject({
        NameObject("/Type"): NameObject("/Annot"), NameObject("/Subtype"): NameObject("/Link"),
        NameObject("/Rect"): ArrayObject([NumberObject(n) for n in NAMED_RECT]),
        NameObject("/Border"): ArrayObject([NumberObject(0)] * 3),
        NameObject("/A"): DictionaryObject({NameObject("/S"): NameObject("/GoTo"), NameObject("/D"): alias}),
    }))
    with labeled.open("xb") as f:
        writer.write(f)
    del writer.root_object[NameObject("/PageLabels")]
    with unlabeled.open("xb") as f:
        writer.write(f)

    reader = PdfReader(labeled)
    assert reader.page_labels == LABELS
    assert reader.pages[1].extract_text().strip().endswith(SEAM[0])
    assert reader.pages[2].extract_text().strip().startswith(SEAM[1])
    assert "/PageLabels" not in PdfReader(unlabeled).root_object
    expected.write_text(json.dumps({
        "labels": LABELS, "seam_physical_pages": [2, 3], "seam_lines": SEAM,
        "direct": {"physical_page": 3, "label": "1", "view": ["XYZ", 72, 250, 1.5],
                   "source_rect": DIRECT_RECT, "paragraph": "南码头 · 直接目标"},
        "named": {"name": str(alias), "physical_page": 4, "label": "2", "view": ["FitH", 270],
                  "source_rect": NAMED_RECT, "paragraph": "灯塔 · 命名目标"},
        "rotated": {"physical_page": 5, "label": "A-1", "rotation": 90,
                    "crop_box": [24, 18, 588, 824], "view": ["FitR", *ROTATED_RECT]},
    }, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(labeled.resolve())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=Path(".cache/m5a/input"))
    parser.add_argument("--font", type=Path, default=Path("C:/Windows/Fonts/msyh.ttc"))
    args = parser.parse_args()
    generate(args.output, args.font)
