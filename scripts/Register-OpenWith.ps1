# Optional per-user Open With entry. Does not change the default applications.
[CmdletBinding(SupportsShouldProcess)]
param()
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'rustreader.exe'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw '请从便携包目录运行此脚本。' }
if ($PSCmdlet.ShouldProcess('当前用户的 PDF、TXT、EPUB 打开方式', '添加 RustReader（不更改默认应用）')) {
    $app = 'HKCU:\Software\Classes\Applications\rustreader.exe'
    if (-not (Test-Path -LiteralPath "$app\shell\open\command")) { New-Item -Path "$app\shell\open\command" | Out-Null }
    Set-Item -LiteralPath "$app\shell\open\command" -Value ('"' + $exe + '" "%1"')
    if (-not (Test-Path -LiteralPath "$app\SupportedTypes")) { New-Item -Path "$app\SupportedTypes" | Out-Null }
    foreach ($ext in '.pdf', '.txt', '.epub') {
        Set-ItemProperty -LiteralPath "$app\SupportedTypes" -Name $ext -Value '' -Type String
    }
    Set-ItemProperty -LiteralPath $app -Name 'FriendlyAppName' -Value 'RustReader' -Type String
    Write-Output '已添加“打开方式 → RustReader”。默认应用未更改。移动便携目录后请重新运行脚本更新路径。'
}
