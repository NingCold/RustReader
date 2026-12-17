"""Generate a public, two-page AcroForm and refusal cases. All contents are synthetic."""
import argparse, io
from pathlib import Path
from reportlab.pdfgen import canvas
from reportlab.lib.colors import Color, white
from pypdf import PdfReader, PdfWriter
from pypdf.generic import NameObject as N,TextStringObject as T,DictionaryObject as D,ArrayObject as A,NumberObject as I,BooleanObject as B
def build(out: Path):
    out.mkdir(parents=True,exist_ok=True)
    buf=io.BytesIO(); c=canvas.Canvas(buf,pagesize=(420,540)); c.setTitle("RustReader · Local delivery confirmation")
    def header(page):
        c.setFillColorRGB(.13,.18,.24);c.rect(0,466,420,74,fill=1,stroke=0)
        c.setFillColor(white);c.setFont("Helvetica",10);c.drawString(28,506,"RUSTREADER   /   DELIVERY")
        c.setFont("Helvetica-Bold",18);c.drawString(28,482,"Delivery confirmation" if page==1 else "Final review")
        c.setFillColorRGB(.14,.2,.25);c.setFont("Helvetica",10);c.drawString(28,26,f"INTERACTIVE FORM  /  {page} OF 2")
    def caption(y,t):
        c.setFillColorRGB(.15,.20,.24);c.setFont("Helvetica-Bold",10);c.drawString(30,y,t)
    header(1);caption(417,"01    RECIPIENT NAME")
    c.acroForm.textfield(name="recipient",x=30,y=375,width=330,height=32,value="Initial recipient",fontSize=15,borderWidth=1,fillColor=white)
    caption(334,"02    CONSENT");c.acroForm.checkbox(name="consent",x=30,y=296,size=22,checked=False,buttonStyle='check',fillColor=white)
    c.drawString(65,301,"Release the proof for delivery")
    caption(252,"03    DELIVERY METHOD")
    for i,t in enumerate(("Email copy","Printed copy")):
        c.acroForm.radio(name="route",value=str(i),selected=i==0,x=30+i*165,y=209,buttonStyle='circle',size=20,fillColor=white)
        c.drawString(58+i*165,215,t)
    c.showPage();header(2);caption(417,"04    REVIEW STATUS")
    c.acroForm.choice(name="review",options=["OPEN","OK"],value="OPEN",x=30,y=370,width=290,height=34,fontSize=15,fillColor=white)
    caption(317,"05    NOTES");c.acroForm.textfield(name="notes",x=30,y=216,width=330,height=77,value="",fieldFlags="multiline",fontSize=13,fillColor=white)
    c.showPage();c.save()
    w=PdfWriter(clone_from=PdfReader(io.BytesIO(buf.getvalue())));a=w.root_object["/AcroForm"]
    a[N("/NeedAppearances")]=B(False)
    fields={str(k.get_object()["/T"]):k.get_object() for k in a["/Fields"]}
    for name,label in [("recipient","收件人"),("consent","确认交付"),("route","送达方式"),("review","复核结果"),("notes","备注")]:
        fields[name][N("/TU")]=T(label)
    fields["recipient"][N("/CustomKeep")]=T("fixture sentinel")
    fields["route"][N("/Opt")]=A([T("电子邮件"),T("纸质寄送")])
    fields["review"][N("/Opt")]=A([A([T("OPEN"),T("待复核")]),A([T("OK"),T("核对通过")])])
    with (out/"interactive.pdf").open("xb") as f:w.write(f)
    for key in ["readonly","script","xfa","dynamic"]:
        p=PdfWriter(clone_from=out/"interactive.pdf");form=p.root_object["/AcroForm"];first=form["/Fields"][0].get_object()
        if key=="readonly":first[N("/Ff")]=I(int(first.get("/Ff",0))|1)
        if key=="script":first[N("/AA")]=D({N("/K"):D({N("/S"):N("/JavaScript"),N("/JS"):T("event.rc = true;")})})
        if key=="xfa":form[N("/XFA")]=T("synthetic XFA signpost")
        if key=="dynamic":form[N("/NeedAppearances")]=B(True)
        with (out/f"{key}.pdf").open("xb") as f:p.write(f)
if __name__=="__main__":
    p=argparse.ArgumentParser();p.add_argument("out",type=Path);build(p.parse_args().out)
