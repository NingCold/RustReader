# RustReader 的 epaint 补丁

本目录基于 [epaint 0.37.0 的 crates.io 源码包](https://crates.io/crates/epaint/0.37.0)。保留原包的源码、构建清单、测试依赖锁和基准；`LICENSE-APACHE` 和 `LICENSE-MIT` 来自 [egui 0.37.0 标签](https://github.com/emilk/egui/tree/0.37.0)，只适用于第三方代码。根项目通过 Cargo 的 `[patch.crates-io]` 选择此副本。

上游 `GlyphRasterizer` 处理尚未排版的单个字素。此处改在整段文字已经排版、字体和字形 ID 已选定、字形图集发生缓存未命中时调用 `FontData.shaped_rasterizer`，只替换该字形的像素。接口接受字形 ID、物理字号和横向子像素相位；返回空值、彩色字形或非默认变体坐标时仍用原绘制器。`FontData.use_family_baseline` 可让选定的后备字面共用主字面的基线，常规文本和省略号使用同一规则。两个选项默认关闭。

平台代码、字体发现和 DirectWrite 不属于这个补丁。更新 egui 时先检查上游是否已提供等价接口；如果仍需保留，移植 `src/text/` 下有关 `ShapedGlyphRasterizer` 和 `use_family_baseline` 的改动。用以下命令运行本地库测试，再按项目的界面字体流程验收：

```powershell
cargo test --locked --manifest-path vendor/epaint/Cargo.toml --target-dir target --features default_fonts --lib
```
