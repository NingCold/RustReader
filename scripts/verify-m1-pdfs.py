"""Independent pypdf structure/text checks and Poppler render verification.

Run after generate-m1-fixtures.py and m1_probe compat. Negative structural
findings are kept in the report, not silently converted into passing checks.
"""
import argparse
import json
import re
import subprocess
from pathlib import Path
from pypdf import PdfReader
from PIL import Image


def compact(text):
    return re.sub(r"\s+", "", text or "")


def inventory(reader):
    page_ids = {page.indirect_reference.idnum: index for index, page in enumerate(reader.pages)}
    outline = []
    def walk(items):
        for item in items:
            if isinstance(item, list):
                walk(item)
            else:
                outline.append({"title": item.title, "page": reader.get_destination_page_number(item)})
    walk(reader.outline)
    links = []
    annotations = []
    for index, page in enumerate(reader.pages):
        page_annotations = []
        for ref in page.get("/Annots", []):
            annotation = ref.get_object()
            subtype = str(annotation.get("/Subtype"))
            page_annotations.append({"type": subtype, "contents": str(annotation.get("/Contents", "")), "quad_points": list(annotation.get("/QuadPoints", [])), "rect": list(annotation.get("/Rect", [])), "appearance": "/AP" in annotation, "color":list(annotation.get("/C", [])), "opacity":float(annotation.get("/CA",1))})
            if subtype == "/Link":
                destination = annotation.get("/Dest") or annotation.get("/A", {}).get("/D")
                target = None
                if isinstance(destination, list) and destination:
                    target = page_ids.get(getattr(destination[0], "idnum", None))
                links.append({"from": index, "target": target})
        annotations.append(page_annotations)
    return {"outline": outline, "links": links, "annotations": annotations,
            "attachments": sorted(reader.attachments),
            "title": str(reader.metadata.title or "")}


def verify(root, compat=None):
    compat = compat or root / "compat"
    source = PdfReader(root / "input/中文兼容样本.pdf", strict=True)
    source_inventory = inventory(source)
    assert source_inventory["links"] == [{"from": 0, "target": 1}], "invalid baseline link"
    assert all(item["page"] is not None for item in source_inventory["outline"]), "invalid baseline outline"
    source_text = [compact(page.extract_text()) for page in source.pages]
    source_images = [[(image.image.size,image.image.mode,image.image.tobytes()) for image in page.images] for page in source.pages]
    mappings = {"roundtrip": [0,1,2,3,4,5], "annotated": [0,1,2,3,4,5],
                "edited-annotations": [0,1,2,3,4,5], "rotated": [0,1,2,3,4,5],
                "deleted": [0,2,3,4,5], "reordered": [1,0,2,3,4,5],
                "extracted": [0,1], "inserted": [0,1,1,2,3,4,5]}
    results = {}
    for name, mapping in mappings.items():
        path = compat / f"{name}.pdf"
        reader = PdfReader(path, strict=True)
        assert len(reader.pages) == len(mapping), name
        for index, source_index in enumerate(mapping):
            assert compact(reader.pages[index].extract_text()) == source_text[source_index], (name, index, "text changed")
            assert list(reader.pages[index].cropbox) == list(source.pages[source_index].cropbox), (name, index, "crop changed")
            assert list(reader.pages[index].mediabox) == list(source.pages[source_index].mediabox), (name,index,"media box changed")
            images=[(image.image.size,image.image.mode,image.image.tobytes()) for image in reader.pages[index].images]
            assert images == source_images[source_index], (name,index,"image content changed")
            rotation = (source.pages[source_index].rotation + 90) % 360 if name == "rotated" and index == 0 else source.pages[source_index].rotation
            assert reader.pages[index].rotation == rotation, (name,index,"rotation changed")
        inv = inventory(reader)
        if name == "annotated":
            annotations = inv["annotations"][0]
            comments = {"/Highlight": "RustReader 高亮：中文保存兼容测试", "/Underline": "RustReader 下划线", "/StrikeOut": "RustReader 删除线", "/Text": "RustReader 便签：中文评论，保存后再次读取。"}
            for kind, comment in comments.items():
                assert any(item["type"] == kind and item["contents"] == comment for item in annotations), kind
            assert all(len(item["quad_points"]) == 8 for item in annotations if item["type"] in ["/Highlight", "/Underline", "/StrikeOut"])
        if name == "edited-annotations":
            assert any(item["contents"] == "已有便签已更新：中文内容保留。" for item in inv["annotations"][0])
            highlight = next(ref.get_object() for ref in reader.pages[0]["/Annots"] if ref.get_object()["/Subtype"] == "/Highlight")
            assert all(abs(float(v)-expected/255) < 0.00001 for v,expected in zip(highlight["/C"],[40,160,240]))
            assert abs(float(highlight["/CA"])-128/255) < 0.00001
            appearance = highlight["/AP"]["/N"].get_object()
            graphics = appearance["/Resources"]["/ExtGState"]["/GS"]
            assert graphics["/BM"] == "/Multiply"
            assert abs(float(graphics["/ca"])-128/255) < 0.00001
            assert b"h f" in appearance.get_data(), "missing quad appearance"
        subprocess.run(["pdftoppm", "-f", "1", "-singlefile", "-scale-to", "1200", "-png", str(path), str(compat / f"poppler-{name}")], check=True, capture_output=True)
        with Image.open(compat / f"{name}.ppm") as image:
            image.save(compat / f"pdfium-{name}.png")
        findings = []
        for index, source_index in enumerate(mapping):
            old_annotations = source_inventory["annotations"][source_index]
            current_annotations = inv["annotations"][index]
            for original in old_annotations:
                expected = dict(original)
                if name == "deleted" and expected["type"] == "/Link":
                    assert not any(item["type"] == "/Link" for item in current_annotations), "link to removed page must be removed"
                    continue
                if name == "edited-annotations" and expected["type"] == "/Text" and index == 0:
                    expected["contents"] = "已有便签已更新：中文内容保留。"
                if name == "edited-annotations" and expected["type"] == "/Highlight" and index == 0:
                    expected["color"] = [40/255,160/255,240/255]
                    expected["opacity"] = 128/255
                    match = next(item for item in current_annotations if item["type"] == "/Highlight")
                    for key in ["color","opacity"]:
                        if key == "color":
                            assert len(match[key]) == 3 and all(abs(v-e)<0.00001 for v,e in zip(match[key],expected[key]))
                        else:
                            assert abs(match[key]-expected[key])<0.00001
                        expected[key]=match[key]
                assert expected in current_annotations, (name, index, "existing annotation changed")
        if inv["attachments"] != source_inventory["attachments"]:
            findings.append("document attachments not preserved")
        else:
            for filename in source_inventory["attachments"]:
                assert reader.attachments[filename] == source.attachments[filename], (name, "attachment bytes changed")
        expected_outline_entries = []
        # Keep destinations by page identity, not by a stale numeric page index.
        # In inserted, the original recipient page 2 is at index 2, not its copy at 1.
        inverse = {old:new for new,old in enumerate(mapping)}
        for item in source_inventory["outline"]:
            if item["page"] in inverse:
                expected_outline_entries.append({"title":item["title"],"page":inverse[item["page"]]})
        if inv["outline"] != expected_outline_entries:
            findings.append("document outline identity/target not preserved")
        if any(item["page"] is None for item in inv["outline"]):
            findings.append("outline has dangling target")
        if any(item["target"] is None for item in inv["links"]):
            findings.append("internal link has dangling target")
        expected_links = [] if name == "deleted" else [{"from": 1, "target": 0}] if name == "reordered" else [{"from": 0, "target": 2 if name == "inserted" else 1}]
        if inv["links"] != expected_links:
            findings.append("internal link destination not preserved")
        if reader.metadata != source.metadata:
            findings.append("document metadata not preserved")
        results[name] = {"pages": len(reader.pages), "text_and_crop": "pass", "independent_render": "pass", "inventory": inv, "findings": findings}
    # Bounds from the same coordinate transform must stay on the displayed page.
    inspected_path = root / "chinese/inspection.json"
    inspected = json.loads(inspected_path.read_text(encoding="utf-8"))
    for page in inspected["probes"]:
        for glyph in page["text"]["glyphs"]:
            if glyph["bounds"] and not glyph["character"].isspace():
                assert all(-0.02 <= value <= 1.02 for value in glyph["bounds"]), (page["page"], glyph)
    for ppm in (root / "chinese").glob("*.ppm"):
        with Image.open(ppm) as image:
            image.save(ppm.with_suffix(".png"))
    native = json.loads((compat / "native-results.json").read_text(encoding="utf-8"))
    assert all(item["rendered_pages"] == item["pages"] for item in native["reopen"]), "native must render every output page"
    assert native["page_edits"]["deleted"]["removed_bookmarks"] == 1
    assert native["page_edits"]["deleted"]["removed_links"] == 1
    assert native["page_edits"]["extracted"]["removed_bookmarks"] == 1
    blocked = [key for key, value in native["existing_edit"].items() if str(value).startswith("blocked")]
    passed = not blocked and not any(result["findings"] for result in results.values())
    report = {"source": source_inventory, "candidates": results, "gates": {"passed": passed, "blocked_native_operations": blocked}}
    (root / "independent-results.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    for name, result in results.items():
        print(f"{name}: pages={result['pages']}; text/crop/render pass; findings={result['findings']}")
    print(f"EDITING GATES: {'PASS' if passed else 'FAIL'}; blocked native operations={blocked}")
    return passed


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, default=Path(".cache/m1"))
    parser.add_argument("--compat", type=Path)
    args=parser.parse_args()
    raise SystemExit(0 if verify(args.root,args.compat) else 2)
