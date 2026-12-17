"""Measure page order, one-inch swatch and optional annotation independently of RustReader.

Use only with the original three-page fixture made by generate-m5-output-fixture.py.
Pass images in delivery order, or pass a PDF from a virtual printer.
"""
import argparse
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from PIL import Image, ImageChops
from pypdf import PdfReader


def color_box(image, channels):
    masks = [plane.point(lambda n: 255 if lo <= n <= hi else 0)
             for plane, (lo, hi) in zip(image.convert("RGB").split(), channels)]
    return ImageChops.multiply(ImageChops.multiply(*masks[:2]), masks[2]).getbbox()


def verify(args, images, printed):
    for physical, path in zip(args.pages, images, strict=True):
        with Image.open(path) as image:
            w, h = image.size
            blue = color_box(image, [(0, 80), (25, 145), (160, 255)])
            assert blue is not None, f"Missing blue strip on physical page {physical}"
            x, y, right, bottom = blue
            length, thickness = sorted([right - x, bottom - y], reverse=True)
            assert (bottom-y > right-x) == (physical == 3), (physical, blue)
            assert abs(length/thickness - 4) < 0.35, (physical, blue)
            marks = color_box(image, [(180, 255), (0, 90), (180, 255)])
            assert bool(marks) == (physical == 1 and args.annotations), (physical, marks)
            source_w, source_h = (288, 360) if physical == 1 else (540, 360)
            if printed:
                # Poppler generated 72 dpi images: pixels here equal paper points.
                if args.scale == "actual":
                    assert abs(length - 72) <= 2, (physical, length)
                else:
                    assert length > 75, (physical, length, "small proof pages must enlarge")
            else:
                assert abs(w-source_w*args.dpi/72) <= 1 and abs(h-source_h*args.dpi/72) <= 1
                assert abs(length-args.dpi) <= 2, (physical, length, args.dpi)
            assert abs((x + right)/2-w/2) < max(2, w*.035)
            assert abs((y + bottom)/2-h/2) < max(2, h*.035)
            print(f"file page {physical}: {w} x {h}, strip {length} x {thickness}, annotation {bool(marks)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pages", nargs="+", type=int, choices=(1, 2, 3), required=True)
    parser.add_argument("--annotations", action="store_true")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--images", nargs="+", type=Path)
    source.add_argument("--printed", type=Path)
    parser.add_argument("--dpi", type=int, help="Requested DPI for images")
    parser.add_argument("--scale", choices=("actual", "fit"), default="actual")
    args = parser.parse_args()
    if args.images:
        if not args.dpi or args.dpi < 1:
            parser.error("--images requires --dpi")
        verify(args, args.images, False)
    else:
        assert len(PdfReader(args.printed).pages) == len(args.pages)
        with TemporaryDirectory(dir=args.printed.parent) as tmp:
            prefix = Path(tmp) / "sheet"
            subprocess.run(["pdftoppm", "-r", "72", "-png", str(args.printed), str(prefix)], check=True)
            verify(args, sorted(Path(tmp).glob("sheet-*.png")), True)
