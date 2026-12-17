"""Check M8b delivery with pypdf, OpenSSL and Poppler, independent of the Rust verifier."""
import argparse
import io
from pathlib import Path
import subprocess
import tempfile

from PIL import Image
from pypdf import PdfReader


def check_signature(path, temp, intact, whole):
    raw = path.read_bytes()
    fields = PdfReader(io.BytesIO(raw)).get_fields()
    signatures = [field["/V"] for field in fields.values() if field.get("/FT") == "/Sig"]
    assert len(signatures) == 1
    sig = signatures[0]
    assert sig["/SubFilter"] == "/adbe.pkcs7.detached"
    a, b, c, d = sig["/ByteRange"]
    assert a == 0 and 0 < b < c < c+d <= len(raw) and (c+d == len(raw)) == whole
    assert raw[b:b+1] == b"<" and raw[c-1:c] == b">"
    padded = bytes.fromhex(raw[b+1:c-1].decode("ascii"))
    assert padded[0] == 0x30
    first = padded[1]
    count = first & 127 if first >= 128 else 0
    size = 2 + count + (int.from_bytes(padded[2:2+count], "big") if count else first)
    assert size <= len(padded) and not any(padded[size:])
    cms = temp / "signature.der"
    content = temp / "content.bin"
    cms.write_bytes(padded[:size])
    content.write_bytes(raw[:b] + raw[c:c+d])
    result = subprocess.run(["openssl","cms","-verify","-binary","-inform","DER","-in",str(cms),
                             "-content",str(content),"-noverify","-out",str(temp/"decoded.bin")],capture_output=True)
    assert (result.returncode == 0) == intact, result.stderr
    print(f"{path.name}: OpenSSL integrity={intact}, full file covered={whole}")


def check(proof):
    with tempfile.TemporaryDirectory(dir=proof) as scratch:
        t = Path(scratch)
        for name, intact, whole in [("signed",True,True), ("altered",False,True), ("later-revision",True,False)]:
            check_signature(proof/(name+".pdf"), t, intact, whole)
        before, after = (PdfReader(proof/f) for f in ["unsigned-filled.pdf", "signed.pdf"])
        before_fields, after_fields = before.get_fields(), after.get_fields()
        assert set(before_fields) < set(after_fields) and len(after_fields) == len(before_fields)+1
        assert all(f.get("/V") == after_fields[k].get("/V") for k,f in before_fields.items()), "existing form value changed"
        assert after_fields["recipient"]["/V"] == "M8b Proof Recipient"
        assert PdfReader(proof/"original.pdf").get_fields()["recipient"]["/V"] == "Initial recipient"
        assert len(before.pages) == len(after.pages) == 2
        for i in range(len(before.pages)):
            page = str(i+1)
            assert before.pages[i].extract_text() == after.pages[i].extract_text()
            sizes = []
            for f in ["unsigned-filled", "signed"]:
                dest = t/f
                subprocess.run(["pdftoppm","-f",page,"-l",page,"-singlefile","-r","96","-png",
                                str(proof/(f+".pdf")),str(dest)],check=True,capture_output=True)
                with Image.open(dest.with_suffix(".png")) as img:
                    sizes.append((img.size,img.convert("RGB").tobytes()))
            assert sizes[0] == sizes[1], f"page {page} raster differs"
            print(f"page {page}: {sizes[0][0]}, text and all RGB pixels unchanged")
        print(f"{len(before_fields)} original form fields retained; unsaved recipient included; original unchanged")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("proof", type=Path)
    check(parser.parse_args().proof)
