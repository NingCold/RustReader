#Requires -Version 7.0
# Preview by default. No user-supplied target directory or deletion list.
[CmdletBinding()]
param([switch]$Apply)

$ErrorActionPreference = 'Stop'
$root = [IO.DirectoryInfo]::new($PSScriptRoot).Parent
$debug = [IO.DirectoryInfo]::new((Join-Path $root.FullName 'target/debug'))
if (!$debug.Exists) { return }
$cutoff = [datetime]::UtcNow.AddDays(-3)
$link = [IO.FileAttributes]::ReparsePoint
$clear = [IO.FileAttributes]::ReadOnly -bor [IO.FileAttributes]::Hidden
$plan = [Collections.Generic.List[IO.FileSystemInfo]]::new()
$summary = [Collections.Generic.List[string]]::new()

# Validate each level before descending. Unknown files or new sessions protect
# the entire crate cache. Delete children first, never recursively by wildcard.
function Add-Incremental([IO.DirectoryInfo]$dir) {
    $items = [Collections.Generic.List[IO.FileSystemInfo]]::new()
    $items.Add($dir)
    for ($i = 0; $i -lt $items.Count; $i++) {
        $item = $items[$i]
        if (($item.Attributes -band $link) -or $item.LastWriteTimeUtc -ge $cutoff) { return }
        if ($item -is [IO.DirectoryInfo]) {
            if ($i -and $item.Name -cnotmatch '^s-[a-z0-9]+-[a-z0-9]+-[a-z0-9]+$') { return }
            $items.AddRange($item.GetFileSystemInfos())
        } elseif ($item.Name -cnotmatch '^(s-[a-z0-9]+-[a-z0-9]+\.lock|[a-z0-9]+\.o|metadata\.rmeta|(dep-graph(\.part)?|query-cache|work-products)\.bin)$') {
            return
        }
    }
    $items.Reverse()
    $plan.AddRange($items)
    $summary.Add($dir.FullName)
}

# Protect the most recent hash of every output type AND all siblings of a
# recent file. No unversioned executable, dependency or fingerprint is eligible.
function Add-Outputs([IO.DirectoryInfo]$dir, [string[]]$names, [string]$pattern) {
    $latest = @{}
    $keep = @{}
    $groups = @{}
    foreach ($file in ($dir.GetFiles($pattern) | Sort-Object LastWriteTimeUtc -Descending)) {
        if ($file.Name -cnotmatch '^([a-z0-9_]+)-([a-f0-9]{16})\.(d|rmeta|rlib|exe|pdb)$') { continue }
        $name = $Matches[1]
        if ($file.Extension -in '.rlib', '.rmeta') {
            if (!$name.StartsWith('lib')) { continue }
            $name = $name.Substring(3)
        }
        if ($name -cnotin $names) { continue }
        $key = "$name-$($Matches[2])"
        $type = "$name$($file.Extension)"
        if (!$latest[$type] -or $file.LastWriteTimeUtc -ge $cutoff -or ($file.Attributes -band $link)) {
            $keep[$key] = $true
        }
        $latest[$type] = $true
        $groups[$key] += @($file)
    }
    foreach ($key in $groups.Keys) {
        if ($keep[$key]) { continue }
        foreach ($file in $groups[$key]) {
            $plan.Add($file)
            $summary.Add($file.FullName)
        }
    }
}

# Cargo uses byte-range locks on Windows. Hold them through verification, and
# skip maintenance rather than interfere with an existing build or test.
$locks = [Collections.Generic.List[IO.FileStream]]::new()
try {
    foreach ($dir in $root, $debug.Parent, $debug) {
        if ($dir.Attributes -band $link) { throw "构建路径含重解析点：$dir" }
    }
    foreach ($file in $debug.GetFiles('.cargo*lock')) {
        if ($file.Name -notin '.cargo-lock', '.cargo-build-lock', '.cargo-artifact-lock') { continue }
        if ($file.Attributes -band $link) { throw "Cargo 锁文件不是普通文件：$file" }
        try {
            $handle = $file.Open('Open', 'ReadWrite', 'ReadWrite')
            $locks.Add($handle)
            $handle.Lock(0, 1)
        } catch [IO.IOException] {
            Write-Warning 'Cargo 正在使用 debug 目录，已跳过清理。'
            return
        }
    }
    if (!$locks.Count) { return }
    $examples = @(Get-ChildItem -LiteralPath (Join-Path $root.FullName 'examples') -File -Filter '*.rs' -Name |
        ForEach-Object { [IO.Path]::GetFileNameWithoutExtension($_) })
    $tests = @(Get-ChildItem -LiteralPath (Join-Path $root.FullName 'tests') -File -Filter '*.rs' -Name |
        ForEach-Object { [IO.Path]::GetFileNameWithoutExtension($_) })
    $targets = $examples + $tests + 'rustreader'
    foreach ($dir in $debug.GetDirectories()) {
        if ($dir.Attributes -band $link) { continue }
        switch ($dir.Name) {
            'incremental' {
                $latest = @{}
                foreach ($cache in ($dir.GetDirectories() | Sort-Object LastWriteTimeUtc -Descending)) {
                    if ($cache.Name -cnotmatch '^([a-z0-9_]+)-[a-z0-9]{13}$' -or $Matches[1] -cnotin $targets) { continue }
                    if ($latest[$Matches[1]] -and $cache.LastWriteTimeUtc -lt $cutoff) { Add-Incremental $cache }
                    $latest[$Matches[1]] = $true
                }
            }
            'deps'     { Add-Outputs $dir 'rustreader' '*rustreader-*' }
            'examples' { Add-Outputs $dir $examples '*-*' }
        }
    }
    if (!$plan.Count) { return }
    $cacheDir = [IO.Directory]::CreateDirectory((Join-Path $root.FullName '.cache'))
    $manifest = [IO.FileInfo]::new((Join-Path $cacheDir.FullName 'build-cache-trim.txt'))
    if (($cacheDir.Attributes -band $link) -or ($manifest.Exists -and $manifest.LinkType)) {
        throw "清单路径不是普通路径：$manifest"
    }
    [IO.File]::WriteAllLines($manifest.FullName, $summary)
    Write-Output "编译缓存候选 $($summary.Count) 项（含子项 $($plan.Count) 项）：$manifest"
    if (!$Apply) { return }
    $prefix = $debug.FullName + [IO.Path]::DirectorySeparatorChar
    foreach ($item in $plan) {
        $item.Refresh()
        if (!$item.FullName.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -or
            !$item.Exists -or ($item.Attributes -band $link) -or $item.LastWriteTimeUtc -ge $cutoff) {
            throw "缓存清单已变化，取消清理：$item"
        }
    }
    $left = 0
    foreach ($item in $plan) {
        try {
            if ($item.Attributes -band $clear) {
                if ($item.LinkType) { throw '不改动共享文件的属性。' }
                $item.Attributes = $item.Attributes -band (-bnot $clear)
            }
            $item.Delete()
        } catch { Write-Verbose "保留 $item：$_" }
        $item.Refresh()
        if ($item.Exists) { $left++ }
    }
    if ($left) {
        Write-Warning "剩余 $left 项，释放占用后重试：pwsh -File scripts/Trim-BuildCache.ps1 -Apply -Verbose"
    } else {
        Write-Output '编译缓存清单已清理并复核。'
    }
} finally {
    foreach ($handle in $locks) { $handle.Dispose() }
}
