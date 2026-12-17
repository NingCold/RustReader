"""Self-contained, original Windows acceptance samples for M10–12."""

from math import sin
from pathlib import Path
from struct import pack
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED
from zlib import compress, crc32

ROOT = Path(__file__).resolve().parents[1] / ".cache" / "multi"
BOOKS = ROOT / "fixtures"
INVALID = ROOT / "negative"


def landscape(w, h):
    """Draw the same estuary at two aspect ratios for cover and illustration."""
    def chunk(tag, body):
        return pack(">I", len(body)) + tag + body + pack(">I", crc32(tag + body))

    pixels = bytearray()
    for j in range(h):
        pixels.append(0)
        y = j / h
        for i in range(w):
            x = i / w
            if y > 0.58:
                color = (55, 108, 138) if j % 11 < 9 else (108, 155, 166)
                if abs(x - 0.62) < 0.025 + 0.036 * sin(j * 1.31) and j % 5 < 3:
                    color = (252, 206, 138)
                if y > 0.85 + 0.16 * sin(x * 4 - 0.74):
                    color = (19, 58, 82)
            elif y > 0.50 + 0.06 * sin(x * 10 - 3) + 0.02 * sin(x * 26):
                color = (44, 86, 118)
            elif y > 0.40 + 0.07 * sin(x * 9 - 4.4) + 0.03 * sin(x * 22):
                color = (107, 154, 166)
            elif (x - 0.62) ** 2 + ((y - 0.32) * h / w) ** 2 < 0.011:
                color = (255, 238, 191)
            else:
                color = (int(99 + 273 * y), int(157 + 93 * y), int(190 - 62 * y))
            pixels.extend(color)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", compress(pixels, 9)) + chunk(b"IEND", b""))


def page(title, body):
    return f"""<!DOCTYPE html>
    <html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="zh">
    <head><title>{title}</title></head><body>{body}</body></html>"""


def epub(path, cover, river, extra="", missing=False):
    opf = f"""<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
    <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:rustreader:estuary</dc:identifier>
    <dc:title>潮汐图志</dc:title><dc:creator>许川</dc:creator><dc:language>zh</dc:language>
    <dc:subject>自然</dc:subject><dc:subject>随笔</dc:subject>{extra}
    <meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata>
    <manifest>
    <item id="b" href="text/dusk.xhtml" media-type="application/xhtml+xml"/>
    <item id="a" href="text/dawn.xhtml" media-type="application/xhtml+xml"/>
    <item id="n" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c" href="images/cover.png" media-type="image/png" properties="cover-image"/>
    <item id="r" href="images/river%20view.png" media-type="image/png"/>
    </manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"""
    nav = page("目录", """
        <nav epub:type="toc"><ol>
        <li><a href="text/dawn.xhtml">第一章　晨渡</a>
        <ol><li><a href="text/dawn.xhtml#bank">风从岸上来</a></li></ol></li>
        <li><a href="text/dusk.xhtml#landing">第二章　归帆</a>
        <ol><li><a href="text/dusk.xhtml#note">潮间带小注</a></li></ol></li>
        </ol></nav>""")
    dawn = page("晨渡", """
        <h1>第一章　晨渡</h1>
        <p>天刚亮，<strong>渡船</strong>便离开了栈桥。岸上的钟敲到第五下，最后一缆水草松开船尾，整座小镇慢慢退到雾里。</p>
        <p>潮间带<a epub:type="noteref" id="ref" href="dusk.xhtml#note">〔注一〕</a>是一条每天消失两次的路。今天，<em>潮水有信</em>，我们沿着水鸟留下的脚印向北走。</p>
        <img src="../images/river%20view.png" alt="江口的日出"/>
        <h2 id="bank">风从岸上来</h2>
        <p>等一苇芦花开到尽头，风便把种子送到新的沙洲。那里，不久也会有自己的春天。</p>
        <p><a href="dusk.xhtml#landing">下一章　归帆 →</a></p>""")
    dusk = page("归帆", """
        <h1 id="landing">第二章　归帆</h1>
        <p>没有钟声，归来的船比清晨安静得多。船头的木箱里搁着一封未寄出的信，封口压着一片芦叶。</p>
        <p>我在信的末尾又写了一遍：<strong>潮水有信</strong>。这是第二章的归航记号。</p>
        <p>堤岸上，夜色正一寸寸没过石阶。有人提灯沿着小路回家，光在水里碎成细小的金屑。</p>
        <aside epub:type="footnote" id="note"><h2>潮间带小注</h2>
        <p>〔注一〕潮间带是高潮线和低潮线之间的地带。<a href="dawn.xhtml#ref">返回晨渡 ↩</a></p></aside>""")
    with ZipFile(path, "w", compression=ZIP_DEFLATED) as book:
        book.writestr("mimetype", "application/epub+zip", compress_type=ZIP_STORED)
        book.writestr("META-INF/container.xml", """
        <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
        <rootfiles><rootfile full-path="Book/package.opf" media-type="application/oebps-package+xml"/></rootfiles>
        </container>""")
        for name, data in (("package.opf", opf), ("nav.xhtml", nav),
                           ("text/dawn.xhtml", dawn), ("text/dusk.xhtml", dusk),
                           ("images/cover.png", cover)):
            book.writestr("Book/" + name, data)
        if not missing:
            book.writestr("Book/images/river view.png", river)


def long_text():
    titles = ["一封没有邮戳的信", "逆水而行", "水尺", "守灯人", "风向", "雨后", "最后一班船", "回信"]
    body = [
        "一封信从门缝底下滑进来，正好停在我的鞋尖上。信封是旧式的，白纸泛黄，右上角留着一块空白。",
        "信里只写了一句话：“等潮水退到第三层石阶，就到旧码头来。”",
        "我把信纸贴近窗子，想看清落款处淡得几乎看不见的铅笔字。河上的雾刚散，小船沿着桥影驶过，桨声一下一下，像是有人在轻轻敲门。",
        "在这座镇上，石阶就是大家的钟。清晨看它露出几层，就知道今天在哪里洗菜，哪条路能走，邮船又会在什么时候靠岸。",
        "潮水有信，来去有时。",
        "窗台上放着父亲的航海日志。翻到一页折角的纸，上面写着 05:42，East Channel。字迹有些歪，墨水依旧是蓝的。",
        "我在页边描出岛的轮廓。多年以前，父亲就是从这里出发的。他在船舷上敲了两下，向我挥手，转身走进了光里。",
    ]
    for i in range(1, 81):
        yield f"第{i}章　{titles[(i - 1) % len(titles)]}"
        for j in range(12):
            if i == 17 and j == 6:
                yield "第十七章的航标：一只白鹭飞过旧渡口。"
            yield from body
            if i == 17 and j == 6:
                yield "这一页的背面，夹着一张蓝色车票。"


if __name__ == "__main__":
    for folder in (BOOKS / "南岸", BOOKS / "北岸", INVALID):
        folder.mkdir(exist_ok=True, parents=True)
    (BOOKS / "潮汐来信.txt").write_text("\n".join(long_text()), encoding="utf-8")
    (BOOKS / "南岸" / "渡口来信.txt").write_text(
        "第一章　南岸\n" + "简体中文。小船沿着潮水的方向驶向远方，鱼群跟着它游过码头。" * 10,
        encoding="gb18030")
    (BOOKS / "北岸" / "渡口来信.txt").write_text(
        "第一章　北岸\n" + "繁體中文。黃昏時分，燈塔的光穿過海霧，照亮了遠處的帆船。" * 10,
        encoding="big5")
    (BOOKS / "漫长的夏天.txt").write_text(
        "“一场雨，落了整整一个夏天。”他写下这句话，收起笔，朝窗外望去。A summer rain. " * 400,
        encoding="utf-8")
    cover, river = landscape(320, 440), landscape(800, 240)
    epub(BOOKS / "潮汐图志.epub", cover, river)
    epub(INVALID / "缺图.epub", cover, river, missing=True)
    epub(INVALID / "固定版式.epub", cover, river, '<meta property="rendition:layout">pre-paginated</meta>')
    (INVALID / "损坏.epub").write_bytes(b"invalid fixture")
