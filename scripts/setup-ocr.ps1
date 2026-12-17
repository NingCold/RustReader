# Prepare the portable OCR runtime. No machine installs, PATH edits,
# package registration or recognition-time downloads.
[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$base=Join-Path $root '.cache/ocr'
$prefix=Join-Path $base 'prefix'
$runtime=Join-Path $root 'native/ocr/5.5.2/windows-x64'
foreach($d in @($base,$runtime,"$runtime/tessdata","$runtime/licenses")){
    if(!(Test-Path -LiteralPath $d -PathType Container)){New-Item -ItemType Directory -Path $d | Out-Null}
}
function Fetch([string]$name,[string]$url) {
    $file=Join-Path $base $name
    if(!(Test-Path -LiteralPath $file -PathType Leaf)){
        $partial="$file.$PID.partial"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $partial
        Move-Item -LiteralPath $partial -Destination $file
    }
}
function Source([string]$name,[string]$tag,[string]$repo) {
    $dir="$name-$tag"
    Fetch "$dir.tar.gz" "https://codeload.github.com/$repo/tar.gz/refs/tags/$tag"
    if(!(Test-Path -LiteralPath "$base/$dir/CMakeLists.txt" -PathType Leaf)){
        $archive="$base/$dir.tar.gz";$entries=@(& tar -tzf $archive)
        if($LASTEXITCODE -ne 0 -or !$entries){throw "Invalid source archive: $archive"}
        foreach($entry in $entries){
            if (!$entry.StartsWith("$dir/") -or $entry -match '(^|[/\\])\.\.([/\\]|$)|:'){throw "Unsafe archive entry: $entry"}
        }
        & tar -xzf $archive -C $base
        if($LASTEXITCODE -ne 0){throw "Cannot extract $archive"}
    }
}
Source 'leptonica' '1.86.0' 'DanBloomberg/leptonica'
Source 'tesseract' '5.5.2' 'tesseract-ocr/tesseract'
foreach($name in 'chi_sim.traineddata','eng.traineddata'){
    Fetch $name "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0/$name"
}
Fetch 'tessdata-LICENSE.txt' 'https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/4.1.0/LICENSE'
$where=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
$installation=@(& $where -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -format json | ConvertFrom-Json)[0]
if(!$installation){throw 'Requires Visual Studio MSVC x64 Build Tools with CMake.'}
$cm=Join-Path $installation.installationPath 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe'
if(!(Test-Path -LiteralPath $cm -PathType Leaf)){$cm=(Get-Command cmake -ErrorAction Stop).Source}
$major=$installation.installationVersion.Split('.')[0]
$generator=switch ($major) {'17' {'Visual Studio 17 2022'} '18' {'Visual Studio 18 2026'} default {throw "Unsupported MSVC generator: $major"}}
$common=@('-G',$generator,'-A','x64','-DBUILD_SHARED_LIBS=OFF','-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded',"-DCMAKE_INSTALL_PREFIX=$prefix")
function Run-Cmake([string[]]$options) {
    & $cm @options
    if($LASTEXITCODE -ne 0){throw "CMake failed: $options"}
}
Run-Cmake (@('-S',"$base/leptonica-1.86.0",'-B',"$base/build-lept")+$common+@(
    '-DSW_BUILD=OFF','-DCMAKE_POLICY_DEFAULT_CMP0091=NEW','-DENABLE_ZLIB=OFF','-DENABLE_PNG=OFF','-DENABLE_GIF=OFF',
    '-DENABLE_JPEG=OFF','-DENABLE_TIFF=OFF','-DENABLE_WEBP=OFF','-DENABLE_OPENJPEG=OFF'))
Run-Cmake @('--build',"$base/build-lept",'--config','Release','--parallel','4','--target','INSTALL')
Run-Cmake (@('-S',"$base/tesseract-5.5.2",'-B',"$base/build-tess")+$common+@(
    "-DCMAKE_PREFIX_PATH=$prefix",'-DSW_BUILD=OFF','-DBUILD_TRAINING_TOOLS=OFF','-DBUILD_TESTS=OFF','-DWIN32_MT_BUILD=ON',
    '-DDISABLED_LEGACY_ENGINE=OFF','-DGRAPHICS_DISABLED=ON','-DDISABLE_CURL=ON','-DDISABLE_TIFF=ON',
    '-DDISABLE_ARCHIVE=ON','-DOPENMP_BUILD=OFF','-DCMAKE_CXX_FLAGS=/MP5','-DCMAKE_C_FLAGS=/MP5'))
Run-Cmake @('--build',"$base/build-tess",'--config','Release','--parallel','3','--target','INSTALL')
Run-Cmake (@('-S',"$root/src/ocr",'-B',"$base/build-helper")+$common+@("-DCMAKE_PREFIX_PATH=$prefix"))
Run-Cmake @('--build',"$base/build-helper",'--config','Release','--parallel','3')
Copy-Item -LiteralPath "$base/build-helper/Release/RustReader.Ocr.exe" -Destination $runtime
foreach($name in 'chi_sim.traineddata','eng.traineddata'){Copy-Item -LiteralPath "$base/$name" -Destination "$runtime/tessdata"}
foreach($entry in @(
    @('leptonica-1.86.0/leptonica-license.txt','Leptonica-1.86.0.txt'),
    @('tesseract-5.5.2/LICENSE','Tesseract-5.5.2.txt'),@('tessdata-LICENSE.txt','tessdata-fast-4.1.0.txt')
)){Copy-Item -LiteralPath (Join-Path $base $entry[0]) -Destination (Join-Path "$runtime/licenses" $entry[1])}
Copy-Item -LiteralPath "$root/native/ocr/README.md" -Destination "$runtime/licenses/COMPONENTS.md"
Write-Output "OCR Windows x64: $runtime"
