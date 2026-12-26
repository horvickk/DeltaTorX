$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$dir = (Resolve-Path .).Path
$exe = Join-Path $dir 'dist/DeltaTorX/DeltaTorX.exe'
$child = Start-Process -FilePath $exe -ArgumentList '--preview' -WorkingDirectory $dir -PassThru -RedirectStandardError "$dir/render.log"
if (!$child.WaitForExit(45000)) {
    $child.Kill()
    throw 'Window did not close after the screenshot'
}
if ($child.ExitCode -ne 0 -or !(Test-Path window.png)) {
    Get-Content render.log -Tail 30
    throw "Preview failed with $($child.ExitCode)"
}
Write-Host 'Native window rendered and closed.'
