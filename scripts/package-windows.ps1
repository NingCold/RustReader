# Build a portable ZIP. Never deletes or replaces earlier deliveries.
[CmdletBinding()]
param([string]$OutputDirectory = '', [switch]$IncludeOcr)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$stage = $null
Push-Location $root
try {
    $json = & cargo metadata --locked --offline --filter-platform x86_64-pc-windows-msvc --format-version 1
    if ($LASTEXITCODE -ne 0) { throw '无法读取依赖清单。' }
    $metadata = $json | ConvertFrom-Json
    $package = $metadata.packages | Where-Object { $_.id -eq $metadata.resolve.root }
    $projectLicense = Join-Path $root 'LICENSE'
    if ($package.license -cne 'GPL-3.0-only' -or !(Test-Path -LiteralPath $projectLicense -PathType Leaf)) {
        throw '打包需要 Cargo.toml 声明 GPL-3.0-only，并在项目根目录提供 LICENSE。'
    }
    $version = $package.version
    if ($version -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
        throw '便携交付版本须在 Cargo.toml 中使用 MAJOR.MINOR.PATCH，不加阶段或修订后缀。'
    }
    $stem = "RustReader-$version-windows-x64"
    if (-not $IncludeOcr) { $stem += '-basic' }
    $keepDirectory = -not [string]::IsNullOrEmpty($OutputDirectory)
    $output = if ($keepDirectory) {
        [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($OutputDirectory, $root))
    } else {
        Join-Path $root "dist/$stem"
    }
    $zip = "$output.zip"
    if ((Test-Path -LiteralPath $output) -or (Test-Path -LiteralPath $zip)) { throw "输出已存在，不覆盖已交付的版本：$output" }
    $runtime = Join-Path $root 'native/pdfium/8125/windows-x64'
    $ocr = Join-Path $root 'native/ocr/5.5.2/windows-x64'
    if ($IncludeOcr) {
        foreach ($asset in @('RustReader.Ocr.exe','tessdata/chi_sim.traineddata','tessdata/eng.traineddata','licenses')) {
            if (-not (Test-Path -LiteralPath (Join-Path $ocr $asset))) { throw "缺少 OCR 组件：$asset。请先运行 scripts/setup-ocr.ps1。" }
        }
    }
    foreach ($required in @('bin/pdfium.dll', 'LICENSE', 'licenses')) {
        if (-not (Test-Path -LiteralPath (Join-Path $runtime $required))) { throw "缺少 PDFium 文件：$required" }
    }
    $rustLicenses = & "$PSScriptRoot/Get-RustLicenses.ps1" -Metadata $metadata
    & "$PSScriptRoot/cargo-local.ps1" build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Release 构建失败。' }
    $exe = Join-Path $metadata.target_directory 'release/rustreader.exe'
    if ((Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -cne $version) {
        throw "可执行文件的产品版本与 Cargo 版本 $version 不一致。"
    }
    $parent = Split-Path -Parent $output
    $stage = (New-Item -ItemType Directory -Path (Join-Path $parent ".rustreader-package-$([guid]::NewGuid())")).FullName
    $payload = Join-Path $stage (Split-Path -Leaf $output)
    New-Item -ItemType Directory -Path $payload | Out-Null
    Copy-Item -LiteralPath $exe -Destination $payload
    Copy-Item -LiteralPath $projectLicense -Destination $payload
    Copy-Item -LiteralPath (Join-Path $runtime 'bin/pdfium.dll') -Destination $payload
    if ($IncludeOcr) { Copy-Item -LiteralPath $ocr -Destination (Join-Path $payload 'ocr') -Recurse }
    $licenses = Join-Path $payload 'licenses'
    New-Item -ItemType Directory -Path $licenses | Out-Null
    Copy-Item -LiteralPath (Join-Path $runtime 'LICENSE') -Destination (Join-Path $licenses 'PDFium-LICENSE.txt')
    Copy-Item -LiteralPath (Join-Path $runtime 'licenses') -Destination (Join-Path $licenses 'PDFium-third-party') -Recurse
    $notices = @(
        '# RustReader 第三方依赖', ''
        "RustReader 自有代码采用 [$($package.license)](../LICENSE)。以下组件保留各自的许可。", ''
        'PDFium 8125 的完整许可证见 PDFium-LICENSE.txt 和 PDFium-third-party。'
        '原文编辑所用的标准字体宽度数据来自 ReportLab 4.4.9，许可见 ReportLab-4.4.9.txt。', ''
        'Rust 依赖按 Cargo.lock 和 Windows x64 目标列出，含构建依赖。许可材料在同级的 `包名-版本/` 目录内。'
        'MPL-2.0 组件的源码保留该许可，可通过对应条目的“源码包”下载原版 .crate 文件（tar.gz）。', ''
    )
    Copy-Item -LiteralPath (Join-Path $root 'licenses/ReportLab-4.4.9.txt') -Destination $licenses
    foreach ($entry in $rustLicenses) {
        $dependency = $entry.Dependency
        $source = "https://crates.io/crates/$($dependency.name)/$($dependency.version)"
        $line = "- [$($dependency.name) $($dependency.version)]($source) | $($dependency.license)"
        if ($entry.Upstream) { $line += " | [上游]($($entry.Upstream))" }
        if ($dependency.license -eq 'MPL-2.0') {
            $line += " | [源码包](https://static.crates.io/crates/$($dependency.name)/$($entry.Key).crate)"
        }
        $notices += $line
        if ($dependency.name -eq 'epaint' -and -not $dependency.source) {
            $notices += '  - 本包使用 RustReader 随源码维护的修改版：在文字排版后接入平台字形绘制，并可为混排字体共用基线。上方链接为原版。'
        }
        $destination = Join-Path $licenses $entry.Key
        New-Item -ItemType Directory -Path $destination | Out-Null
        foreach ($file in $entry.Files) { Copy-Item -LiteralPath $file.FullName -Destination $destination }
    }
    if ($IncludeOcr) { $notices += @('', '离线 OCR 使用 Tesseract、Leptonica 和中英文识别模型；对应许可材料随组件放在 ../ocr/licenses/。') }
    $notices | Set-Content -LiteralPath (Join-Path $licenses 'DEPENDENCIES.md') -Encoding utf8
    Copy-Item -LiteralPath (Join-Path $root 'docs/PORTABLE.md') -Destination (Join-Path $payload '使用说明.md')
    foreach ($file in @('Check-Health.ps1','Register-OpenWith.ps1')) { Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $payload }
    # Verify exactly the deployed DLL route in a separate process.
    $probe = Start-Process -FilePath (Join-Path $payload 'rustreader.exe') -ArgumentList '--check-runtime' -WindowStyle Hidden -Wait -PassThru
    if ($probe.ExitCode -ne 0) { throw '便携目录运行库健康检查失败。' }
    $temporaryZip = Join-Path $stage "$([guid]::NewGuid()).zip"
    Compress-Archive -LiteralPath $payload -DestinationPath $temporaryZip -CompressionLevel Optimal
    if ($keepDirectory) {
        [IO.Directory]::Move($payload, $output)
        Write-Output "便携目录：$output"
    }
    [IO.File]::Move($temporaryZip, $zip)
    Write-Output "压缩包：$zip"
    if (-not $IncludeOcr) { Write-Output '基础包未含 OCR 引擎和模型。构建完整包请使用 -IncludeOcr。' }
} finally {
    try {
        if ($stage) {
            $stageItem = Get-Item -LiteralPath $stage
            if ($stageItem.FullName -ne $stage -or $stageItem.Parent.FullName -ne $parent -or
                $stageItem.Name -notmatch '^\.rustreader-package-[0-9a-f-]{36}$') {
                throw "打包临时目录位置已变化：$stage"
            }
            $items = [Collections.Generic.List[IO.FileSystemInfo]]::new()
            $items.Add($stageItem)
            for ($i = 0; $i -lt $items.Count; $i++) {
                $item = $items[$i]
                if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "不清理含重解析点的打包临时目录：$stage" }
                if ($item -is [IO.DirectoryInfo]) { $items.AddRange($item.GetFileSystemInfos()) }
            }
            foreach ($item in $items) {
                Write-Verbose "清理打包临时项：$($item.FullName)"
                $clear = [IO.FileAttributes]::ReadOnly -bor [IO.FileAttributes]::Hidden
                if ($item.Attributes -band $clear) { $item.Attributes = $item.Attributes -band (-bnot $clear) }
            }
            Remove-Item -LiteralPath $stage -Recurse
            if (Test-Path -LiteralPath $stage) { throw "未能清理打包临时目录：$stage" }
        }
    } finally { Pop-Location }
}
