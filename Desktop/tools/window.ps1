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

$test = Start-Process -FilePath $exe -ArgumentList '--idle-check' -WorkingDirectory $dir -PassThru
try {
    if (!$test.WaitForInputIdle(20000)) { throw "Idle check never opened the GUI" }
    Start-Sleep -Seconds 2
    $test.Refresh()
    $cpu = $test.TotalProcessorTime.TotalMilliseconds
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds 4
    $test.Refresh()
    $usage = ($test.TotalProcessorTime.TotalMilliseconds - $cpu) / $timer.Elapsed.TotalMilliseconds * 100
    Write-Host ("Idle Windows UI: {0:N2}% of one CPU, {1:N1} MiB working set, {2:N1} MiB private" -f $usage, ($test.WorkingSet64 / 1MB), ($test.PrivateMemorySize64 / 1MB))
    if (!$test.WaitForExit(15000) -or $test.ExitCode) { throw 'Idle UI did not exit cleanly' }
} finally {
    if (!$test.HasExited) { $test.Kill() }
}

if ($env:RUNNER_ENVIRONMENT -eq 'github-hosted') {
    $worker = Start-Process -FilePath $exe -ArgumentList '--check-elevation' -WorkingDirectory $dir -PassThru -RedirectStandardError "$dir/helper-errors.log"
    if (!$worker.WaitForExit(45000)) { $worker.Kill(); throw 'Tunnel helper timed out' }
    if ($worker.ExitCode) {
        Get-Content helper-errors.log -Tail 10
        throw "Elevated helper test failed with $($worker.ExitCode)"
    }
    Write-Host "Elevated tunnel helper passed the isolated DNS and HTTP test and released its port."
}
