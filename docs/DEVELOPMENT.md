# 在 Windows 上构建 RustReader

只想阅读文档？请看[便携版使用指南](PORTABLE.md)。以下命令在源码根目录的 **PowerShell 7** 中运行。

## 准备环境

- Windows 10 / 11 x64，支持 wgpu 的显卡驱动。
- Visual Studio 或 Build Tools 的「使用 C++ 的桌面开发」工作负载，含 MSVC x64、Windows SDK 和 `rc.exe`。构建离线 OCR 另需 Visual Studio 2022 或 2026 的 C++ 工具及配套 CMake。
- Windows .NET Framework 4.x 的 64 位 C# 编译器。若构建打印或证书组件失败，先检查 `%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319\csc.exe`。
- rustup 和 Windows `tar.exe`。[工具链配置](../rust-toolchain.toml)选择 Rust stable 的 `x86_64-pc-windows-msvc` 工具链，含 rustfmt 和 Clippy。项目使用 Rust 2024，最低 Rust 版本见 [Cargo.toml](../Cargo.toml)。

## 第一次运行

```powershell
$env:RUSTREADER_STATE_DIR = Join-Path $PWD '.cache/dev-state'
cargo fetch --locked --target x86_64-pc-windows-msvc
pwsh -File scripts/setup-pdfium.ps1
pwsh -File scripts/cargo-local.ps1 run --locked --example check_pdfium
pwsh -File scripts/cargo-local.ps1 run --locked
```

第一行将当前终端启动的程序与日常阅读记录隔离。窗口打开后，按 **Ctrl+O** 或拖入文件；也可以在最后一条命令后加 `--` 和一个或多个文件路径。直接打开文件不需要先建书库。

首次准备依赖需要联网。[PDFium 脚本](../scripts/setup-pdfium.ps1)下载并解压指定的 [Windows x64 非 V8 构建](../native/pdfium/README.md)。`check_pdfium` 在独立进程中加载 DLL 并创建空文档。只开发 TXT 或 EPUB 时，可以跳过准备和检查 PDFium 的两步。

**找不到运行库？** 调试版读取 `native/pdfium/8125/windows-x64/bin/pdfium.dll` 和 `native/ocr/5.5.2/windows-x64/`。发布版则读取 EXE 同目录的 `pdfium.dll` 和 `ocr/`。单独复制 `target/release/rustreader.exe` 不会带上这些组件。

本地构建通过 [cargo-local.ps1](../scripts/cargo-local.ps1) 转发 Cargo 参数。脚本会先清理本项目 `target/debug` 下超过 72 小时的旧增量缓存和部分旧产物。运行 `pwsh -File scripts/Trim-BuildCache.ps1` 可只预览清单。

## 验证改动

```powershell
cargo fmt --all -- --check
pwsh -File scripts/cargo-local.ps1 clippy --all-targets --locked -- -D warnings
pwsh -File scripts/cargo-local.ps1 test --all-targets --locked
pwsh -File scripts/cargo-local.ps1 build --locked
```

默认测试无需 PDFium。若测试机缺少微软雅黑和宋体，可按 [Windows CI](../.github/workflows/windows.yml) 的做法，将当前终端的 `RUSTREADER_TEST_FORM_FONT` 指向允许嵌入且包含中文字形的字体文件。

修改 PDF 相关逻辑时，先准备 PDFium，再用自动生成的文档检查删页、撤销、拆分和替换：

```powershell
pwsh -File scripts/cargo-local.ps1 test --locked --lib tool_tests -- --include-ignored --test-threads=1
pwsh -File scripts/cargo-local.ps1 run --locked --example m6_parts_smoke
```

提交改动时说明如何复现问题、预期行为和实际运行的检查。涉及窗口交互，检查窄窗口、高 DPI、快捷键和焦点；涉及保存，用测试副本验证另存、外部修改冲突和失败后重试。请勿上传个人文档、阅读记录或带有敏感信息的截图。模块职责与数据保护规则见[技术架构](ARCHITECTURE.md)。

## 构建并验证完整便携包

先完成依赖下载和 PDFium 准备。下列命令会下载[离线 OCR](../native/ocr/README.md) 的源码与中英文模型，在本地构建识别组件，再生成完整 ZIP。

```powershell
pwsh -File scripts/setup-ocr.ps1
pwsh -File scripts/package-windows.ps1 -IncludeOcr
$version = (cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json).packages[0].version
pwsh -File scripts/test-portable.ps1 -Archive "dist/RustReader-$version-windows-x64.zip" -Version $version
```

[验收脚本](../scripts/test-portable.ps1)会重新解压 ZIP，核对 EXE 版本和许可文件，检查 PDFium 加载与中英文 OCR 模型的空白页识别。检查真实识别效果时，请再用自制扫描页生成可搜索副本，重开后搜索并复制文字。

[打包脚本](../scripts/package-windows.ps1)不会覆盖同名成品。重复验证时可用 `-OutputDirectory` 指向新目录；要沿用完整包验收脚本，请保持末级目录名为 `RustReader-<版本>-windows-x64`，并将 `-Archive` 指向该目录旁的同名 ZIP。不传 `-IncludeOcr` 生成 `-basic.zip`，不适用完整包验收。

RustReader 自有代码采用 [GPL-3.0-only](../LICENSE)。分发时保留 `LICENSE` 和第三方声明，向接收者提供该构建对应的源码，包括锁文件、[epaint 补丁](../vendor/epaint/RUSTREADER.md)和构建脚本。不要用持续变化的分支代替版本对应的源码。

更新 Rust 依赖后，运行 `pwsh -File scripts/Get-RustLicenses.ps1` 检查 Windows x64 的离线许可清单。若 crate 未收录许可正文或另需署名，请核对该版本的上游材料并更新[补充许可清单](../licenses/rust/sources.json)。

## GitHub 发布

向 `main` 推送或提交合并请求时，[Windows 工作流](../.github/workflows/windows.yml)会执行检查。新仓库首次推送不自动发布。准备好首个正式包后，由维护者在 Actions 里选中 `main` 并手动运行该工作流。此后，推送到 `main` 的版本高于现有正式版时，工作流会自动构建并验收完整包。

发布页的项目源码链接指向构建该版本的提交。发布前确认文件来自可公开的构建环境；本地编译器可能把开发机路径写入可执行文件。
