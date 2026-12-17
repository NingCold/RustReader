# Downloads the fixed Windows x64 runtime without changing system configuration.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$cacheDirectory = Join-Path $projectRoot '.cache/pdfium'
$runtimeDirectory = Join-Path $projectRoot 'native/pdfium/8125/windows-x64'
$archive = Join-Path $cacheDirectory 'pdfium-8125-win-x64.tgz'
$url = 'https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8125/pdfium-win-x64.tgz'

foreach ($directory in @($cacheDirectory, $runtimeDirectory)) {
    if (-not (Test-Path -LiteralPath $directory -PathType Container)) {
        New-Item -ItemType Directory -Path $directory | Out-Null
    }
}

if (-not (Test-Path -LiteralPath $archive -PathType Leaf)) {
    $partialArchive = "$archive.partial"
    Invoke-WebRequest -Uri $url -OutFile $partialArchive
    Move-Item -LiteralPath $partialArchive -Destination $archive
}

$entries = @(& tar -tzf $archive)
if ($LASTEXITCODE -ne 0) {
    throw "无法读取下载包：$archive。保留文件供检查；请确认下载完整后重试。"
}
foreach ($entry in $entries) {
    if ($entry -match '(^[/\\])|(^|[/\\])\.\.([/\\]|$)|:') {
        throw "下载包包含不安全的路径：$entry"
    }
}

& tar -xzf $archive -C $runtimeDirectory
if ($LASTEXITCODE -ne 0) {
    throw "PDFium 解包失败：$runtimeDirectory"
}

$dll = Join-Path $runtimeDirectory 'bin/pdfium.dll'
if (-not (Test-Path -LiteralPath $dll -PathType Leaf)) {
    throw "下载包缺少预期文件：$dll"
}

Write-Output "PDFium 8125 Windows x64 已就绪：$dll"
Write-Output '运行 pwsh -File scripts/cargo-local.ps1 run --locked --example check_pdfium 验证绑定与文档分配。'
