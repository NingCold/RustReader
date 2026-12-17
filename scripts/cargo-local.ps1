#Requires -Version 7.0
# Pass Cargo options through unchanged, including '--' and its trailing args.
$ErrorActionPreference = 'Stop'
if (-not $args.Count) { throw '用法：pwsh -File scripts/cargo-local.ps1 build --locked' }
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    & "$PSScriptRoot/Trim-BuildCache.ps1" -Apply | Out-Host
    & cargo @args
    $code = $LASTEXITCODE
} finally {
    Pop-Location
}
exit $code
