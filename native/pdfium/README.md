# PDFium 本地运行库

- Rust 封装：`pdfium-render = 0.9.5`，禁用默认 feature，仅启用 `pdfium_8125`。
- 二进制：PDFium `chromium/8125`，Windows x64，非 V8 构建。
- 下载与解包：在项目根目录执行 `pwsh -File scripts/setup-pdfium.ps1`。
- 验证：`pwsh -File scripts/cargo-local.ps1 run --locked --example check_pdfium`。
- 文件位置：`8125/windows-x64/bin/pdfium.dll`，下载包及解包目录均不入 Git。

脚本从 [bblanchon/pdfium-binaries 的固定 Release](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium/8125) 下载 `pdfium-win-x64.tgz`，对应[上游源码分支](https://pdfium.googlesource.com/pdfium/+/refs/heads/chromium/8125/)。

不从系统 PATH 或当前工作目录静默加载同名 DLL，不使用 `latest` 下载地址。
升级时一起修改 Cargo feature、固定下载版本、检查示例路径和本文，并重做兼容验证。

## 随包声明

分发 DLL 时，保留下载包的 `LICENSE` 和整个 `licenses/` 目录。便携包将前者放在 `licenses/PDFium-LICENSE.txt`，后者放在 `licenses/PDFium-third-party/`。PDFium 自身的许可见其中的 `pdfium.txt`。同时保留使用说明中对 Independent JPEG Group 和 FreeType Team 的致谢。

PDF 原文编辑使用的[标准字体宽度表](../../src/pdf/editing/original_text/core_widths.rs)来自 [ReportLab 4.4.9](https://pypi.org/project/reportlab/4.4.9/)，不是 PDFium 的一部分。其[许可声明](../../licenses/ReportLab-4.4.9.txt)随源码和便携包一起提供。
