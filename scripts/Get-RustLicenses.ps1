# Resolve Rust notices offline. ZIP inspection can run without a Cargo cache.
[CmdletBinding()]
param([object]$Metadata, [switch]$SupplementsOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$groups = Get-Content -LiteralPath "$root/licenses/rust/sources.json" -Raw | ConvertFrom-Json
$supplements = @{}
foreach ($group in $groups) {
    $files = @(foreach ($path in $group.files) { Get-Item -LiteralPath (Join-Path $root $path) })
    foreach ($key in $group.packages) {
        $supplements.Add($key, [pscustomobject]@{ Key = $key; Files = $files; Upstream = $group.upstream })
    }
}
if ($SupplementsOnly) {
    $supplements.Values | Sort-Object Key
    return
}

if (!$Metadata) {
    $json = & cargo metadata --manifest-path "$root/Cargo.toml" --locked --offline --filter-platform x86_64-pc-windows-msvc --format-version 1
    if ($LASTEXITCODE -ne 0) { throw '无法读取 Windows 依赖清单。' }
    $Metadata = $json | ConvertFrom-Json
}
$dependencies = $Metadata.packages | Where-Object { $_.id -ne $Metadata.resolve.root } | Sort-Object name,version
foreach ($dependency in $dependencies) {
    $key = "$($dependency.name)-$($dependency.version)"
    $directory = Split-Path -Parent $dependency.manifest_path
    $files = @(Get-ChildItem -LiteralPath $directory -File | Where-Object { $_.Name -match '^(LICENSE|LICENCE|COPYING|NOTICE|UNLICENSE)' })
    $upstream = $dependency.repository
    if ($supplements.ContainsKey($key)) {
        $files += $supplements[$key].Files
        $upstream = $supplements[$key].Upstream
        $supplements.Remove($key)
    }
    if (!($files.Name -match '^(LICENSE|LICENCE|COPYING|UNLICENSE)')) {
        throw "$key 缺少许可文件。请核对该版本上游，并更新 licenses/rust/sources.json。"
    }
    if ($dependency.name -eq 'epaint_default_fonts') {
        $files += Get-ChildItem -LiteralPath (Join-Path $directory 'fonts') -File -Filter '*.txt'
    }
    if (($files | Where-Object { $_.Length -eq 0 }) -or ($files | Group-Object Name | Where-Object Count -gt 1)) {
        throw "$key 包含空白或重名的许可文件。"
    }
    [pscustomobject]@{ Key = $key; Dependency = $dependency; Files = $files; Upstream = $upstream }
}
if ($supplements.Count) {
    throw "补充许可与锁定依赖不匹配，请核对 licenses/rust/sources.json：$($supplements.Keys -join ', ')"
}
