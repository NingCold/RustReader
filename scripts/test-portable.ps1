# Validate a freshly extracted, complete Windows x64 ZIP, not the staging tree.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][string]$Version
)
$ErrorActionPreference = 'Stop'
$stem = "RustReader-$Version-windows-x64"
$zip = Get-Item -LiteralPath $Archive
if ($zip.Name -cne "$stem.zip") { throw "预期完整包：$stem.zip" }
$root = Split-Path -Parent $PSScriptRoot
$proof = Join-Path $root ".cache/portable-$([guid]::NewGuid())"
Expand-Archive -LiteralPath $zip.FullName -DestinationPath $proof
$package = Join-Path $proof $stem
Write-Output "解压验收：$package"
if ((Get-Item -LiteralPath "$package/rustreader.exe").VersionInfo.ProductVersion -cne $Version) {
    throw '解压后的 EXE 与发布版本不一致。'
}
foreach ($file in @(
    'LICENSE', '使用说明.md', 'licenses/DEPENDENCIES.md', 'licenses/PDFium-LICENSE.txt',
    'licenses/ReportLab-4.4.9.txt', 'ocr/licenses/COMPONENTS.md',
    'ocr/licenses/Tesseract-5.5.2.txt', 'ocr/licenses/Leptonica-1.86.0.txt',
    'ocr/licenses/tessdata-fast-4.1.0.txt'
)) {
    if (!(Test-Path -LiteralPath "$package/$file" -PathType Leaf)) { throw "缺少：$file" }
}
if ([IO.File]::ReadAllText("$package/LICENSE") -cne [IO.File]::ReadAllText("$root/LICENSE")) {
    throw '便携包中的 LICENSE 与项目许可证不一致。'
}
foreach ($file in '使用说明.md', 'licenses/DEPENDENCIES.md') {
    if (!(Select-String -LiteralPath "$package/$file" -Pattern 'GPL-3.0-only' -SimpleMatch -CaseSensitive -Quiet)) {
        throw "$file 未注明项目许可证 GPL-3.0-only。"
    }
}
foreach ($name in @(
    'abseil.txt', 'agg23.txt', 'dragonbox-Apache2-LLVM.txt', 'dragonbox-Boost.txt',
    'fast_float.txt', 'freetype.txt', 'harfbuzz.txt', 'highway.txt', 'icu.txt', 'lcms.txt',
    'libjpeg_turbo.ijg', 'libjpeg_turbo.md', 'libopenjpeg.txt', 'libpng.txt', 'llvm-libc.txt',
    'pdfium.txt', 'simdutf.txt', 'zlib.txt'
)) {
    if (!(Get-Item -LiteralPath "$package/licenses/PDFium-third-party/$name").Length) {
        throw "PDFium 8125 第三方声明为空：$name"
    }
}
foreach ($entry in (& "$PSScriptRoot/Get-RustLicenses.ps1" -SupplementsOnly)) {
    foreach ($file in $entry.Files) {
        $path = "$package/licenses/$($entry.Key)/$($file.Name)"
        if (!$file.Length -or [IO.File]::ReadAllText($path) -cne [IO.File]::ReadAllText($file.FullName)) {
            throw "解压后依赖许可与源码不符：$path"
        }
    }
}
foreach ($name in 'Hack-Regular.txt', 'UFL.txt', 'OFL.txt', 'emoji-icon-font-mit-license.txt', 'egui-icons.txt') {
    if (!(Test-Path -Path "$package/licenses/epaint_default_fonts-*/$name" -PathType Leaf)) {
        throw "缺少字体许可：$name"
    }
}
& "$package/Check-Health.ps1"

# zh requires both models. A blank grayscale page must yield only the RRW1 header.
$start = [Diagnostics.ProcessStartInfo]::new("$package/ocr/RustReader.Ocr.exe", 'zh')
$start.WorkingDirectory = "$package/ocr"
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
$start.RedirectStandardOutput = $true
$ocr = [Diagnostics.Process]::Start($start)
try {
    $inputStream = [IO.BinaryWriter]::new($ocr.StandardInput.BaseStream)
    $inputStream.Write([uint32]500)
    $inputStream.Write([uint32]900)
    $page = [byte[]]::new(500 * 900)
    [Array]::Fill[byte]($page, 255)
    $inputStream.Write($page)
    $inputStream.Dispose()
    if (!$ocr.WaitForExit(30000)) { $ocr.Kill(); throw 'OCR 检查超时。' }
    if ($ocr.ExitCode -ne 0 -or $ocr.StandardOutput.ReadToEnd() -cne 'RRW1') {
        throw "OCR 检查失败（退出码 $($ocr.ExitCode)）。"
    }
} finally {
    $ocr.Dispose()
}
Write-Output "RustReader $Version：中英文 OCR 模型加载与空白页识别通过。"
