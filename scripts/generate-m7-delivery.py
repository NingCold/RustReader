"""Create a synthetic handover sheet and a marked image annex in a new directory."""
import sys
from pathlib import Path
from PIL import Image, ImageDraw
from reportlab.lib.colors import HexColor
from reportlab.pdfgen.canvas import Canvas

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=False)
w, h = 432, 540
c = Canvas(str(out / "handover.pdf"), pagesize=(w, h), invariant=True)
c.setTitle("Specimen / delivery note")

def label(x, top, s, size=10, font="Helvetica", color="#234d48"):
    c.setFillColor(HexColor(color))
    c.setFont(font, size)
    c.drawString(x, h-top, s)

c.setFillColor(HexColor("#18433f"))
c.rect(0, h-12, w, 12, stroke=0, fill=1)
label(36, 54, "FIELD RECORDS    /    SPECIMEN  07", 10, "Helvetica-Bold")
label(36, 105, "Material handover", 37, "Helvetica-Bold", "#142c29")
label(37, 131, "Record the recipient and acknowledge receipt of the attachment.", 10)
c.setStrokeColor(HexColor("#86aaa0"))
c.line(36, h-157, 396, h-157)
label(36, 184, "01     RECIPIENT", 10, "Helvetica-Bold")
c.line(36, h-234, 396, h-234)
label(36, 271, "02     ATTACHMENT", 10, "Helvetica-Bold")
c.rect(37, h-311, 18, 18)
label(66, 307, "I received the enclosed material plate.", 13, color="#142c29")
label(36, 370, "03     SIGNATURE", 10, "Helvetica-Bold")
c.line(36, h-443, 308, h-443)
label(36, 500, "DEMONSTRATION ONLY", 9, "Helvetica-Bold")
label(334, 500, "FORM  /  01", 9)
c.showPage()
c.save()
plate = Image.new("RGB", (576, 360), "#e6eee8")
d = ImageDraw.Draw(plate)
for i, color in enumerate(("#18433f", "#3e7468", "#88aa91", "#d8be88")):
    d.rectangle((32 + 131*i, 70, 142 + 131*i, 308), fill=color)
d.text((32, 27), "MATERIAL PLATE    /    07", fill="#142c29")
plate.save(out / "plate.png")
