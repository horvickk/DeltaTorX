param([Parameter(Mandatory=$true)][string]$Version)
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$dir = (Resolve-Path .).Path
$base = "$dir/dist/release/deltatorx-v$Version-windows-x64"
$temp = Join-Path ([System.IO.Path]::GetTempPath()) ("DeltaTorX QA " + [guid]::NewGuid().ToString('N'))
function Test-Client([string]$Path) {
    $exe = Join-Path $Path 'DeltaTorX.exe'
    if ((Get-Item $exe).VersionInfo.ProductVersion -ne $Version) { throw 'Incorrect package version' }
    foreach ($f in 'engines/tor/tor.exe','engines/tor/pluggable_transports/lyrebird.exe','engines/dnstt-client.exe',
             'engines/rules/geoip-ru.srs','engines/rules/geosite-category-ads-all.srs',
             'engines/gate.exe','engines/docs/gate-licenses.txt','engines/docs/gate-dependencies.txt',
             'engines/data/geoip','engines/data/geoip6','engines/sing-box.exe',
             'engines/docs/sing-box-source.zip','Third-party.txt','LICENSE.txt') {
        if (!(Test-Path (Join-Path $Path $f))) { throw "Missing $f" }
    }
    $test = Start-Process -FilePath $exe -ArgumentList '--self-test' -WorkingDirectory $Path -PassThru
    if (!$test.WaitForExit(60000)) { $test.Kill(); throw 'Smoke test timed out' }
    if ($test.ExitCode) {
        Get-Content "$Path/smoke-error.txt" -ErrorAction SilentlyContinue
        throw "Self-test failed with $($test.ExitCode)"
    }
    Write-Host "Verified packaged application in $Path"
}
New-Item -ItemType Directory -Force $temp | Out-Null
try {
    tar.exe -xf "$base-portable.zip" -C $temp
    if ($LASTEXITCODE) { throw 'Corrupt portable archive' }
    Test-Client "$temp/DeltaTorX"
    $target = "$temp/Installed copy"
    $setup = Start-Process -FilePath "$base-setup.exe" -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$target`"" -PassThru -Wait
    if ($setup.ExitCode) { throw "Installation failed with $($setup.ExitCode)" }
    try {
        Test-Client $target
        if ((Get-FileHash "$target/DeltaTorX.exe").Hash -ne (Get-FileHash "$temp/DeltaTorX/DeltaTorX.exe").Hash) {
            throw 'The packaged clients differ'
        }
    } finally {
        $uninstall = Start-Process -FilePath "$target/unins000.exe" -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
        if ($uninstall.ExitCode) { throw "Uninstall failed with $($uninstall.ExitCode)" }
    }
} finally {
    Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue
}
