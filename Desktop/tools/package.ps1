param([Parameter(Mandatory=$true)][string]$Version)
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
if ($Version -notmatch '^\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?$') { throw 'Invalid version' }
$dir = (Resolve-Path .).Path
$base = "deltatorx-v$Version-windows-x64"
$out = "$dir/dist/release"
New-Item -ItemType Directory -Force $out | Out-Null
if ((Get-Item 'dist/DeltaTorX/DeltaTorX.exe').VersionInfo.ProductVersion -ne $Version) { throw 'Wrong product version' }
$icon = Get-ChildItem -LiteralPath 'target/release/build' -Filter app.ico -File -Recurse | Select-Object -First 1
if ($icon) {
    Copy-Item -LiteralPath $icon.FullName -Destination "$dir/dist/app.ico" -Force
} else {
    Add-Type -AssemblyName System.Drawing
    $extracted = [System.Drawing.Icon]::ExtractAssociatedIcon("$dir/dist/DeltaTorX/DeltaTorX.exe")
    $file = [System.IO.File]::Create("$dir/dist/app.ico")
    try { $extracted.Save($file) } finally { $file.Dispose(); $extracted.Dispose() }
}
$source = 'dd41fd809165ededc39f55d8017713cc7a223b30'
$repo = "$dir/cache/sing-box-src"
if (!(Test-Path "$repo/.git")) { git init -q $repo }
git -C $repo fetch --quiet --depth=1 https://github.com/SagerNet/sing-box.git $source
if ($LASTEXITCODE) { throw 'Could not retrieve pinned router source' }
git -C $repo archive -o "$dir/dist/DeltaTorX/engines/docs/sing-box-source.zip" $source
if ($LASTEXITCODE) { throw 'Could not package router source' }
python tools/notices.py
if ($LASTEXITCODE) { throw 'License inventory failed' }
Copy-Item README.md dist/DeltaTorX/README.txt -Force
tar.exe -a -cf "$out/$base-portable.zip" -C dist DeltaTorX
if ($LASTEXITCODE) { throw 'Failed to create portable ZIP' }
$compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'
if (!(Test-Path $compiler)) { $compiler = (Get-Command iscc.exe).Source }
& $compiler /Qp "/DAppVersion=$Version" tools/installer.iss
if ($LASTEXITCODE) { throw 'Installer build failed' }
Get-ChildItem $out | ForEach-Object { Write-Host "$($_.Name)  $((Get-FileHash $_.FullName).Hash)" }
