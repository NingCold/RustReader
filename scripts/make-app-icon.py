"""Regenerate the checked-in app icons from assets/rustreader.svg."""

from pathlib import Path
from xml.etree import ElementTree

from fontTools.pens.recordingPen import RecordingPen
from fontTools.svgLib.path import parse_path
from matplotlib.backends.backend_agg import FigureCanvasAgg
from matplotlib.figure import Figure
from matplotlib.patches import PathPatch
from matplotlib.path import Path as DrawingPath
from PIL import Image


def drawing_path(data):
    pen = RecordingPen()
    parse_path(data, pen)
    commands = {
        "moveTo": DrawingPath.MOVETO,
        "lineTo": DrawingPath.LINETO,
        "qCurveTo": DrawingPath.CURVE3,
        "curveTo": DrawingPath.CURVE4,
    }
    vertices, codes = [], []
    for verb, points in pen.value:
        if verb == "closePath":
            vertices.append((0, 0))
            codes.append(DrawingPath.CLOSEPOLY)
        else:
            vertices.extend(points)
            codes.extend([commands[verb]] * len(points))
    return DrawingPath(vertices, codes)


def rasterize(source):
    root = ElementTree.parse(source).getroot()
    x, y, width, height = map(float, root.attrib["viewBox"].split())
    figure = Figure(figsize=(4, 4), dpi=128, facecolor="none")
    canvas = FigureCanvasAgg(figure)
    axes = figure.add_axes((0, 0, 1, 1), xlim=(x, x + width), ylim=(y + height, y))
    axes.set_axis_off()
    for path in root.findall("{http://www.w3.org/2000/svg}path"):
        axes.add_patch(
            PathPatch(drawing_path(path.attrib["d"]), facecolor=path.attrib["fill"], edgecolor="none")
        )
    canvas.draw()
    raster = Image.frombytes("RGBA", canvas.get_width_height(), canvas.buffer_rgba().tobytes())
    return raster.resize((256, 256), Image.Resampling.LANCZOS)


if __name__ == "__main__":
    assets = Path(__file__).resolve().parents[1] / "assets"
    icon = rasterize(assets / "rustreader.svg")
    icon.save(assets / "rustreader.png")
    icon.save(assets / "rustreader.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
