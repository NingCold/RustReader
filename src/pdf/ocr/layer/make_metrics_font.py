"""Rebuild the original RustReader OCR metrics font with fontTools; no host fonts are used."""
from pathlib import Path
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

fb = FontBuilder(1000, isTTF=True)
fb.setupGlyphOrder([".notdef", "cell", "space"])
fb.setupCharacterMap({0x2588: "cell", 0x20: "space"})
cell = TTGlyphPen(None)
cell.moveTo((0, -100))
for pt in [(0, 900), (1000, 900), (1000, -100)]:
    cell.lineTo(pt)
cell.closePath()
empty = TTGlyphPen(None).glyph()
fb.setupGlyf({".notdef": empty, "cell": cell.glyph(), "space": empty})
fb.setupHorizontalMetrics({g: (1000, 0) for g in fb.font.getGlyphOrder()})
fb.setupHorizontalHeader(ascent=900, descent=-100)
fb.setupNameTable({"familyName": "RustReader OCR Metrics", "styleName": "Regular",
                   "psName": "RustReaderOCRMetrics", "fullName": "RustReader OCR Metrics",
                   "uniqueFontIdentifier": "RustReaderOCRMetrics-1"})
fb.setupOS2(sTypoAscender=900, sTypoDescender=-100, usWinAscent=900, usWinDescent=100,
            sCapHeight=900, sxHeight=900, fsType=0)
fb.setupPost(keepGlyphNames=False)
fb.font.recalcTimestamp = False
fb.font["head"].created = fb.font["head"].modified = 3_700_000_000
fb.save(Path(__file__).with_name("metrics.ttf"))
