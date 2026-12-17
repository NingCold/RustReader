# QA for RustReader-produced fixtures only. Word is an independent consumer,
# not a dependency of RustReader. Always open a new invisible automation instance.
[CmdletBinding(DefaultParameterSetName='Original')]
param(
    [Parameter(Mandatory,Position=0)][string]$Docx,
    [Parameter(Mandatory,Position=1)][string]$NewDirectory,
    [Parameter(ParameterSetName='Original')][switch]$TryEdit,
    [Parameter(ParameterSetName='ColumnTails',Mandatory)][switch]$EditColumnTails
)
$ErrorActionPreference='Stop'
$src=(Resolve-Path -LiteralPath $Docx).Path
$out=[IO.Path]::GetFullPath($NewDirectory)
if (Test-Path -LiteralPath $out) {throw "请选择新的校验目录：$out"}
[void](New-Item -ItemType Directory -Path $out)
$app=New-Object -ComObject Word.Application
$doc=$null
try {
    $app.Visible=$false
    $app.DisplayAlerts=0
    $app.AutomationSecurity=3
    $doc=$app.Documents.Open($src,$false,$true,$false)
    $doc.Repaginate()
    $pages=$doc.ComputeStatistics(2)
    $doc.ExportAsFixedFormat((Join-Path $out 'from-word.pdf'),17)
    Write-Output "Word $($app.Version): $pages pages, $($doc.Tables.Count) tables, $($doc.InlineShapes.Count) inline pictures."
    if ($TryEdit) {
        $r=$doc.Content.Duplicate
        if (-not $r.Find.Execute('春季巡查')) {throw 'Word 找不到校样正文。'}
        $p=$r.Paragraphs.Item(1).Range.Duplicate
        $old=$p.ComputeStatistics(1)
        $replacement='四月踏查增加了三个观测点。每组都要复核两岸的刻度，再把当天的照片和观测结果写进记录本。'
        $r.Text=$replacement
        $doc.Repaginate()
        $rr=$doc.Content.Duplicate
        if (-not $rr.Find.Execute('四月踏查增加了三个观测点')) {throw 'Word 没有应用正文修改。'}
        $now=$rr.Paragraphs.Item(1).Range.ComputeStatistics(1)
        if ($now -le $old) {throw "修改后正文没有按内容重排：$old -> $now 行。"}
        $edited=Join-Path $out 'edited-in-word.docx'
        $doc.SaveAs2($edited,16,$false,'',$false)
        $doc.Close(0);$doc=$null
        $doc=$app.Documents.Open($edited,$false,$true,$false)
        $t=$doc.Content.Text
        if (-not $t.Contains($replacement) -or $t.Contains('春季巡查') -or -not $t.Contains('South marker B24')) {throw 'Word 保存重开后正文或后续内容不符。'}
        $doc.ExportAsFixedFormat((Join-Path $out 'edited-in-word.pdf'),17)
        Write-Output "Edited paragraph reflowed: $old -> $now lines. Word saved and reopened the edited DOCX."
    } elseif ($EditColumnTails) {
        # These fixtures are emitted by the unequal-column PDF regression. Use
        # Word's actual cells and edit ranges, not a flattened text comparison.
        $tails = @(
            @{ Table=1; Cell=1; Other=3; Old='West transect ends at Alder Bend.'; New='West transect now extends beyond Alder Bend.' },
            @{ Table=2; Cell=3; Other=1; Old='East transect ends at Elm Gate.'; New='East transect now extends beyond Elm Gate.' }
        )
        if ($doc.Tables.Count -ne 2) { throw 'Word 未识别预期的两组双栏。' }
        foreach ($tail in $tails) {
            $table = $doc.Tables.Item($tail.Table)
            $cell = $table.Cell(1,$tail.Cell)
            $tail.OtherText = $table.Cell(1,$tail.Other).Range.Text
            $r = $cell.Range.Duplicate
            if ($cell.Range.InlineShapes.Count -ne 1 -or -not $cell.Range.Text.Contains($tail.Old)) {
                throw "第 $($tail.Table) 组的末句或插图不在所属栏。"
            }
            $r.Find.Wrap = 0 # wdFindStop: do not search outside the cell.
            if (-not $r.Find.Execute($tail.Old)) { throw "Word 未定位到栏尾：$($tail.Old)" }
            $r.Text = $tail.New
        }
        $edited = Join-Path $out 'edited-in-word.docx'
        $doc.SaveAs2($edited,16,$false,'',$false)
        $doc.Close(0); $doc=$null
        $doc=$app.Documents.Open($edited,$false,$true,$false)
        $doc.Repaginate()
        foreach ($tail in $tails) {
            $table=$doc.Tables.Item($tail.Table)
            $cell=$table.Cell(1,$tail.Cell)
            if (-not $cell.Range.Text.Contains($tail.New) -or $doc.Content.Text.Contains($tail.Old) -or
                $cell.Range.InlineShapes.Count -ne 1 -or $table.Cell(1,$tail.Other).Range.Text -cne $tail.OtherText) {
                throw "Word 另存重开后第 $($tail.Table) 组的文字、插图或另一栏发生错位。"
            }
        }
        $doc.ExportAsFixedFormat((Join-Path $out 'edited-in-word.pdf'),17)
        Write-Output 'Word edited the left and right column tails, saved and reopened them in the original cells; both inline pictures and opposite columns were preserved.'
    }
} finally {
    if($null -ne $doc){$doc.Close(0)}
    $app.Quit(0)
}
