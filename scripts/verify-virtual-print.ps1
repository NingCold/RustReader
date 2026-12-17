# Windows PowerShell 5.1. Exercise the production spooler code using ONLY the
# local Microsoft PDF driver on its standard file-prompt port. No printer or
# user defaults are changed. Output paths must be new.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$Helper,
    [Parameter(Mandatory=$true)][string]$Manifest,
    [Parameter(Mandatory=$true)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -ne 'Desktop') { throw 'Use Windows PowerShell 5.1.' }
$printer = Get-Printer -Name 'Microsoft Print to PDF'
if ($printer.Type -ne 'Local' -or $printer.DriverName -ne 'Microsoft Print To PDF' -or $printer.PortName -ne 'PORTPROMPT:') {
    throw 'Verification requires the built-in local Microsoft PDF driver and PORTPROMPT:.'
}
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw "Choose a new output directory: $output" }
$null = [IO.Directory]::CreateDirectory($output)
Add-Type -AssemblyName System.Drawing
$null = [Reflection.Assembly]::LoadFrom((Resolve-Path -LiteralPath $Helper).Path)
if ([RustReader.Printing.Engine]::VirtualExtension($printer.Name) -ne '.pdf') { throw 'Driver mismatch.' }
$job = [RustReader.Printing.Job]::Read((Resolve-Path -LiteralPath $Manifest).Path)
foreach ($fit in @($false, $true)) {
    $ps = New-Object Drawing.Printing.PrinterSettings
    $ps.PrinterName = $printer.Name
    $page = $ps.DefaultPageSettings
    $a4 = @($ps.PaperSizes | Where-Object Kind -eq 'A4')
    if (-not $ps.IsValid -or $a4.Count -ne 1) { throw 'Cannot open virtual queue with A4 paper.' }
    $page.PaperSize = $a4[0]
    $page.Landscape = $fit
    $name = if ($fit) { 'a4-landscape-fit.pdf' } else { 'a4-portrait-actual.pdf' }
    $file = Join-Path $output $name
    [RustReader.Printing.Engine]::Submit($job, $page, $fit, $file)
    Get-Item -LiteralPath $file | Select-Object Name,Length
}
