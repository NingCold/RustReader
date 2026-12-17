# Windows x64 离线文字识别

运行 `scripts/setup-ocr.ps1` 准备便携组件，需要带 C++ x64 工具和 CMake 的 Visual Studio 2022 或 2026。首次准备会从上游下载源码和模型；编译缓存留在项目的 `.cache/ocr/`，不安装任何系统组件。

打包时原样复制 `native/ocr/5.5.2/windows-x64/` 到程序旁的 `ocr/`。目录中包含静态链接的 `RustReader.Ocr.exe`、`tessdata/eng.traineddata`、`tessdata/chi_sim.traineddata` 和许可证。识别只读取该目录的模型，通过匿名管道接收单页灰度像素，不访问网络或临时图像文件。

| 组件 | 固定版本 | 随包许可 |
| --- | --- | --- |
| [Tesseract](https://github.com/tesseract-ocr/tesseract/tree/5.5.2) | 5.5.2 | Tesseract-5.5.2.txt（Apache-2.0） |
| [Leptonica](https://github.com/DanBloomberg/leptonica/tree/1.86.0) | 1.86.0 | Leptonica-1.86.0.txt（BSD-2-Clause） |
| [Tesseract 快速模型](https://github.com/tesseract-ocr/tessdata_fast/tree/4.1.0) | 4.1.0，英语与简体中文 | tessdata-fast-4.1.0.txt（Apache-2.0） |

引擎使用 LSTM 模型。中文模式同时加载英文；英文模式不猜测中文。按原始像素返回词框、行号和阅读顺序，适合横排印刷体。对于引擎检测出的竖排、旋转或明显倾斜，本阶段停止而不写入错位的文字层。
