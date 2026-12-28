param([Parameter(Mandatory=$true)][string]$Version)
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$dir = (Resolve-Path .).Path
$base = "$dir/dist/release/deltatorx-v$Version-windows-x64"
$temp = Join-Path ([System.IO.Path]::GetTempPath()) ("DeltaTorX QA " + [guid]::NewGuid().ToString('N'))
function Install-Client([string]$Installer, [string]$Target) {
    $setup = Start-Process -FilePath $Installer -ArgumentList "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$Target`"" -PassThru -Wait
    if ($setup.ExitCode) { throw "Installation failed with $($setup.ExitCode)" }
}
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
    $first = "$base-setup.exe"
    $hosted = $env:RUNNER_ENVIRONMENT -eq 'github-hosted'
    if ($hosted -and $Version -eq '1.4.1') {
        # Exercise the actual upgrade from the previous published build.
        $first = Join-Path $temp 'deltatorx-v1.4.0-windows-x64-setup.exe'
        curl.exe -fsSL --proto '=https' --retry 3 --max-time 120 -o $first 'https://github.com/horvickk/DeltaTorX/releases/download/v1.4.0/deltatorx-v1.4.0-windows-x64-setup.exe'
        if ($LASTEXITCODE -or (Get-FileHash $first).Hash -ne 'f12e7d9ceb4757709aadeb77a3f4597de1c5d7121dbe68d6fa05db6602a24525') {
            throw 'Cannot verify the previous Windows installer'
        }
    }
    Install-Client $first $target
    try {
        if ($hosted) {
            # Only seed a new file on an ephemeral runner. Never replace a developer's settings.
            $from = (Get-Item "$target/DeltaTorX.exe").VersionInfo.ProductVersion
            $profileDir = Join-Path $env:LOCALAPPDATA 'DeltaTorX'
            New-Item -ItemType Directory -Force $profileDir | Out-Null
            $settings = Join-Path $profileDir 'settings.json'
            $data = '{"port":19050,"exit":"DE","economy":false,"updates":false,"bridge_updates":false}'
            New-Item -ItemType File -Path $settings -Value $data | Out-Null
            try {
                $before = (Get-FileHash $settings).Hash
                Install-Client "$base-setup.exe" $target
                if ((Get-FileHash $settings).Hash -ne $before) { throw 'Upgrade changed the saved settings' }
                Write-Host "Settings preserved byte for byte from $from to $Version."
            } finally {
                Remove-Item -LiteralPath $settings -ErrorAction SilentlyContinue
            }
        }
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
