"""Third-party producer fixtures: ReportLab, embedded Microsoft YaHei, and XeTeX/xdvipdfmx."""
import argparse,io,subprocess,os
from pathlib import Path
from reportlab.pdfgen import canvas
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from pypdf import PdfReader,PdfWriter
from pypdf.generic import NameObject,DictionaryObject,TextStringObject
def write(out:Path):
    out.mkdir(parents=True,exist_ok=False)
    pdfmetrics.registerFont(TTFont("ProofCJK",Path(os.environ["WINDIR"])/"Fonts"/"msyh.ttc",subfontIndex=0))
    b=io.BytesIO();c=canvas.Canvas(b,pagesize=(420,540));c.setTitle("Original body edit · print proof")
    c.setFillColorRGB(.12,.18,.24);c.rect(0,460,420,80,fill=1,stroke=0)
    c.setFillColorRGB(1,1,1);c.setFont("Helvetica",11);c.drawString(28,509,"RUSTREADER  /  ORIGINAL BODY");c.setFont("Helvetica-Bold",22);c.drawString(28,476,"Delivery 2025")
    c.setFillColorRGB(.12,.18,.24);c.setFont("ProofCJK",18);c.drawString(28,411,"交付草稿：北京");c.setFont("ProofCJK",11);c.drawString(28,382,"保留正文：上海定稿已核对。")
    t=c.beginText(28,333);t.setFont("Helvetica",16);t.textOut("OLD LONG");t.textOut(" | FIXED NEIGHBOUR");c.drawText(t)
    t=c.beginText(28,284);t.setFont("Helvetica",16);t.textOut("PRIVATE-123");t.textOut(" | UNMOVED TEXT");c.drawText(t)
    c.addLiteral("BT /F1 14 Tf 1 0 0 1 28 237 Tm [(Ker) -35 (ned)] TJ ( | NEXT) Tj ET")
    c.addLiteral("/Span << /ActualText (protected transcript) >> BDC BT /F1 10 Tf 1 0 0 1 28 178 Tm (MARKED) Tj ET EMC")
    c.addLiteral("q BT /F1 10 Tf 3 Tr 1 0 0 1 28 140 Tm (INVISIBLE) Tj ET Q")
    c.addLiteral("q BT /F1 10 Tf 7 Tr 1 0 0 1 28 114 Tm (CLIP) Tj ET Q")
    c.showPage();c.setFont("Helvetica",14);c.drawString(28,476,"Unaffected second page.");c.showPage();c.save()
    with (out/"original.pdf").open("xb") as f:f.write(b.getvalue())
    w=PdfWriter(clone_from=PdfReader(io.BytesIO(b.getvalue())));w.pages[1][NameObject("/Contents")]=w.pages[0].raw_get("/Contents");w.pages[1][NameObject("/Resources")]=w.pages[0].raw_get("/Resources")
    with (out/"shared.pdf").open("xb") as f:w.write(f)
    # XeTeX produces Type0 Identity-H subset CIDs; no original stream surgery in this fixture.
    (out/"typeset.tex").write_text(r"""\documentclass{article}
\usepackage{fontspec}\setmainfont{Microsoft YaHei}
\pagestyle{empty}\begin{document}
\noindent 交付草稿北京\par
\noindent 上海定稿已核对\par
\noindent Report 2025\par
\noindent Keep this line.\par
\end{document}""",encoding="utf8")
    subprocess.run(["xelatex","-no-shell-escape","-interaction=batchmode","-halt-on-error","typeset.tex"],cwd=out,check=True)
if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("out",type=Path);write(p.parse_args().out)
