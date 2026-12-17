"""Exercise the deployed executable with local, synthetic, known-position pixels."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
from PIL import Image, ImageDraw, ImageFont


def recognize(exe, cwd, image, lang):
    data = struct.pack("<II", *image.size) + image.tobytes()
    reply = subprocess.run([exe, lang], input=data, cwd=cwd, capture_output=True, timeout=30)
    if reply.returncode:
        return reply.returncode, []
    assert reply.stdout[:4] == b"RRW1"
    data = reply.stdout[4:]
    rows = []
    while data:
        line, l, t, r, b, n = struct.unpack_from("<6I", data)
        rows.append((line, data[24:24+n].decode(), [l, t, r, b]))
        assert n and l < r <= image.width and t < b <= image.height
        data = data[24+n:]
    return 0, rows


def edits(a, b):
    row = list(range(len(b)+1))
    for i, x in enumerate(a, 1):
        new = [i]
        for j, y in enumerate(b, 1):
            new.append(min(new[-1]+1, row[j]+1, row[j-1]+(x != y)))
        row = new
    return row[-1]


def main(engine, proof):
    engine = engine.resolve(); exe = engine / "RustReader.Ocr.exe"
    proof.mkdir(parents=True, exist_ok=False)
    fonts = Path(os.environ["SystemRoot"]) / "Fonts"
    cases = [
        ("mixed", "zh", "msyh.ttc", ["春天来了，花园里百花盛开。", "April 2026 brings fresh flowers"]),
        ("english", "en", "arial.ttf", ["Field Guide", "Spring birds return home"]),
    ]
    result = {}
    for name, lang, face, lines in cases:
        img = Image.new("L", (1040, 320), 255); draw = ImageDraw.Draw(img)
        font = ImageFont.truetype(str(fonts / face), 46)
        for i, line in enumerate(lines):
            draw.text((52, 37 + 104*i), line, font=font, fill=0)
        img.save(proof / f"{name}.png")
        code, words = recognize(exe, engine, img, lang)
        assert code == 0 and {w[0] for w in words} == {0, 1}
        for idx, expected in enumerate(lines):
            row = [w for w in words if w[0] == idx]
            actual = "".join(w[1] for w in row)
            errors = edits(expected.replace(" ", ""), actual)
            assert errors <= (1 if not expected.isascii() else 0), (name, expected, actual)
            assert all(img.crop(w[2]).getextrema()[0] < 128 for w in row)
            assert all(37 + 104*idx-8 <= w[2][1] < w[2][3] <= 37+104*idx+75 for w in row)
            if expected.isascii():
                # The first word has a known ink box independent of OCR.
                ref = draw.textbbox((52, 37+104*idx), expected.split()[0], font=font)
                assert max(abs(a-b) for a,b in zip(ref, row[0][2])) <= 8, (ref, row[0])
            result[f"{name}-{idx}"] = {"expected": expected, "actual_without_spaces": actual, "edits":errors, "words":row}
    assert recognize(exe, engine, Image.new("L", (500, 900), 255), "zh") == (0, [])
    assert recognize(exe, engine, img, "fr")[0] == 2
    assert recognize(exe, proof, img, "zh")[0] == 3
    assert recognize(exe, engine, img.transpose(Image.Transpose.ROTATE_90), "en")[0] == 6
    result["controls"] = ["blank", "unknown language rejected", "missing model rejected", "detected vertical line rejected"]
    (proof / "results.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print("PASS: English / mixed Chinese and English, text order, word bounds, blank and refusal controls.")


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("engine", type=Path)
    p.add_argument("new_proof_directory", type=Path)
    args = p.parse_args()
    main(args.engine, args.new_proof_directory)
