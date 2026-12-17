# Rust 依赖的补充许可

通常直接使用 Cargo 下载的 crate 中的许可文件。[sources.json](sources.json) 只列出还需补充的包：`packages` 固定包名和版本，`upstream` 指向核对过的上游代码，`files` 是相对 RustReader 源码根目录的路径。打包时这些文件会和 crate 自带的声明一起复制到 `licenses/包名-版本/`。

## 文本来源

- **AccessKit**：取上游根目录的 `AUTHORS`、`LICENSE-APACHE`、`LICENSE-MIT`、`LICENSE.chromium`。两份 `NOTICE*.txt` 汇总自各包源码头。前三个包包括源自 Chromium 的代码，`accesskit` 还引用 kurbo；`accesskit_winit` 只声明 Apache-2.0。
- **egui 0.37.0**：各包清单引用仓库根目录的两份许可，与 [vendor/epaint](../../vendor/epaint/) 中的同名文件一致。除 `eframe` 和 `egui_system_font_provider` 外，crate 记录的提交 `7c0b40402271e8d40cda69f87cf3c2617c2e4382` 在上游无法读取；改用 [0.37.0 标签](https://github.com/emilk/egui/tree/841a328ba2dd8f6996beb7189ebb7fc00e668a2a) 核对，这六个包的原始 Cargo 清单及 Rust 源码与标签一致。字体另附各自的声明。
- **alloc-stdlib、clipboard-win、profiling**：分别取清单所列上游根目录的 `LICENSE` 或 `LICENSE-*`。clipboard-win 的 BSL-1.0 是 Boost Software License。
- **app_units、dwrote、webrender_api、wr_glyph_rasterizer**：源码头指定 MPL-2.0，使用 [Mozilla 正文](https://www.mozilla.org/media/MPL/2.0/index.815ca599c9df.txt)，与两份 WebRender 根许可仅排版不同。后者的仓库来自 [对应提交的包清单](https://github.com/servo/webrender/blob/d399b904fdce7bab553fb6514204790155a7fb07/wr_glyph_rasterizer/Cargo.toml)。包内 `DEPENDENCIES.md` 为每个 MPL-2.0 依赖提供锁定版本的源码包链接。
- **gl_generator、khronos_api、spirv**：三个上游根目录的 `LICENSE` 都与 [Apache-2.0 正文](https://www.apache.org/licenses/LICENSE-2.0.txt) 一致。`pdfium-render` 自带的 [LICENSE.md](https://github.com/ajrcarey/pdfium-render/blob/06952ffbca7d7c9336ac7f0313e84fa259712df6/LICENSE.md) 仅列选项，保留原文件并按其 Apache-2.0 选项附同一正文。
- **图形接口数据**：`gl/NOTICE.txt` 汇总自 gl-rs 源码头和 [OpenGL 注册表](https://github.com/KhronosGroup/OpenGL-Registry/blob/85d924a5165e7206f4c73c8c10307658dc2bbe10/xml/wgl.xml)。其余两份声明来自 [EGL XML 文件头](https://github.com/KhronosGroup/EGL-Registry/blob/b6b558e7042d67fc7543383bb0e13a075f21d8ab/api/egl.xml) 和 [ANGLE LICENSE](https://github.com/google/angle/blob/7403dd2cd3764fe96660fe09892e764e9ae1dbca/LICENSE)。`spirv/LICENSE.grammar` 保留 rspirv 固定的 [SPIRV-Headers](https://github.com/KhronosGroup/SPIRV-Headers/tree/04f10f650d514df88b76d25e83db360142c7b174) 中 `include/spirv/unified1/spirv.core.grammar.json` 的声明和根许可适用于该文件的第一节。

## 依赖更新

准备好锁定的 Windows 依赖后，在项目根目录运行以下只读检查，不编译或联网：

```powershell
./scripts/Get-RustLicenses.ps1 | Select-Object Key, @{Name='Files'; Expression={$_.Files.Name -join ', '}}
```

缺少许可或补充条目与版本不符时，按新版 crate 的 `.cargo_vcs_info.json` 核对仓库、源码头和附属数据，更新文本与映射。脚本检查文件是否齐备，不判断许可证条款。
