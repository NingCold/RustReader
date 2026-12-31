<h1 align="center">
  <img src="assets/rustreader.png" width="64" height="64" alt=""><br>
  RustReader
</h1>

<p align="center">
  <strong>在同一个窗口读 PDF、EPUB 和 TXT。</strong><br>
  为 Windows 设计的本地阅读器。拖入文件就能读，无需账号，也不用先导入书库。
</p>

<p align="center">
  <strong><a href="https://github.com/NingCold/RustReader/releases/download/v1.2.1/RustReader-1.2.1-windows-x64.zip">下载 Windows x64 便携版（v1.2.1）</a></strong>
  · <a href="https://github.com/NingCold/RustReader/releases/latest">最新发布</a>
  · <a href="docs/PORTABLE.md">使用指南</a>
  · <a href="docs/DEVELOPMENT.md">从源码构建</a>
</p>

![在三个标签间切换 PDF、TXT 和 EPUB，左侧是章节目录，正文保留插图和脚注](docs/images/v110-epub.png)

## 开始阅读

适用于 **Windows 10 / 11 x64**，无需安装 Rust。完整解压 ZIP，运行 `rustreader.exe`。请把 `pdfium.dll` 和 `ocr/` 留在程序旁，分别用于 PDF 阅读和离线文字识别。

拖入文件或从资源管理器用 RustReader 打开另一份文档，默认会在已有窗口增加标签。想并排对照两本书，选 **菜单 → 新建窗口**。各窗口共享阅读记录，按 **Alt+Home** 就能回去接着读。

## PDF 保留原版，电子书自由排版

| 格式 | 阅读体验 |
| --- | --- |
| **PDF** | 保留论文和教材的原始版面。按目录、缩略图或书页编号跳转，连续滚动或双页对照。 |
| **EPUB** | 跟着章节读图文，点开脚注后按 **Alt+←** 回到原句。支持无 DRM 的可重排 EPUB。 |
| **TXT** | 自动识别 UTF-8、GB18030 和 Big5，按卷、章、节生成目录。漏掉的章节可以手动补上。 |

读 EPUB 和 TXT 时，可以分别调整字体、字号、行距、行宽和纸色。**即使换了字号，书签和笔记仍指向原文。** 阅读时底部工具栏自动隐藏，也可以用图钉固定。

## 凭封面找书，按进度整理

![收藏书架，PDF 首页、EPUB 封面与按书名排版的 TXT 并排显示](docs/images/v120-favorites.png)

- **收藏**：点星标把书放上书架。没有封面时，用书名排版。选择「自定义」就能拖动排书。
- **书库**：只收录你选定的文件夹。按未读、在读、已读浏览，或用分类、作者和格式筛选，多选后一起整理。[查看书库界面](docs/images/v120-library.png)
- **笔记**：跨书搜索自己的想法和原文摘录，点一下回到对应的 PDF 页面或电子书原句。

文件改名或移走后，可从「… → 重新定位…」选择原件。核对通过后，进度、书签和笔记会跟着书一起回来。

## 在扫描版教材里搜一句话

选择 **菜单 → 识别扫描文字（OCR）**，另存一份可搜索的 PDF，就能用 **Ctrl+F** 查词、选中文字并复制。完整便携包内置简体中文和英文模型，识别在本机完成。

打开底部的 **PDF 工具**，可以高亮批注、重排页面、填写表单和签名。还可以[合并多份 PDF](docs/PORTABLE.md#创建或合并-pdf)，或[导出为可编辑的 Word 文档](docs/PORTABLE.md#打印和导出)。复杂版面需要原样保留时，建议交付 PDF。

## 个人笔记留在本机

阅读进度、书签和个人笔记保存在 Windows 用户目录，不会随文件发给别人。需要让对方看到评论时，请使用 **PDF 批注** 并保存副本。TXT 和 EPUB 原件始终只读。

升级或换电脑前，请先[备份阅读记录](docs/PORTABLE.md#排查和恢复)。便携版免安装，复制程序目录不会带走个人设置和笔记。

---

[使用指南](docs/PORTABLE.md) · [开发与构建](docs/DEVELOPMENT.md) · [技术架构](docs/ARCHITECTURE.md) · [PDFium](native/pdfium/README.md) · [离线 OCR](native/ocr/README.md)

## 许可证

RustReader 自有代码采用 [GNU 通用公共许可证第 3 版（GPL-3.0-only）](LICENSE)。你可以使用、修改和再分发。分发修改版时须沿用该许可证；分发可执行程序时须按许可条款向接收者提供对应源码。

第三方组件保留各自的许可，声明见便携包内的 `licenses/` 和 `ocr/licenses/`。
