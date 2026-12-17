param([Parameter(Mandatory=$true)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$source = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$proof = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $proof) {throw 'Use a NEW proof directory.'}
$null = New-Item -ItemType Directory -Path $proof
Push-Location -LiteralPath $root
try {
    $build = & cargo build --locked --lib --message-format=json
    if ($LASTEXITCODE -ne 0) {throw 'Cargo build failed.'}
    $out = $build | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object {
        $_.reason -eq 'build-script-executed' -and $_.package_id -match '#rustreader@|rustreader#'
    } | Select-Object -ExpandProperty out_dir -Last 1
    if (!$out) {throw 'Cannot locate RustReader build-script output.'}
    foreach ($name in 'RustReader.Cms.exe','RustReader.Trust.exe') {Copy-Item -LiteralPath (Join-Path $out $name) -Destination $proof}
    $isolated = (New-Item -ItemType Directory -Path (Join-Path $proof 'exclusive-root')).FullName
    Copy-Item -LiteralPath (Join-Path $proof 'RustReader.Cms.exe') -Destination $isolated
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $install = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$install) {throw 'Cannot locate Windows MSVC for the isolated trust fixture.'}
    $native = New-Object Diagnostics.ProcessStartInfo $env:ComSpec
    $native.UseShellExecute=$false; $native.WorkingDirectory=$isolated; $native.CreateNoWindow=$true
    $native.EnvironmentVariables['RR_VCVARS'] = Join-Path $install 'VC\Auxiliary\Build\vcvars64.bat'
    $native.EnvironmentVariables['RR_TEST_SRC'] = Join-Path $PSScriptRoot 'MemoryRoot.cpp'
    $native.Arguments = '/d /c call "%RR_VCVARS%" >nul && cl /nologo /utf-8 /O2 /MT /EHsc /W4 /WX "%RR_TEST_SRC%" /Fe:RustReader.Trust.exe /link /INCREMENTAL:NO Crypt32.lib'
    $proc=[Diagnostics.Process]::Start($native); $proc.WaitForExit()
    if ($proc.ExitCode -ne 0) {throw 'Cannot compile QA-only in-memory trust harness.'}
    $csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    $refs = @('/nologo','/target:exe','/platform:x64','/utf8output','/codepage:65001','/r:System.Security.dll',
        '/r:System.Runtime.Serialization.dll','/r:System.Drawing.dll','/r:System.Windows.Forms.dll')
    $oldLib=$env:LIB
    try {
        $env:LIB=$null
        foreach ($name in 'EphemeralCms','OfflineProbe') {
            & $csc @refs "/out:$proof\$name.exe" (Join-Path $source 'Cms.cs') (Join-Path $source 'Picker.cs') (Join-Path $PSScriptRoot "$name.cs")
            if ($LASTEXITCODE -ne 0) {throw "QA $name compile failed."}
        }
    } finally {$env:LIB=$oldLib}
    $evidence=& (Join-Path $proof 'OfflineProbe.exe') $proof
    if ($LASTEXITCODE -ne 0) {throw 'CMS test failed.'}
    $evidence; $evidence | Set-Content -Encoding UTF8 -LiteralPath (Join-Path $proof 'evidence.txt')
    if (Get-Command openssl -ErrorAction SilentlyContinue) {
        & openssl cms -verify -binary -inform DER -in (Join-Path $proof 'signature.der') -content (Join-Path $proof 'covered.bin') -noverify -out NUL
        if ($LASTEXITCODE -ne 0) {throw 'Independent OpenSSL signature verification failed.'}
    }
    Write-Host "Picker (isolated QA certificate): $proof\EphemeralCms.exe --pick $proof\covered.bin NEW.der"
} finally {Pop-Location}
