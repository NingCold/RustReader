[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'rustreader.exe'
$dll = Join-Path $PSScriptRoot 'pdfium.dll'
foreach ($path in @($exe,$dll)) { if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "缺少文件：$path。请重新完整解压便携包。" } }
$probe = Start-Process -FilePath $exe -ArgumentList '--check-runtime' -WindowStyle Hidden -Wait -PassThru
if ($probe.ExitCode -ne 0) { throw "PDFium 加载失败（退出码 $($probe.ExitCode)）。请检查安全软件隔离记录，以及 Windows x64 的 Microsoft Visual C++ 运行库。" }
Write-Output 'RustReader / PDFium 8125 Windows x64 运行库检查通过。'
