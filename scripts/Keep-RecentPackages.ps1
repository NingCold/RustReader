#Requires -Version 7.0
# Run only after accepting the extracted release. Preview unless -Apply is given.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$VerifiedVersion,
    [switch]$Apply
)
$ErrorActionPreference = 'Stop'
$root = [IO.DirectoryInfo]::new($PSScriptRoot).Parent
$dist = [IO.DirectoryInfo]::new((Join-Path $root.FullName 'dist'))
$rollback = [IO.DirectoryInfo]::new((Join-Path $dist.FullName 'rollback'))
$required = @(
    'rustreader.exe', 'pdfium.dll', '使用说明.md', 'Check-Health.ps1', 'Register-OpenWith.ps1',
    'licenses/DEPENDENCIES.md', 'licenses/PDFium-LICENSE.txt', 'ocr/licenses/COMPONENTS.md',
    'ocr/RustReader.Ocr.exe', 'ocr/tessdata/chi_sim.traineddata', 'ocr/tessdata/eng.traineddata'
)

function Assert-Directories {
    foreach ($dir in $root, $dist, $rollback) {
        $dir.Refresh()
        if ($dir.Exists -and ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "不处理链接目录：$dir"
        }
    }
    if (!$dist.Exists -or (!$rollback.Exists -and $dist.GetFileSystemInfos('rollback').Count)) {
        throw '交付目录或归档目录不可用。'
    }
}

function Test-CompletePackage([IO.FileInfo]$File) {
    # Never extract or run old packages. Protect custom archives sharing a release name.
    $zip = [IO.Compression.ZipFile]::OpenRead($File.FullName)
    try {
        $prefix = $File.BaseName + '/'
        foreach ($name in $required) {
            $entry = $zip.GetEntry($prefix + $name)
            if (!$entry -or $entry.Length -le 0) { return $false }
        }
        foreach ($entry in $zip.Entries) {
            if (!$entry.FullName.StartsWith($prefix, [StringComparison]::Ordinal)) { return $false }
            $name = $entry.FullName.Substring($prefix.Length)
            # Public packages include the project license; earlier packages predate it.
            if ($name -ceq 'LICENSE' -and $entry.Length -gt 0) { continue }
            if ($name -cnotin $required -and $name -cnotlike 'licenses/*' -and $name -cnotlike 'ocr/licenses/*') {
                return $false
            }
        }
        return $true
    } finally { $zip.Dispose() }
}

Assert-Directories
$versions = @{}
foreach ($dir in $dist, $rollback) {
    if (!$dir.Exists) { continue }
    foreach ($file in $dir.GetFiles('RustReader-*.zip')) {
        if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $file.LinkType) { continue }
        if ($file.Name -ceq 'RustReader-0.1.0-windows-x64-ui2.zip') {
            $version = [version]'0.1.0'
        } elseif ($file.Name -cmatch '^RustReader-([0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5})-windows-x64\.zip$') {
            $version = [version]$Matches[1]
            if ($version.ToString() -cne $Matches[1] -or $version.Major -gt 65535 -or
                $version.Minor -gt 65535 -or $version.Build -gt 65535) { continue }
        } else { continue }
        try {
            if (!(Test-CompletePackage $file)) { Write-Warning "跳过非完整包：$file"; continue }
        } catch [IO.InvalidDataException] {
            Write-Warning "跳过损坏的压缩包：$file"
            continue
        }
        if ($versions.ContainsKey($version)) { throw "同版本有多个交付包，请先核对：$version" }
        $versions[$version] = $file
    }
}
$ordered = @($versions.Keys | Sort-Object -Descending)
if (!$ordered.Count -or $ordered[0].ToString() -cne $VerifiedVersion -or
    $versions[$ordered[0]].FullName -cne (Join-Path $dist.FullName "RustReader-$VerifiedVersion-windows-x64.zip")) {
    throw '已验收的版本必须是最新完整包，且位于 dist 根目录。'
}

$plan = for ($i = 0; $i -lt $ordered.Count; $i++) {
    $file = $versions[$ordered[$i]]
    $destination = if ($i -eq 0) { $file.FullName } elseif ($i -lt 3) { Join-Path $rollback.FullName $file.Name }
    $action = if (!$destination) { '清理' } elseif ($file.FullName -eq $destination) { '保留' } else { '归档' }
    [pscustomobject]@{ Action = $action; File = $file; Destination = $destination }
}
foreach ($item in $plan) {
    $suffix = if ($item.Action -eq '归档') { " → $($item.Destination)" }
    Write-Output "$($item.Action)  $($item.File.FullName)$suffix"
    if ($item.Action -eq '归档' -and $rollback.Exists -and $rollback.GetFileSystemInfos($item.File.Name).Count) {
        throw "归档目标已存在：$($item.Destination)"
    }
}
if (!$Apply) { return }

# Re-check the whole list before the first change. Secure both rollback copies
# before pruning; never recurse or read a deletion list supplied by a caller.
Assert-Directories
foreach ($item in $plan) {
    $file = [IO.FileInfo]::new($item.File.FullName)
    if ($file.DirectoryName -notin $dist.FullName, $rollback.FullName -or !$file.Exists -or
        ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $file.LinkType -or
        $file.Length -ne $item.File.Length -or $file.LastWriteTimeUtc -ne $item.File.LastWriteTimeUtc) {
        throw "交付清单已变化：$file"
    }
}
foreach ($item in $plan) {
    $file = $item.File
    if ($item.Action -eq '归档') {
        $rollback.Create()
        Assert-Directories
        [IO.File]::Move($file.FullName, $item.Destination)
    } elseif ($item.Action -eq '清理') {
        try {
            $clear = [IO.FileAttributes]::ReadOnly -bor [IO.FileAttributes]::Hidden
            if ($file.Attributes -band $clear) { $file.Attributes = $file.Attributes -band (-bnot $clear) }
            Remove-Item -LiteralPath $file.FullName
        } catch { Write-Warning "未清理 $file：$_" }
    }
    if ($item.Destination -and ![IO.File]::Exists($item.Destination)) { throw "未找到应保留的文件：$($item.Destination)" }
}
$left = @($plan | Where-Object { $_.Action -ne '保留' -and [IO.File]::Exists($_.File.FullName) })
if ($left.Count) {
    throw "剩余 $($left.Count) 项，解除占用后重试：pwsh -File scripts/Keep-RecentPackages.ps1 -VerifiedVersion $VerifiedVersion -Apply"
}
Write-Output "已复核本地交付包，保留最近 $([Math]::Min(3, $ordered.Count)) 个版本。"
